use super::redux_versions::VersionDialog;
use super::{Job, Launcher};
use crate::redux_install::{
    Action, DepotRequest, DownloadAgain, InstallOutcome, Installer, MissingWindowsAudio, Progress,
    Slot, Status,
};
use crate::redux_package::{ReleaseChoice, ReleaseTarget};
use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText};
use launcher_core::Game;
use serde_json::json;
use std::time::{Duration, Instant};

// SteamHelper reads one bounded JSON line. Optional local sources must
// never crowd out the download request, even with long escaped paths.
fn add_reuse_sources(request: &mut serde_json::Value, sources: &[std::path::PathBuf]) {
    request["reuse_sources"] = json!([]);
    let mut budget = (64 * 1024usize).saturating_sub(request.to_string().len() + 2);
    let mut paths = Vec::new();
    for source in sources.iter().take(128).filter_map(|path| path.to_str()) {
        let len = json!(source).to_string().len() + 1;
        if len <= budget {
            paths.push(source);
            budget -= len;
        }
    }
    request["reuse_sources"] = json!(paths);
}

#[test]
fn optional_depot_paths_fit_the_helper_line_limit() {
    let mut request = json!({"id":"test", "destination":"c:\\installations", "manifest_id":"123"});
    let paths = (0..128).map(|n| {
        std::path::PathBuf::from(format!("C:\\{}\\{n}", "相\\abc".repeat(200)))
    }).collect::<Vec<_>>();
    add_reuse_sources(&mut request, &paths);
    let count = request["reuse_sources"].as_array().unwrap().len();
    assert!((1..128).contains(&count));
    assert!(request.to_string().len() + 2 <= 64 * 1024);
    add_reuse_sources(&mut request, &paths[..1]);
    assert_eq!(request["reuse_sources"], json!(&paths[..1]));
}

#[derive(Default)]
pub(super) struct State {
    pub status: Status,
    pub slot: Option<Slot>,
    pub slots: Vec<Slot>,
    pub dialog: Option<VersionDialog>,
    pub catalog: Option<Result<Vec<ReleaseChoice>, String>>,
    pub history: Option<super::patch_notes::ReduxHistory>,
    pub history_current: bool,
    pub loading_catalog: bool,
    pub retry: Option<Intent>,
    pub offer_installed: bool,
    pub progress: Option<Progress>,
    pub depot: Option<DepotRequest>,
    pub resume_install: bool,
    offer_login: bool,
    needs_windows_audio: bool,
}

impl State {
    pub fn clear_prompts(&mut self) {
        self.offer_login = false;
        self.needs_windows_audio = false;
        self.resume_install = false;
    }

    pub fn clear_depot(&mut self) {
        if self.depot.take().is_some() {
            self.progress = None;
        }
    }

    pub fn steam_error(&mut self, code: &str, message: String) -> String {
        if self.depot.is_none() {
            return message;
        }
        self.clear_depot();
        if code == "depot_access_denied"
            || message.starts_with("Steam denied depot access: AccessDenied")
        {
            return "Steam denied access to CastleMiner Z. Install CastleMiner Z locally or sign in with a Steam account that owns it, then select Install.".into();
        }
        message
    }
}

#[derive(Clone)]
pub(super) enum Intent {
    Install,
    Change(ReleaseTarget),
    Play,
}

pub(super) enum Outcome {
    Downloaded,
    Install(InstallOutcome),
    Closed,
}
pub(super) struct Failure {
    message: String,
    download_again: bool,
    needs_windows_audio: bool,
}

impl Launcher {
    pub(super) fn refresh_redux(&mut self) {
        match Installer::new(&self.store).and_then(|installer| {
            let slots = installer.slots()?;
            let slot = slots
                .iter()
                .find(|s| s.id == installer.slot().id)
                .context("Selected Redux installation no longer exists")?
                .clone();
            let status = Status {
                action: slot.action,
                version: slot.version.clone(),
            };
            Ok((status, slot, slots))
        }) {
            Ok((status, slot, slots)) => {
                self.redux.status = status;
                self.redux.slot = Some(slot);
                self.redux.slots = slots;
            }
            Err(e) => {
                self.redux.status = Status::default();
                self.redux.slot = None;
                self.redux.slots.clear();
                self.error = Some(format!("Read CMZ Redux installation: {e:#}"));
            }
        }
    }

