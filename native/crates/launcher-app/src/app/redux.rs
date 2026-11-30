use super::{Job, Launcher, Page};
use crate::redux_install::{
    Action, DepotRequest, DownloadAgain, InstallOutcome, Installer, MissingWindowsAudio, Progress,
    Status,
};
use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText};
use launcher_core::Game;
use serde_json::json;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct State {
    pub status: Status,
    pub progress: Option<Progress>,
    pub depot: Option<DepotRequest>,
    pub resume_install: bool,
    offer_login: bool,
    needs_windows_audio: bool,
}

impl State {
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
        match Installer::new(&self.store).and_then(|i| i.status()) {
            Ok(status) => self.redux.status = status,
            Err(e) => {
                self.redux.status = Status::default();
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
                work(Installer::new(&store)?, &mut report)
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
        match self.redux.status.action {
            Action::Download => self.redux_job("Finding the CMZ Redux release", |installer, p| {
                installer.download(p)?;
                Ok(Outcome::Downloaded)
            }),
            Action::Install => {
                let steam = self.settings.steam_root.clone();
                self.redux_job("Checking for CastleMiner Z", move |installer, p| {
                    Ok(Outcome::Install(installer.install(steam.as_deref(), p)?))
                });
            }
            Action::Launch => {
                let tx = self.tx.clone();
                self.redux_job("Starting CMZ Redux", move |installer, _| {
                    let mut child = installer.launch()?;
                    let _ = tx.send(Job::GameStarted);
                    let status = child.wait().context("Wait for CMZ Redux")?;
                    anyhow::ensure!(status.success(), "CMZ Redux exited with {status}.");
                    Ok(Outcome::Closed)
                });
            }
        }
    }

    pub(super) fn redux_done(&mut self, result: Result<Outcome, Failure>) {
        self.busy = false;
        self.game_running = false;
        self.redux.progress = None;
        self.refresh_redux();
        match result {
            Ok(Outcome::Install(InstallOutcome::NeedsSteam(depot))) => {
                if !self.signed_in {
                    self.error = Some(format!("{} Install CastleMiner Z through Steam, or sign in with an account that owns it to download the compatible files.", depot.reason));
                    self.redux.offer_login = true;
                    return;
                }
                let id = self.request_id("redux-depot");
                self.active_request = id.clone();
                let request = json!({"id":id, "command":"download", "app_id":Game::Cmz.app_id(), "depot_id":Game::Cmz.depot_id(),
                    "manifest_id":depot.manifest(), "branch":"public", "destination":depot.destination()});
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
                self.redux.needs_windows_audio = e.needs_windows_audio;
                if e.download_again {
                    self.redux.status.action = Action::Download
                }
                self.error = Some(e.message);
            }
        }
    }

    pub(super) fn finish_redux_depot(&mut self, depot: DepotRequest) {
        self.redux_job(
            "Verifying the CastleMiner Z download",
            move |installer, p| {
                installer.finish_depot(depot, p)?;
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
        if ui
            .add_enabled(self.available() && !self.game_running, button)
            .clicked()
        {
            self.redux_primary();
        }
        if self.redux.offer_login
            && !self.signed_in
            && ui
                .add_enabled(self.available(), egui::Button::new("Sign in to Steam"))
                .clicked()
        {
            self.redux.resume_install = true;
            self.page = Page::Steam;
        }
        if self.redux.needs_windows_audio {
            ui.hyperlink_to(
                "Get the DirectX runtime",
                "https://www.microsoft.com/en-us/download/details.aspx?id=8109",
            );
        }
    }

    pub(super) fn redux_library(&self, ui: &mut egui::Ui) {
        ui.heading("Installations");
        ui.add_space(12.);
        match self.redux.status.action {
            Action::Download => {
                ui.label("CMZ Redux has not been downloaded.");
            }
            action => {
                ui.heading("CMZ Redux");
                if let Some(version) = &self.redux.status.version {
                    ui.label(version);
                }
                ui.label(
                    if action == Action::Install && self.redux.progress.is_some() {
                        "Installing…"
                    } else if action == Action::Launch {
                        "Installed"
                    } else {
                        "Downloaded. Select Install to prepare your CastleMiner Z files."
                    },
                );
            }
        }
    }

    pub(super) fn redux_progress_bar(&mut self, ctx: &egui::Context) {
        let Some(p) = self.redux.progress.as_ref() else {
            return;
        };
        let mut cancel = false;
        egui::TopBottomPanel::bottom("redux-progress")
            .frame(
                egui::Frame::new()
                    .inner_margin(10.)
                    .fill(Color32::from_gray(27)),
            )
            .show(ctx, |ui| {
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
