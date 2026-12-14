use super::{files, steam};
use crate::{
    release_version,
    self_update::{self, Update},
};
use anyhow::{Context, Result};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(windows)]
pub(super) use super::windows::Setup as Platform;
#[cfg(not(windows))]
#[derive(Clone)]
pub(super) struct Platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Install,
    Change,
    Repair,
    Uninstall,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Change => "Change version",
            Self::Repair => "Repair",
            Self::Uninstall => "Uninstall",
        }
    }
}

enum Event {
    Progress(u64, u64),
    Finished(Result<(), String>),
}

pub(super) struct Setup {
    platform: Platform,
    target: String,
    installed: bool,
    installed_version: Option<String>,
    desktop: bool,
    steam: steam::Options,
    catalog: Option<mpsc::Receiver<Result<Vec<Update>, String>>>,
    releases: Vec<Update>,
    selected: Option<usize>,
    catalog_error: Option<String>,
    action: Action,
    pending: Option<mpsc::Receiver<Event>>,
    progress: Option<(u64, u64)>,
    done: bool,
    error: Option<String>,
}

fn default_release(releases: &[Update]) -> Option<usize> {
    releases
        .iter()
        .position(|release| !release.preview)
        .or_else(|| (!releases.is_empty()).then_some(0))
}

fn release_label(releases: &[Update], index: usize) -> String {
    let release = &releases[index];
    let version = release
        .version
        .strip_prefix('v')
        .unwrap_or(&release.version);
    let first = releases
        .iter()
        .position(|entry| entry.preview == release.preview)
        == Some(index);
    match (first, release.preview) {
        (true, true) => format!("Latest Preview - {version}"),
        (true, false) => format!("Latest Stable - {version}"),
        (false, true) => format!("{version} (Preview)"),
        (false, false) => version.into(),
    }
}

impl Setup {
    pub(super) fn new(platform: Platform) -> Result<Self> {
        #[cfg(windows)]
        let (registered, default) = (platform.registered()?, platform.default_folder()?);
        #[cfg(not(windows))]
        let (registered, default) = (files::installed_location()?, files::destination()?);
        let target = registered.as_ref().unwrap_or(&default);
        let installed = registered.is_some() || files::installed(target)?;
        let installed_version = installed
            .then(|| files::installed_version(target))
            .flatten();
        #[cfg(windows)]
        let installed_version = installed_version.or_else(|| {
            registered
                .as_ref()
                .and_then(|_| platform.registered_version())
        });
        let mut setup = Self {
            platform,
            target: target
                .to_str()
                .context("Installation folder is not Unicode")?
                .into(),
            installed,
            installed_version,
            desktop: false,
            steam: steam::Options::new(false)?,
            catalog: None,
            releases: Vec::new(),
            selected: None,
            catalog_error: None,
            action: if installed {
                Action::Repair
            } else {
                Action::Install
            },
            pending: None,
            progress: None,
            done: false,
            error: None,
        };
        setup.refresh();
        Ok(setup)
    }

    fn refresh(&mut self) {
        self.catalog_error = None;
        let (send, receive) = mpsc::channel();
        self.catalog = Some(receive);
        std::thread::spawn(move || {
            let result = self_update::installable_releases().map_err(|error| format!("{error:#}"));
            let _ = send.send(result);
        });
    }

    fn repair_release(&self) -> Option<&Update> {
        let tag = self.installed_version.as_deref()?;
        self.releases
            .iter()
            .find(|entry| entry.version == tag)
            .or_else(|| {
                let version = release_version::parse(tag)?;
                self.releases
                    .iter()
                    .find(|entry| release_version::parse(&entry.version).as_ref() == Some(&version))
            })
    }

