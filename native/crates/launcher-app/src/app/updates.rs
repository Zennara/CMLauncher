use super::{notes, prompts, Job, Launcher};
use crate::self_update::{self, Check, Update};
use eframe::egui;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

static RESTART_AFTER_UPDATE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::super::tests::app;
    use super::*;

    #[test]
    fn release_notes_wrap_and_emphasize_commands_and_installer_names() {
        let mut app = app();
        let mut update = Update::popup_fixture();
        update.changelog = concat!(
            "Open **Settings**, enable **Receive preview launcher builds**, ",
            "and choose **Check for Updates**.\n\n",
            "For a new installation, use **CMLauncher-Online-Setup-windows-x64.exe** ",
            "or **CMLauncher-Online-Install-linux-x64.desktop**."
        )
        .into();
        app.launcher_update_event(Event::Checked(Ok(Check {
            updates: vec![update],
            history: vec![],
        })));
        let ctx = egui::Context::default();
        let mut draw = || {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(390., 900.),
                )),
                ..Default::default()
            };
            crate::app::test_frame(&ctx, input, |ui| app.launcher_update_dialog(ui.ctx()))
        };
        draw();
        let frame = draw();
        let mut bold = Vec::new();
        for shape in &frame.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                assert!(!text.galley.text().contains("**"));
                if text
                    .galley
                    .job
                    .sections
                    .iter()
                    .any(|s| s.format.extra_letter_spacing > 0.)
                {
                    assert!(text.visual_bounding_rect().right() <= shape.clip_rect.right() + 1.);
                    bold.push(text.galley.text());
                }
            }
        }
        for expected in [
            "Settings",
            "Receive preview launcher builds",
            "Check for Updates",
            "CMLauncher-Online-Setup-windows-x64.exe",
            "CMLauncher-Online-Install-linux-x64.desktop",
        ] {
            assert!(bold.contains(&expected), "Missing {expected} in {bold:?}");
        }
    }

    #[test]
    fn browsing_history_is_silent_and_failed_refresh_keeps_the_notes() {
        let mut app = app();
        app.updates.source = CheckSource::History;
        app.updates.checking = true;
        app.launcher_update_event(Event::Checked(Ok(Check {
            updates: vec![Update::popup_fixture()],
            history: vec![
                self_update::Changelog {
                    tag: "v1.0.1".into(),
                    body: "\u{feff}**Fixed** a bug.".into(),
                },
                self_update::Changelog {
                    tag: "v1.0.0".into(),
                    body: "Initial release.".into(),
                },
            ],
        })));
        assert!(!app.updates.show_offer);
        app.load_launcher_history();
        assert!(!app.updates.checking);
        app.updates.source = CheckSource::Manual;
        app.launcher_update_event(Event::Checked(Err("offline".into())));
        let ctx = egui::Context::default();
        let frame = crate::app::test_frame(&ctx, Default::default(), |root| {
            egui::CentralPanel::default().show(root, |ui| app.whats_new(ui, 0.));
        });
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for expected in [
            "What's New",
            concat!("Installed version: ", env!("CMLAUNCHER_DISPLAY_VERSION")),
            "Check for Updates",
            "Could not check for updates: offline",
            "v1.0.1",
            "Fixed",
            "v1.0.0",
            "Initial release.",
        ] {
            assert!(
                labels.contains(&expected),
                "Missing {expected} in {labels:?}"
            );
        }
        assert!(!labels
            .iter()
            .any(|s| s.contains("**") || s.contains('\u{feff}')));
    }

    #[test]
    fn y_checks_for_updates_from_whats_new_and_settings() {
        use crate::app::{test_frame, Action, Page};

        for page in [Page::Changelog, Page::Settings] {
            let mut app = app();
            app.proceed_offline();
            app.smoke_output = Some(app.store.root().to_owned());
            app.page = page;
            // Reuse an in-flight history request so this test never needs GitHub.
            app.updates.source = CheckSource::History;
            app.updates.checking = true;
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            app.controller_input(&ctx, &mut input, vec![Action::North]);
            let frame = test_frame(&ctx, input, |ui| app.shell(ui));
            assert_eq!(app.page, page);
            assert!(app.updates.source == CheckSource::Manual, "{page:?}");
            assert!(!app.take_refresh(&ctx));
            for label in ["Y", "Check for Updates"] {
                assert!(
                    frame.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Text(t) if t.galley.text() == label
                    )),
                    "Missing {label} on {page:?}"
                );
            }
        }
    }

    #[test]
    fn manual_check_bypasses_saved_opt_out_and_reuses_the_release_dialog() {
        let mut app = app();
        let ctx = egui::Context::default();
        for source in [CheckSource::Startup, CheckSource::Manual] {
            if source == CheckSource::Manual {
                app.set_launcher_update_prompts(false);
                assert!(
                    !app.store
                        .load_settings()
                        .unwrap()
                        .show_launcher_update_prompts
                );
                app.check_launcher_update(CheckSource::Startup);
                assert!(!app.updates.checking);
                // A click during a pending startup check reuses that request.
                app.updates.checking = true;
                app.check_launcher_update(CheckSource::Manual);
            }
            app.launcher_update_event(Event::Checked(Ok(Check {
                updates: vec![Update::popup_fixture()],
                history: vec![],
            })));
            let draw = |app: &mut Launcher| {
                crate::app::test_frame(&ctx, Default::default(), |ui| {
                    app.launcher_update_dialog(ui.ctx())
                })
            };
            draw(&mut app);
            let frame = draw(&mut app);
            let labels: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect();
            for expected in [
                "CMLauncher v1.0.1 is available",
                "Added Linux support.",
                "View release on GitHub",
                "Later",
                "Update and restart",
            ] {
                assert!(
                    labels.contains(&expected),
                    "Missing {expected} in {labels:?}"
                );
            }
            assert_eq!(
                labels.contains(&"Don't show again"),
                source == CheckSource::Startup
            );
            app.dismiss_dialog();
            assert!(!app.updates.show_offer && !app.updates.installing());
        }
    }
}

