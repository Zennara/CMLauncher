use super::{Job, Launcher};
use crate::self_update::{self, Update};
use eframe::egui;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

static RESTART_AFTER_UPDATE: AtomicBool = AtomicBool::new(false);

pub(crate) fn restart_requested() -> bool {
    RESTART_AFTER_UPDATE.load(Ordering::Acquire)
}

pub(super) enum Event {
    Checked(Result<Option<Update>, String>),
    Progress(u64, u64),
    Staged(Result<(), String>),
}

#[derive(Default)]
pub(super) struct State {
    offer: Option<Update>,
    checking: bool,
    pub(super) show_offer: bool,
    progress: Option<(u64, u64)>,
    failure: Option<String>,
    status: String,
}

impl State {
    pub fn installing(&self) -> bool {
        self.progress.is_some()
    }
}

impl Launcher {
    pub(super) fn check_launcher_update(&mut self) {
        if self.updates.checking || self.updates.installing() {
            return;
        }
        self.updates.checking = true;
        self.updates.status = "Checking GitHub for a new release...".into();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let update = self_update::check().map_err(|e| format!("{e:#}"));
            let _ = tx.send(Job::LauncherUpdate(Event::Checked(update)));
        });
    }

    pub(super) fn launcher_update_event(&mut self, event: Event) {
        match event {
            Event::Checked(result) => {
                self.updates.checking = false;
                match result {
                    Ok(Some(update)) => {
                        self.updates.status = format!("{} is available.", update.version);
                        self.updates.offer = Some(update);
                        self.updates.show_offer = true;
                        self.updates.failure = None;
                    }
                    Ok(None) => {
                        self.updates.offer = None;
                        self.updates.status = "No newer native release is available.".into();
                    }
                    Err(e) => self.updates.status = format!("Could not check for updates: {e}"),
                }
            }
            Event::Progress(bytes, total) => self.updates.progress = Some((bytes, total)),
            Event::Staged(result) => {
                self.updates.progress = None;
                match result {
                    Ok(()) => {
                        self.updates.show_offer = false;
                        RESTART_AFTER_UPDATE.store(true, Ordering::Release);
                        self.request_close = true;
                    }
                    Err(e) => self.updates.failure = Some(e),
                }
            }
        }
    }

    fn stage_launcher_update(&mut self) {
        if !self.available() || self.game_running || self.vault_pending > 0 {
            return;
        }
        let Some(update) = self.updates.offer.clone() else {
            return;
        };
        self.updates.failure = None;
        self.updates.progress = Some((0, 0));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut last = None;
            let result = self_update::stage_and_restart(&update, |received, total| {
                let now = Instant::now();
                if received == total
                    || last.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(80))
                {
                    last = Some(now);
                    let _ = tx.send(Job::LauncherUpdate(Event::Progress(received, total)));
                }
            });
            let _ = tx.send(Job::LauncherUpdate(Event::Staged(
                result.map_err(|e| format!("{e:#}")),
            )));
        });
    }

    pub(super) fn launcher_update_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Catapult {}", self_update::current_version()));
            if self.updates.offer.is_some() {
                if ui.button("View update").clicked() {
                    self.updates.show_offer = true;
                }
            } else if ui
                .add_enabled(
                    !self.updates.checking,
                    egui::Button::new("Check for updates"),
                )
                .clicked()
            {
                self.check_launcher_update();
            }
        });
        if !self.updates.status.is_empty() {
            ui.small(&self.updates.status);
        }
    }

    pub(super) fn launcher_update_dialog(&mut self, ctx: &egui::Context) {
        if !self.updates.show_offer {
            return;
        }
        let Some(update) = self.updates.offer.as_ref() else {
            return;
        };
        let mut install = false;
        let ready = self.available() && !self.game_running && self.vault_pending == 0;
        egui::Modal::new(egui::Id::new("catapult-update")).show(ctx, |ui| {
            ui.set_width(440.0_f32.min(ctx.content_rect().width() - 48.0));
            ui.heading(format!("Catapult {} is available", update.version));
            ui.label(format!(
                "Installed version: {}",
                self_update::current_version()
            ));
            ui.hyperlink_to("View release on GitHub", &update.url);
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.38)
                .show(ui, |ui| {
                    ui.label(if update.changelog.trim().is_empty() {
                        "This release has no changelog."
                    } else {
                        update.changelog.trim()
                    });
                });
            if let Some(error) = &self.updates.failure {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            if let Some((received, total)) = self.updates.progress {
                if total > 0 {
                    ui.add(
                        egui::ProgressBar::new((received as f32 / total as f32).clamp(0.0, 1.0))
                            .show_percentage(),
                    );
                } else {
                    ui.spinner();
                }
                ui.label("Preparing update...");
            } else {
                ui.separator();
                ui.horizontal(|ui| {
                    install = ui
                        .add_enabled(ready, egui::Button::new("Update and restart"))
                        .clicked();
                    if ui.button("Later").clicked() {
                        self.updates.show_offer = false;
                    }
                });
            }
        });
        if install {
            self.stage_launcher_update();
        }
    }
}