    fn start(&mut self, release: Option<Update>) {
        let target = PathBuf::from(&self.target);
        let desktop = !self.installed && self.desktop;
        let steam = if self.installed {
            None
        } else {
            self.steam.selection()
        };
        let platform = self.platform.clone();
        let action = self.action;
        let (send, receive) = mpsc::channel();
        self.error = None;
        self.progress = None;
        self.pending = Some(receive);
        std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                if action == Action::Uninstall {
                    files::uninstall(&target)?;
                    #[cfg(windows)]
                    platform.unregister(&target)?;
                    return Ok(());
                }
                let release = release.context("Choose a version to install")?;
                #[cfg(windows)]
                anyhow::ensure!(
                    platform.registered()?.is_none_or(|path| path == target),
                    "CMLauncher is already registered in another folder."
                );
                #[cfg(target_os = "linux")]
                anyhow::ensure!(
                    files::installed_location()?.is_none_or(|path| path == target),
                    "CMLauncher is already installed in another folder."
                );
                files::check_destination(&target)?;
                let package = tempfile::Builder::new()
                    .prefix("cmlauncher-download-")
                    .tempdir()?;
                let mut last = None;
                self_update::download_package(&release, package.path(), |bytes, total| {
                    let now = Instant::now();
                    if bytes == total
                        || last.is_none_or(|time| {
                            now.duration_since(time) >= Duration::from_millis(80)
                        })
                    {
                        let _ = send.send(Event::Progress(bytes, total));
                        last = Some(now);
                    }
                })?;
                files::install_version(package.path(), &target, desktop, &release.version)?;
                #[cfg(windows)]
                platform.register(&target, &release.version, desktop)?;
                #[cfg(not(windows))]
                let _ = platform;
                if let Some((profile, restart)) = steam {
                    steam::add(&profile, &target.join(files::executable()), restart).context(
                        "CMLauncher was installed, but its Steam shortcut could not be added",
                    )?;
                }
                Ok(())
            })()
            .map_err(|error| format!("{error:#}"));
            let _ = send.send(Event::Finished(result));
        });
    }

    fn poll(&mut self) {
        if let Some(catalog) = &self.catalog {
            match catalog.try_recv() {
                Ok(Ok(releases)) => {
                    self.selected = default_release(&releases);
                    self.releases = releases;
                    self.catalog = None;
                }
                Ok(Err(error)) => {
                    self.catalog_error = Some(error);
                    self.catalog = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.catalog_error = Some("The release check stopped. Try again.".into());
                    self.catalog = None;
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if let Some(pending) = &self.pending {
            loop {
                let result = match pending.try_recv() {
                    Ok(Event::Progress(bytes, total)) => {
                        self.progress = Some((bytes, total));
                        continue;
                    }
                    Ok(Event::Finished(result)) => result,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Err("Setup stopped unexpectedly. Try again.".into())
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                };
                self.pending = None;
                match result {
                    Ok(()) => self.done = true,
                    Err(error) => {
                        self.error = Some(error);
                        self.steam.refresh_running();
                    }
                }
                break;
            }
        }
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        if self.installed {
            ui.label(format!(
                "Installed version: {}",
                self.installed_version.as_deref().unwrap_or("Unknown")
            ));
            ui.label(&self.target);
            ui.add_space(8.);
            for action in [Action::Repair, Action::Change, Action::Uninstall] {
                if ui
                    .radio_value(&mut self.action, action, action.label())
                    .changed()
                {
                    self.error = None;
                }
            }
        } else {
            ui.label("Installation folder");
            ui.add(egui::TextEdit::singleline(&mut self.target).desired_width(f32::INFINITY));
            ui.checkbox(&mut self.desktop, "Create a desktop shortcut");
            self.steam.show(ui, false);
        }
        ui.add_space(8.);
        if self.action == Action::Uninstall {
            ui.label("Remove CMLauncher and its generated desktop shortcuts. Your game library and saves will be kept.");
            if ui.button("Uninstall CMLauncher").clicked() {
                self.start(None);
            }
            return;
        }
        if self.catalog.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking for releases...");
            });
            return;
        }
        if self.releases.is_empty() {
            ui.label(
                self.catalog_error
                    .as_deref()
                    .unwrap_or("No compatible CMLauncher releases are available yet."),
            );
            if ui.button("Check again").clicked() {
                self.refresh();
            }
            return;
        }
        let release = if self.action == Action::Repair {
            ui.label("Download and reinstall the installed version.");
            let release = self.repair_release().cloned();
            if release.is_none() {
                ui.label("The installed version is unavailable for download. Use Change version to choose an available release.");
            }
            release
        } else {
            ui.label("Version");
            egui::ComboBox::from_id_salt("setup-release")
                .selected_text(
                    self.selected
                        .map(|i| release_label(&self.releases, i))
                        .unwrap_or_default(),
                )
                .show_ui(ui, |ui| {
                    for index in 0..self.releases.len() {
                        ui.selectable_value(
                            &mut self.selected,
                            Some(index),
                            release_label(&self.releases, index),
                        );
                    }
                });
            self.selected.map(|i| self.releases[i].clone())
        };
        ui.add_space(8.);
        let ready = release.is_some() && (self.installed || self.steam.ready());
        if ui
            .add_enabled(ready, egui::Button::new(self.action.label()))
            .clicked()
        {
            self.start(release);
        }
    }
}