pub(crate) fn restart_requested() -> bool {
    RESTART_AFTER_UPDATE.load(Ordering::Acquire)
}

pub(super) enum Event {
    Checked(Result<Check, String>),
    Progress(u64, u64),
    Staged(Result<(), String>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum CheckSource {
    #[default]
    Startup,
    History,
    Manual,
}

#[derive(Default)]
pub(super) struct State {
    source: CheckSource,
    offer: Option<(Update, notes::Notes)>,
    history: Option<Vec<(String, notes::Notes)>>,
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
    pub(super) fn load_launcher_history(&mut self) {
        if self.smoke_output.is_none() && self.updates.history.is_none() && !self.updates.checking {
            self.check_launcher_update(CheckSource::History);
        }
    }

    pub(super) fn check_launcher_update(&mut self, source: CheckSource) {
        if self.updates.installing()
            || (source == CheckSource::Startup && !self.settings.show_launcher_update_prompts)
        {
            return;
        }
        self.updates.source = source;
        if self.updates.checking {
            return;
        }
        self.updates.checking = true;
        self.updates.status = if source == CheckSource::History {
            "Loading release notes from GitHub..."
        } else {
            "Checking GitHub for a new release..."
        }
        .into();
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
                let check = match result {
                    Ok(check) => check,
                    Err(e) => {
                        self.updates.status = format!("Could not check for updates: {e}");
                        return;
                    }
                };
                let previews =
                    self_update::previews_enabled(self.settings.preview_launcher_updates);
                let update = check.offer(previews).cloned();
                self.updates.history = Some(
                    check
                        .history
                        .into_iter()
                        .map(|entry| (entry.tag, notes::Notes::parse(&entry.body)))
                        .collect(),
                );
                if let Some(update) = update {
                    self.updates.status = format!("{} is available.", update.version);
                    let notes = notes::Notes::parse(&update.changelog);
                    self.updates.offer = Some((update, notes));
                    self.updates.show_offer = self.updates.source == CheckSource::Manual
                        || (self.updates.source == CheckSource::Startup
                            && self.settings.show_launcher_update_prompts);
                    self.updates.failure = None;
                } else {
                    self.updates.offer = None;
                    self.updates.status = "No updates available.".into();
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
        let Some((update, _)) = &self.updates.offer else {
            return;
        };
        let update = update.clone();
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
        self.launcher_update_check_ui(ui, "CMLauncher");
        if !self.updates.status.is_empty() {
            ui.small(&self.updates.status);
        }
        if self.updates.offer.is_some()
            && !self.updates.checking
            && ui.button("View update").clicked()
        {
            self.updates.source = CheckSource::Manual;
            self.updates.show_offer = true;
        }
        let mut enabled = self.settings.show_launcher_update_prompts;
        if ui
            .checkbox(&mut enabled, "Show update prompts on startup")
            .changed()
        {
            self.set_launcher_update_prompts(enabled);
        }
        let mut previews = self_update::previews_enabled(self.settings.preview_launcher_updates);
        if ui
            .checkbox(&mut previews, "Receive preview launcher builds")
            .on_hover_text("Alpha, beta and release candidate builds. They may be less stable.")
            .changed()
        {
            self.set_launcher_previews(previews);
        }
        // The installed build is itself a preview: switching off never downgrades it.
        if !previews && self_update::previews_enabled(None) {
            ui.small(
                "You'll move to the next stable release when it's newer than your current build.",
            );
        }
    }

    fn set_launcher_previews(&mut self, enabled: bool) {
        let mut settings = self.settings.clone();
        settings.preview_launcher_updates = Some(enabled);
        match self.store.save_settings(&settings) {
            Ok(()) => {
                self.settings = settings;
                self.updates.offer = None;
                self.updates.status.clear();
            }
            Err(e) => self.error = Some(format!("Save preview update preference: {e:#}")),
        }
    }

    fn set_launcher_update_prompts(&mut self, enabled: bool) {
        let mut settings = self.settings.clone();
        settings.show_launcher_update_prompts = enabled;
        match self.store.save_settings(&settings) {
            Ok(()) => self.settings = settings,
            Err(e) => self.error = Some(format!("Save update preference: {e:#}")),
        }
    }

    fn launcher_update_check_ui(&mut self, ui: &mut egui::Ui, label: &str) {
        ui.horizontal(|ui| {
            ui.label(format!("{label} {}", env!("CMLAUNCHER_DISPLAY_VERSION")));
            let check = prompts::button(
                ui,
                self.play_shortcut.icon,
                prompts::Glyph::North,
                "Check for Updates",
                !self.updates.installing()
                    && !(self.updates.checking && self.updates.source == CheckSource::Manual),
                false,
            );
            if check.clicked() || (check.enabled() && self.take_refresh(ui.ctx())) {
                self.check_launcher_update(CheckSource::Manual);
            }
        });
    }

    pub(super) fn whats_new(&mut self, ui: &mut egui::Ui, scroll: f32) -> bool {
        ui.heading("What's New");
        self.launcher_update_check_ui(ui, "Installed version:");
        if !self.updates.status.is_empty()
            && (self.updates.checking
                || self.updates.history.is_none()
                || self.updates.source == CheckSource::Manual)
        {
            ui.small(&self.updates.status);
        }
        let Some(history) = &self.updates.history else {
            return false;
        };
        notes::history(
            ui,
            "launcher-history",
            history.iter().map(|(tag, notes)| (tag.as_str(), notes)),
            scroll,
        )
    }

    pub(super) fn launcher_update_dialog(&mut self, ctx: &egui::Context) {
        if !self.updates.show_offer {
            return;
        }
        let Some((update, notes)) = &self.updates.offer else {
            return;
        };
        let mut install = false;
        let mut suppress = !self.settings.show_launcher_update_prompts;
        let mut preference_changed = false;
        let ready = self.available() && !self.game_running && self.vault_pending == 0;
        egui::Modal::new(egui::Id::unique("cmlauncher-update")).show(ctx, |ui| {
            ui.set_width(440.0_f32.min(ctx.content_rect().width() - 48.0));
            ui.heading(if update.preview {
                format!("CMLauncher {} (Preview) is available", update.version)
            } else {
                format!("CMLauncher {} is available", update.version)
            });
            ui.label(concat!(
                "Installed version: ",
                env!("CMLAUNCHER_DISPLAY_VERSION")
            ));
            ui.hyperlink_to("View release on GitHub", &update.url);
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.38)
                .show(ui, |ui| notes.show(ui));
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
                if self.updates.source == CheckSource::Startup {
                    preference_changed = ui.checkbox(&mut suppress, "Don't show again").changed();
                }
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
        if preference_changed {
            self.set_launcher_update_prompts(!suppress);
        }
        if install {
            self.stage_launcher_update();
        }
    }
}
