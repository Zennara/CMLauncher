use super::{redux::Intent, Job, Launcher};
use crate::{
    redux_install::{Action, Installer, Slot},
    redux_package::{self, ReleaseChoice, ReleaseTarget},
};
use anyhow::Result;
use eframe::egui;

pub(super) struct VersionDialog {
    slot_id: Option<String>,
    name: String,
    target: ReleaseTarget,
    warning: bool,
    error: Option<String>,
}

fn target_name(target: &ReleaseTarget, version: Option<&str>) -> String {
    let channel = match target {
        ReleaseTarget::Stable => "Latest Stable",
        ReleaseTarget::Preview => "Latest Preview",
        ReleaseTarget::Pinned(tag) => return tag.clone(),
    };
    match version {
        Some(version) => format!("{channel} ({version})"),
        None => channel.into(),
    }
}

fn candidate<'a>(target: &'a ReleaseTarget, releases: &'a [ReleaseChoice]) -> Option<&'a str> {
    match target {
        ReleaseTarget::Pinned(tag) => Some(tag),
        ReleaseTarget::Stable | ReleaseTarget::Preview => releases
            .iter()
            .find(|r| r.prerelease == (*target == ReleaseTarget::Preview))
            .map(|r| r.tag.as_str()),
    }
}

impl VersionDialog {
    pub fn editable_name(&mut self) -> Option<&mut String> {
        if self.slot_id.is_none() && !self.warning {
            Some(&mut self.name)
        } else {
            None
        }
    }
}