impl eframe::App for Setup {
    fn logic(&mut self, context: &egui::Context, _: &mut eframe::Frame) {
        self.poll();
        if self.pending.is_some() && context.input(|input| input.viewport().close_requested()) {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.pending.is_some() || self.catalog.is_some() {
            context.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, root: &mut egui::Ui, _: &mut eframe::Frame) {
        let context = &root.ctx().clone();
        egui::CentralPanel::default().show(root, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading(if self.installed {
                    "Change or repair CMLauncher"
                } else {
                    "Install CMLauncher"
                });
                ui.add_space(12.);
                if self.done {
                    ui.label(match self.action {
                        Action::Uninstall => {
                            "CMLauncher was uninstalled. Your game library and saves were kept."
                        }
                        Action::Repair => "CMLauncher was repaired.",
                        Action::Change => "CMLauncher was switched to the selected version.",
                        Action::Install => "CMLauncher was installed.",
                    });
                    if self.action != Action::Uninstall && ui.button("Open CMLauncher").clicked() {
                        let exe = Path::new(&self.target).join(files::executable());
                        match steam::hidden(
                            std::process::Command::new(exe).current_dir(&self.target),
                        )
                        .spawn()
                        {
                            Ok(_) => context.send_viewport_cmd(egui::ViewportCommand::Close),
                            Err(error) => self.error = Some(error.to_string()),
                        }
                    }
                    if ui.button("Close").clicked() {
                        context.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                } else if self.pending.is_some() {
                    match self.progress {
                        Some((bytes, total)) if bytes < total => {
                            ui.add(
                                egui::ProgressBar::new(bytes as f32 / total as f32)
                                    .text("Downloading CMLauncher..."),
                            );
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Working on CMLauncher...");
                            });
                        }
                    }
                } else {
                    self.options(ui);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_install_prefers_stable_while_showing_previews_and_older_releases() {
        let make = |tag: &str, preview| {
            let mut release = Update::popup_fixture();
            release.version = tag.into();
            release.preview = preview;
            release
        };
        let releases = [
            make("v2.0.0-rc.1", true),
            make("v1.9.0", false),
            make("v1.8.0-beta", true),
            make("v1.7.0", false),
        ];
        assert_eq!(default_release(&releases), Some(1));
        assert_eq!(release_label(&releases, 1), "Latest Stable - 1.9.0");
        assert_eq!(release_label(&releases, 0), "Latest Preview - 2.0.0-rc.1");
        assert_eq!(release_label(&releases, 2), "1.8.0-beta (Preview)");
        assert_eq!(release_label(&releases, 3), "1.7.0");
        assert_eq!(default_release(&releases[..1]), Some(0));
        assert_eq!(default_release(&[]), None);
    }
}
