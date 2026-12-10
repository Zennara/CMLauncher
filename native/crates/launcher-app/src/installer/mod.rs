mod files;
mod steam;

use anyhow::{ensure, Context, Result};
use eframe::egui;
pub(crate) use files::launch_guard;
use std::{path::PathBuf, sync::mpsc, time::Duration};

enum Mode {
    Install(PathBuf),
    Steam(PathBuf),
    Uninstall(PathBuf),
}

pub(crate) fn run_requested() -> Result<bool> {
    let mut args = std::env::args_os().skip(1);
    let Some(action) = args.next() else {
        return Ok(false);
    };
    if action == "--cmlauncher-full-version" {
        println!("{}", env!("CMLAUNCHER_VERSION"));
        return Ok(true);
    }
    #[cfg(windows)]
    if action == "--installer-shortcuts" {
        let target = PathBuf::from(
            args.next()
                .context("Shortcut setup requires an installation directory")?,
        );
        let paths: Vec<_> = args.map(PathBuf::from).collect();
        ensure!(
            !paths.is_empty() && paths.len() <= 2,
            "Shortcut setup requires one or two paths."
        );
        files::windows_shortcuts(&target, &paths)?;
        return Ok(true);
    }
    if action == "--install-headless" || action == "--uninstall-headless" {
        let first = PathBuf::from(args.next().context("Setup requires a directory")?);
        if action == "--install-headless" {
            let target = PathBuf::from(
                args.next()
                    .context("Setup requires an installation directory")?,
            );
            ensure!(args.next().is_none(), "Unexpected setup argument.");
            files::install(&first, &target, false)?;
        } else {
            ensure!(args.next().is_none(), "Unexpected uninstall argument.");
            files::uninstall(&first)?;
        }
        return Ok(true);
    }
    let mode = if action == "--install-from" {
        Mode::Install(PathBuf::from(
            args.next()
                .context("--install-from requires a package directory")?,
        ))
    } else if action == "--setup-steam" {
        Mode::Steam(std::env::current_exe()?)
    } else if action == "--uninstall-launcher" {
        Mode::Uninstall(
            std::env::current_exe()?
                .parent()
                .context("Launcher has no installation directory")?
                .into(),
        )
    } else {
        return Ok(false);
    };
    ensure!(args.next().is_none(), "Unexpected setup argument.");
    let state = Setup::new(mode)?;
    let mut options = crate::native_options(&crate::app::Options::default(), false);
    options.viewport = egui::ViewportBuilder::default()
        .with_title("CMLauncher Setup")
        .with_inner_size([660., 480.])
        .with_min_inner_size([560., 400.])
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!(
            "../../assets/cmlauncher.png"
        ))?);
    eframe::run_native(
        "CMLauncher Setup",
        options,
        Box::new(move |context| {
            context.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(state))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Open CMLauncher setup: {error}"))?;
    Ok(true)
}

struct Setup {
    mode: Mode,
    target: String,
    profiles: Vec<steam::Profile>,
    selected: Option<usize>,
    desktop: bool,
    add_steam: bool,
    steam_running: bool,
    restart_allowed: bool,
    pending: Option<mpsc::Receiver<Result<(), String>>>,
    installed: bool,
    error: Option<String>,
}

impl Setup {
    fn new(mode: Mode) -> Result<Self> {
        let profiles = steam::profiles();
        let selected = (profiles.len() == 1).then_some(0);
        let target = match &mode {
            Mode::Install(_) => files::destination()?,
            Mode::Steam(executable) => executable
                .parent()
                .context("Launcher has no directory")?
                .into(),
            Mode::Uninstall(target) => target.clone(),
        };
        let add_steam =
            matches!(mode, Mode::Steam(_)) || (cfg!(target_os = "linux") && selected.is_some());
        Ok(Self {
            mode,
            target: target.to_string_lossy().into_owned(),
            profiles,
            selected,
            desktop: false,
            add_steam,
            steam_running: steam::running()?,
            restart_allowed: false,
            pending: None,
            installed: false,
            error: None,
        })
    }

    fn start(&mut self) {
        let target = PathBuf::from(&self.target);
        let source = match &self.mode {
            Mode::Install(path) => Some(path.clone()),
            _ => None,
        };
        let uninstall = matches!(self.mode, Mode::Uninstall(_));
        let executable = match &self.mode {
            Mode::Steam(path) => path.clone(),
            _ => target.join(files::executable()),
        };
        let profile = self
            .add_steam
            .then(|| {
                self.selected
                    .and_then(|index| self.profiles.get(index).cloned())
            })
            .flatten();
        let desktop = self.desktop;
        let restart = self.restart_allowed;
        let (sender, receiver) = mpsc::channel();
        self.error = None;
        self.pending = Some(receiver);
        std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                if uninstall {
                    files::uninstall(&target)?;
                } else {
                    if let Some(source) = source {
                        files::install(&source, &target, desktop)?;
                    }
                    if let Some(profile) = profile {
                        steam::add(&profile, &executable, restart)?;
                    }
                }
                Ok(())
            })()
            .map_err(|error| format!("{error:#}"));
            let _ = sender.send(result);
        });
    }
}