    fn redux_job(
        &mut self,
        label: &str,
        work: impl FnOnce(Installer, &mut dyn FnMut(Progress)) -> Result<Outcome> + Send + 'static,
    ) {
        if !self.available() {
            return;
        }
        let store = self.store.clone();
        let slot = self.redux.slot.as_ref().map(|s| s.id.clone());
        let tx = self.tx.clone();
        self.busy = true;
        self.error = None;
        self.message = label.into();
        self.redux.progress = Some(Progress::waiting(label));
        self.redux.offer_login = false;
        self.redux.needs_windows_audio = false;
        std::thread::spawn(move || {
            let mut last = None;
            let mut report = |p: Progress| {
                let now = Instant::now();
                if p.fraction.is_none()
                    || last.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(50))
                    || p.fraction == Some(1.)
                {
                    last = Some(now);
                    let _ = tx.send(Job::ReduxProgress(p));
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let installer = match slot {
                    Some(id) => Installer::for_slot(&store, &id)?,
                    None => Installer::new(&store)?,
                };
                work(installer, &mut report)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("CMZ Redux operation stopped unexpectedly.")))
            .map_err(|e| Failure {
                download_again: e.is::<DownloadAgain>(),
                needs_windows_audio: e.is::<MissingWindowsAudio>(),
                message: format!("{e:#}"),
            });
            let _ = tx.send(Job::ReduxDone(result));
        });
    }

    pub(super) fn redux_primary(&mut self) {
        if !self.available() || self.game_running || self.smoke_output.is_some() {
            return;
        }
        self.redux.offer_installed = false;
        self.redux.retry = None;
        match self.redux.status.action {
            Action::Download => self.redux_job("Finding the CMZ Redux release", |installer, p| {
                installer.download(p)?;
                Ok(Outcome::Downloaded)
            }),
            Action::Install => self.redux_intent(Intent::Install),
            Action::Launch => self.redux_intent(Intent::Play),
        }
    }

    pub(super) fn redux_intent(&mut self, intent: Intent) {
        let steam = self.settings.steam_root.clone();
        let tx = self.tx.clone();
        let show_console = self.settings.show_game_console;
        self.redux.retry = Some(intent.clone());
        self.redux.offer_installed = false;
        let label = match &intent {
            Intent::Play => "Checking CMZ Redux before launch",
            Intent::Install => "Checking for CastleMiner Z",
            Intent::Change(_) => "Changing CMZ Redux version",
        };
        self.redux_job(label, move |installer, p| {
            let result = match intent {
                Intent::Install => installer.install(steam.as_deref(), p)?,
                Intent::Change(target) => installer.change_version(target, steam.as_deref(), p)?,
                Intent::Play => match installer.prepare_play(steam.as_deref(), p)? {
                    InstallOutcome::Ready => return launch(&installer, &tx, show_console),
                    depot => depot,
                },
            };
            Ok(Outcome::Install(result))
        });
    }

    pub(super) fn redux_done(&mut self, result: Result<Outcome, Failure>) {
        self.busy = false;
        self.game_running = false;
        self.redux.progress = None;
        self.refresh_redux();
        self.redux.offer_installed = false;
        match result {
            Ok(Outcome::Install(InstallOutcome::NeedsSteam(depot))) => {
                self.redux.offer_installed = matches!(self.redux.retry, Some(Intent::Play));
                if !self.signed_in {
                    self.error = Some(format!("{} Install CastleMiner Z through Steam, or sign in with an account that owns it to download the compatible files.", depot.reason));
                    self.redux.offer_login = true;
                    return;
                }
                let id = self.request_id("redux-depot");
                self.active_request = id.clone();
                let mut request = json!({"id":id, "command":"download", "app_id":Game::Cmz.app_id(), "depot_id":Game::Cmz.depot_id(),
                    "manifest_id":depot.manifest(), "branch":"public", "destination":depot.destination()});
                add_reuse_sources(&mut request, &depot.reuse_sources);
                self.operation = "Downloading CastleMiner Z from Steam".into();
                self.redux.progress = Some(Progress::waiting(&self.operation));
                self.progress = (0, 0);
                self.redux.depot = Some(depot);
                if !self.send(request) {
                    self.redux.clear_depot();
                }
            }
            Ok(Outcome::Downloaded) => {
                self.message =
                    "CMZ Redux downloaded. Select Install to prepare your game files.".into()
            }
            Ok(Outcome::Install(InstallOutcome::Ready)) => {
                self.artwork_dirty = true;
                self.message = "CMZ Redux is installed and ready to launch.".into()
            }
            Ok(Outcome::Closed) => self.message = "CMZ Redux closed.".into(),
            Err(e) => {
                self.redux.offer_installed = matches!(self.redux.retry, Some(Intent::Play))
                    && self.redux.status.action == Action::Launch;
                self.redux.needs_windows_audio = e.needs_windows_audio;
                if e.download_again {
                    self.redux.status.action = Action::Download
                }
                self.error = Some(e.message);
            }
        }
    }

    pub(super) fn finish_redux_depot(&mut self, depot: DepotRequest) {
        let play = matches!(self.redux.retry, Some(Intent::Play));
        let show_console = self.settings.show_game_console;
        let tx = self.tx.clone();
        self.redux_job(
            "Verifying the CastleMiner Z download",
            move |installer, p| {
                installer.finish_depot(depot, p)?;
                if play {
                    return launch(&installer, &tx, show_console);
                }
                Ok(Outcome::Install(InstallOutcome::Ready))
            },
        );
    }

    pub(super) fn redux_button(&mut self, ui: &mut egui::Ui) {
        let button = egui::Button::new(
            RichText::new(self.redux.status.action.label().to_uppercase())
                .size(16.)
                .strong()
                .color(Color32::WHITE),
        )
        .fill(super::shell::ACCENT)
        .corner_radius(4.)
        .min_size(egui::vec2(202., 46.));
        let play = ui.add_enabled(self.available() && !self.game_running, button);
        let play = self.library_nav.bar.track(4, play);
        if self
            .play_shortcut
            .clicked(ui, play, self.redux.status.action == Action::Launch)
        {
            self.redux_primary();
        }
        if self.redux.offer_installed
            && self.redux.status.action == Action::Launch
            && self
                .library_nav
                .bar
                .track(
                    3,
                    ui.add_enabled(
                        self.available(),
                        egui::Button::new("Play installed version"),
                    ),
                )
                .clicked()
        {
            self.redux.offer_installed = false;
            self.redux.retry = None;
            let tx = self.tx.clone();
            let show_console = self.settings.show_game_console;
            self.redux_job("Starting installed CMZ Redux", move |i, _| launch(&i, &tx, show_console));
        }
        if self.redux.offer_login
            && !self.signed_in
            && self
                .library_nav
                .bar
                .track(
                    2,
                    ui.add_enabled(self.available(), egui::Button::new("Sign in to Steam")),
                )
                .clicked()
        {
            self.redux.resume_install = true;
            self.open_account();
        }
        if self.redux.needs_windows_audio {
            let link = ui.hyperlink_to(
                "Get the DirectX runtime",
                "https://www.microsoft.com/en-us/download/details.aspx?id=8109",
            );
            self.library_nav.bar.track(1, link);
        }
    }

    pub(super) fn redux_progress_bar(&mut self, root: &mut egui::Ui) {
        let Some(p) = self.redux.progress.as_ref() else {
            return;
        };
        let mut cancel = false;
        egui::Panel::bottom("redux-progress")
            .frame(
                egui::Frame::new()
                    .inner_margin(10.)
                    .fill(Color32::from_gray(27)),
            )
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(&p.label);
                    if self.redux.depot.is_some() {
                        cancel = ui.small_button("Cancel").clicked();
                    }
                });
                let mut bar = egui::ProgressBar::new(p.fraction.unwrap_or(0.))
                    .desired_width(ui.available_width())
                    .fill(super::shell::ACCENT);
                if p.fraction.is_some() {
                    bar = bar.show_percentage();
                } else {
                    bar = bar.animate(true);
                }
                ui.add(bar);
            });
        if cancel {
            self.cancel()
        }
    }
}

fn launch(
    installer: &Installer,
    tx: &std::sync::mpsc::Sender<Job>,
    show_console: bool,
) -> Result<Outcome> {
    let (mut child, started) = installer.launch(show_console)?;
    let _ = tx.send(Job::GameStarted(
        super::Played::Redux(installer.slot().id.clone()),
        humantime::format_rfc3339_seconds(started).to_string(),
    ));
    let status = child.wait().context("Wait for CMZ Redux")?;
    anyhow::ensure!(status.success(), "CMZ Redux exited with {status}.");
    Ok(Outcome::Closed)
}