impl Launcher {
    fn redux_catalog(&mut self) {
        if self.redux.loading_catalog {
            return;
        }
        self.redux.loading_catalog = true;
        self.redux.catalog = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = redux_package::list_releases().map_err(|e| format!("{e:#}"));
            let _ = tx.send(Job::ReduxCatalog(result));
        });
    }

    fn open_version_dialog(&mut self, existing: Option<&Slot>) {
        self.redux.dialog = Some(VersionDialog {
            slot_id: existing.map(|s| s.id.clone()),
            name: existing.map(|s| s.name.clone()).unwrap_or_default(),
            target: existing
                .map(|s| s.target.clone())
                .unwrap_or(ReleaseTarget::Preview),
            warning: false,
            error: None,
        });
        self.redux_catalog();
    }

    pub(super) fn redux_slot_picker(&mut self, ui: &mut egui::Ui) {
        let Some(slot) = &self.redux.slot else { return };
        let selected = format!(
            "{}\n{}",
            slot.name,
            target_name(&slot.target, self.redux.status.version.as_deref())
        );
        let mut select = None;
        ui.add_enabled_ui(self.available() && !self.game_running, |ui| {
            egui::ComboBox::from_id_salt("redux-installation")
                .width(230.)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for choice in &self.redux.slots {
                        let version = choice.version.as_deref();
                        let label =
                            format!("{}   {}", choice.name, target_name(&choice.target, version));
                        if ui.selectable_label(choice.id == slot.id, label).clicked()
                            && choice.id != slot.id
                        {
                            select = Some(choice.id.clone());
                        }
                    }
                });
        });
        if let Some(id) = select {
            self.select_redux_slot(&id);
        }
    }

    fn select_redux_slot(&mut self, id: &str) {
        match Installer::new(&self.store).and_then(|i| i.select(id)) {
            Ok(_) => {
                self.clear_redux_selection();
                self.refresh_redux();
            }
            Err(e) => self.error = Some(format!("Select installation: {e:#}")),
        }
    }

    fn clear_redux_selection(&mut self) {
        self.error = None;
        self.redux.retry = None;
        self.redux.offer_installed = false;
        self.redux.clear_prompts();
    }

    pub(super) fn redux_library(&mut self, ui: &mut egui::Ui) {
        ui.heading("Installations");
        let ready = self.available() && !self.game_running && self.smoke_output.is_none();
        if ui
            .add_enabled(ready, egui::Button::new("New installation"))
            .clicked()
        {
            self.open_version_dialog(None);
        }
        let mut select = None;
        let mut edit = None;
        egui::ScrollArea::vertical()
            .id_salt("redux-slots")
            .show(ui, |ui| {
                for slot in &self.redux.slots {
                    let active = self.redux.slot.as_ref().is_some_and(|s| s.id == slot.id);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(ready, egui::Button::selectable(active, &slot.name))
                            .clicked()
                            && !active
                        {
                            select = Some(slot.id.clone());
                        }
                        let version = slot.version.as_deref();
                        ui.label(target_name(&slot.target, version));
                        if active
                            && ui
                                .add_enabled(ready, egui::Button::new("Change version"))
                                .clicked()
                        {
                            edit = Some(slot.clone());
                        }
                    });
                    if active {
                        ui.small(match self.redux.status.action {
                            Action::Download => "Ready to download",
                            Action::Install => {
                                "Downloaded. Select Install to prepare your game files."
                            }
                            Action::Launch => "Installed",
                        });
                    }
                }
            });
        if let Some(id) = select {
            self.select_redux_slot(&id);
        }
        if let Some(slot) = edit {
            self.open_version_dialog(Some(&slot));
        }
    }

    pub(super) fn redux_version_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.redux.dialog.take() else {
            return;
        };
        let mut close = false;
        let mut refresh = false;
        let mut apply = false;
        let list = self
            .redux
            .catalog
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let target = target_name(&dialog.target, candidate(&dialog.target, list));
        let editing = dialog.slot_id.is_some();
        let modal = egui::Modal::new(egui::Id::new("redux-version-dialog"));
        modal.show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 48.0));
            if dialog.warning {
                ui.heading("Change installation version?");
                if let Some(slot) = &self.redux.slot {
                    let from = target_name(&slot.target, self.redux.status.version.as_deref());
                    ui.label(format!("{}: {from} to {target}", dialog.name));
                }
                ui.label("This installation will keep its saves. Other game versions may be unable to open them. Make your own backup before switching if you want to protect these saves.");
                ui.horizontal(|ui| {
                    close = ui.button("Cancel").clicked();
                    if ui.button("Back").clicked() {
                        dialog.warning = false;
                    }
                    apply = ui.add_enabled(self.available(), egui::Button::new("Change version")).clicked();
                });
            } else {
                ui.heading(if editing { "Choose a version" } else { "New Redux installation" });
                if !editing {
                    ui.label("Installation name");
                    ui.text_edit_singleline(&mut dialog.name);
                }
                ui.label("Version");
                let picker = egui::ComboBox::from_id_salt("redux-release-target")
                    .width(300.).selected_text(&target);
                picker.show_ui(ui, |ui| {
                    for channel in [ReleaseTarget::Stable, ReleaseTarget::Preview] {
                        let label = target_name(&channel, candidate(&channel, list));
                        ui.selectable_value(&mut dialog.target, channel, label);
                    }
                    if !list.is_empty() {
                        ui.separator();
                    }
                    for item in list {
                        let pinned = ReleaseTarget::Pinned(item.tag.clone());
                        ui.selectable_value(&mut dialog.target, pinned, &item.tag);
                    }
                });
                let missing = matches!(&self.redux.catalog, Some(Ok(_)))
                    && candidate(&dialog.target, list).is_none();
                if self.redux.loading_catalog {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading releases...");
                    });
                } else if let Some(Err(error)) = &self.redux.catalog {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                    refresh = ui.button("Retry release list").clicked();
                } else if missing {
                    ui.label("There is no compatible release on this channel yet.");
                }
                ui.horizontal(|ui| {
                    close = ui.button("Cancel").clicked();
                    let allowed = if editing {
                        candidate(&dialog.target, list).is_some()
                            && self.redux.slot.as_ref().is_some_and(|s| s.target != dialog.target)
                    } else {
                        !dialog.name.trim().is_empty()
                    };
                    let button = egui::Button::new(if editing { "Continue" } else { "Create installation" });
                    if ui.add_enabled(self.available() && allowed, button).clicked() {
                        dialog.warning = editing;
                        apply = !editing;
                    }
                });
            }
            if let Some(error) = &dialog.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
        });
        if refresh {
            self.redux_catalog();
        }
        if apply {
            let result: Result<()> = (|| {
                if let Some(id) = &dialog.slot_id {
                    anyhow::ensure!(
                        self.redux.slot.as_ref().is_some_and(|s| s.id == *id),
                        "Installation selection changed. Reopen the version dialog."
                    );
                    self.redux_intent(Intent::Change(dialog.target.clone()));
                } else {
                    Installer::new(&self.store)?
                        .create(dialog.name.trim(), dialog.target.clone())?;
                    self.clear_redux_selection();
                    self.refresh_redux();
                }
                Ok(())
            })();
            match result {
                Ok(()) => close = true,
                Err(e) => dialog.error = Some(format!("{e:#}")),
            }
        }
        if close {
            self.keyboard.open = false;
        } else {
            self.redux.dialog = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canceling_the_warning_preserves_the_selected_version_and_saves() {
        let root = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut app = Launcher::from_context(
            &ctx,
            super::super::Options {
                data_dir: Some(root.path().into()),
                ..Default::default()
            },
        );
        app.refresh_redux();
        let slot = app.redux.slot.clone().unwrap();
        let installer = Installer::for_slot(&app.store, &slot.id).unwrap();
        std::fs::create_dir_all(installer.data()).unwrap();
        let save = installer.data().join("test-save");
        std::fs::write(&save, b"world").unwrap();
        app.redux.status.version = Some("v1.0.0-preview.2".into());
        app.redux.dialog = Some(VersionDialog {
            slot_id: Some(slot.id.clone()),
            name: slot.name,
            target: ReleaseTarget::Pinned("v0.5.1".into()),
            warning: true,
            error: None,
        });
        let draw =
            |app: &mut Launcher| ctx.run(Default::default(), |ctx| app.redux_version_dialog(ctx));
        draw(&mut app);
        let frame = draw(&mut app);
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(text) = &s.shape {
                    Some(text.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(labels
            .iter()
            .any(|s| s.contains("Latest Preview (v1.0.0-preview.2) to v0.5.1")));
        assert!(labels.iter().any(|s| s.contains("keep its saves")));
        app.dismiss_release_dialog();
        assert!(app.redux.dialog.is_none() && !app.busy);
        assert_eq!(
            Installer::new(&app.store).unwrap().slot().target,
            ReleaseTarget::Preview
        );
        assert_eq!(std::fs::read(save).unwrap(), b"world");
    }

    #[test]
    fn moving_channels_show_their_own_version_and_pins_stay_exact() {
        let releases = vec![
            ReleaseChoice {
                tag: "v2.0.0-beta.2".into(),
                prerelease: true,
            },
            ReleaseChoice {
                tag: "v1.0.0".into(),
                prerelease: false,
            },
        ];
        for (target, expected) in [
            (ReleaseTarget::Stable, "Latest Stable (v1.0.0)"),
            (ReleaseTarget::Preview, "Latest Preview (v2.0.0-beta.2)"),
            (ReleaseTarget::Pinned("v0.5.1".into()), "v0.5.1"),
        ] {
            assert_eq!(
                target_name(&target, candidate(&target, &releases)),
                expected
            );
        }
        assert_eq!(candidate(&ReleaseTarget::Stable, &releases[..1]), None);
    }
}