impl eframe::App for Setup {
    fn update(&mut self, context: &egui::Context, _: &mut eframe::Frame) {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(Ok(())) => {
                    self.installed = true;
                    self.pending = None;
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    self.pending = None;
                    self.steam_running = steam::running().unwrap_or(true);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("Setup stopped unexpectedly. Try again.".into());
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if self.pending.is_some() && context.input(|input| input.viewport().close_requested()) {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let uninstall = matches!(self.mode, Mode::Uninstall(_));
        let steam_only = matches!(self.mode, Mode::Steam(_));
        egui::CentralPanel::default().show(context, |ui| {
            ui.add_space(12.);
            ui.heading(if uninstall { "Uninstall CMLauncher" } else if steam_only { "Add CMLauncher to Steam" } else { "Install CMLauncher" });
            ui.add_space(12.);
            if self.installed {
                ui.label(if uninstall { "CMLauncher was uninstalled. Your game library and saves are kept." }
                    else if steam_only { "CMLauncher is in your Steam library. On SteamOS, you can open it in Gaming Mode." }
                    else { "CMLauncher is installed and ready to use." });
                ui.add_space(12.);
                if !uninstall && ui.button("Open CMLauncher").clicked() {
                    let path = PathBuf::from(&self.target).join(files::executable());
                    match steam::hidden(&mut std::process::Command::new(path)).spawn() {
                        Ok(_) => context.send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if ui.button("Close").clicked() { context.send_viewport_cmd(egui::ViewportCommand::Close); }
            } else {
                ui.add_enabled_ui(self.pending.is_none(), |ui| {
                    if matches!(self.mode, Mode::Install(_)) {
                        ui.label("Installation folder");
                        ui.add(egui::TextEdit::singleline(&mut self.target).desired_width(f32::INFINITY));
                        ui.add_space(8.);
                        ui.checkbox(&mut self.desktop, "Create a desktop shortcut");
                    } else { ui.label(&self.target); }
                    if uninstall {
                        ui.label("Application files and generated desktop shortcuts will be removed. Your game library, saves, and Steam controller settings are kept.");
                        ui.add_space(12.);
                    } else {
                        if !steam_only { ui.checkbox(&mut self.add_steam, "Add CMLauncher to Steam"); }
                        if self.add_steam {
                            egui::ComboBox::from_id_salt("steam-profile")
                                .selected_text(self.selected.map(|index| self.profiles[index].label.as_str()).unwrap_or("Choose your Steam account"))
                                .show_ui(ui, |ui| {
                                    for (index, profile) in self.profiles.iter().enumerate() {
                                        ui.selectable_value(&mut self.selected, Some(index), &profile.label);
                                    }
                                });
                            if self.profiles.is_empty() { ui.label("Sign in to Steam once, then reopen setup to create its Gaming Mode shortcut."); }
                            if self.steam_running {
                                ui.add_space(8.);
                                ui.label("Steam is running. Save and close any games before allowing a restart.");
                                ui.checkbox(&mut self.restart_allowed, "Allow Steam to close and restart for shortcut setup");
                            }
                        }
                    }
                    ui.add_space(16.);
                    let ready = uninstall || (!self.add_steam || (self.selected.is_some() && (!self.steam_running || self.restart_allowed)));
                    let label = if uninstall { "Uninstall" } else if steam_only { "Add to Steam" } else { "Install" };
                    if ui.add_enabled(ready, egui::Button::new(label).fill(egui::Color32::from_rgb(183, 28, 28))).clicked() { self.start(); }
                });
                if self.pending.is_some() { ui.horizontal(|ui| { ui.spinner(); ui.label("Completing setup…"); }); }
            }
            if let Some(error) = &self.error { ui.add_space(12.); ui.colored_label(egui::Color32::from_rgb(255, 150, 140), error); }
        });
        if self.pending.is_some() {
            context.request_repaint_after(Duration::from_millis(100));
        }
    }
}
