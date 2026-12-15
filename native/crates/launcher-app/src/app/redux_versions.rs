use super::{installation_form as form, redux::Intent, Job, Launcher};
use crate::{
    redux_install::{Installer, Slot},
    redux_package::{self, ReleaseChoice, ReleaseTarget},
};
use anyhow::{Context, Result};
use eframe::egui;

pub(super) struct VersionDialog {
    slot_id: Option<String>,
    name: String,
    icon: String,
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
            .find(|r| target.accepts(&r.tag, r.prerelease))
            .map(|r| r.tag.as_str()),
    }
}

fn displayed_version<'a>(
    target: &'a ReleaseTarget,
    installed: Option<&'a str>,
    releases: &'a [ReleaseChoice],
) -> Option<&'a str> {
    match target {
        ReleaseTarget::Pinned(tag) => Some(tag.as_str()),
        ReleaseTarget::Stable | ReleaseTarget::Preview => {
            if let Some(latest) = releases.iter().find(|r| target.accepts(&r.tag, r.prerelease)) {
                if installed.is_none_or(|cur| latest.supersedes(cur, cur.contains('-'))) {
                    return Some(latest.tag.as_str());
                }
            }
            installed
        }
    }
}

// An offline or delisted pin must still be selectable after trying a channel.
fn pinned_choices<'a>(
    current: Option<&'a ReleaseTarget>,
    releases: &'a [ReleaseChoice],
) -> impl Iterator<Item = &'a str> {
    let missing = match current {
        Some(ReleaseTarget::Pinned(tag)) if !releases.iter().any(|r| r.tag == *tag) => {
            Some(tag.as_str())
        }
        _ => None,
    };
    missing
        .into_iter()
        .chain(releases.iter().map(|r| r.tag.as_str()))
}

fn catalog_list(catalog: &Option<Result<Vec<ReleaseChoice>, String>>) -> &[ReleaseChoice] {
    catalog
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

impl VersionDialog {
    pub(super) fn back_from_warning(&mut self) -> bool {
        std::mem::take(&mut self.warning)
    }

    pub fn editable_name(&mut self) -> Option<&mut String> {
        (!self.warning).then_some(&mut self.name)
    }

    fn details_changed(&self, slot: &Slot) -> bool {
        self.name.trim() != slot.name || self.icon != slot.icon
    }

    fn can_save(&self, selected: Option<&Slot>, releases: &[ReleaseChoice]) -> bool {
        if self.name.trim().is_empty() {
            return false;
        }
        let Some(id) = &self.slot_id else {
            return true;
        };
        let Some(slot) = selected.filter(|s| s.id == *id) else {
            return false;
        };
        if self.target != slot.target {
            candidate(&self.target, releases).is_some()
        } else {
            self.details_changed(slot)
        }
    }
}

impl Launcher {
    pub(super) fn redux_catalog(&mut self) {
        if self.redux.loading_catalog {
            return;
        }
        self.redux.loading_catalog = true;
        self.redux.history_current = false;
        if matches!(self.redux.catalog, Some(Err(_))) {
            self.redux.catalog = None;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = redux_package::list_releases(|notes| {
                let history = super::patch_notes::ReduxHistory::new(notes);
                let _ = tx.send(Job::ReduxPatchNotes(history));
            })
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Job::ReduxCatalog(result));
        });
    }

    pub(super) fn ensure_redux_catalog(&mut self) {
        if self.account_io_enabled
            && self.smoke_output.is_none()
            && !self.offline_mode
            && !self.redux.loading_catalog
            && !matches!(self.redux.catalog, Some(Ok(_)))
        {
            self.redux_catalog();
        }
    }

    pub(super) fn open_version_dialog(&mut self, existing: Option<&Slot>) {
        self.form_nav = Default::default();
        self.redux.dialog = Some(VersionDialog {
            slot_id: existing.map(|s| s.id.clone()),
            name: existing
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Unnamed installation".into()),
            icon: existing
                .map(|s| s.icon.clone())
                .unwrap_or_else(|| "Grass.png".into()),
            target: existing
                .map(|s| s.target.clone())
                .unwrap_or(ReleaseTarget::Preview),
            warning: false,
            error: None,
        });
        if self.smoke_output.is_none() && !self.offline_mode {
            self.redux_catalog();
        }
    }

    pub(super) fn redux_slot_picker(&mut self, ui: &mut egui::Ui) {
        let Some(slot) = &self.redux.slot else { return };
        let releases = catalog_list(&self.redux.catalog);
        let selected = format!(
            "{}\n{}",
            slot.name,
            target_name(
                &slot.target,
                displayed_version(&slot.target, self.redux.status.version.as_deref(), releases),
            )
        );
        let mut select = None;
        ui.add_enabled_ui(self.available() && !self.game_running, |ui| {
            let picker =
                super::installation_cards::installation_picker("redux-installation", selected)
                    .show_ui(ui, |ui| {
                        for choice in &self.redux.slots {
                            let version = displayed_version(
                                &choice.target,
                                choice.version.as_deref(),
                                releases,
                            );
                            let label = format!(
                                "{}   {}",
                                choice.name,
                                target_name(&choice.target, version)
                            );
                            let active = choice.id == slot.id;
                            if self
                                .library_nav
                                .choice(ui.selectable_label(active, label), active)
                            {
                                if choice.id != slot.id {
                                    select = Some(choice.id.clone());
                                }
                                ui.close();
                            }
                        }
                    });
            self.library_nav.picker(picker);
        });
        if let Some(id) = select {
            self.select_redux_slot(&id);
        }
    }

    fn select_redux_slot(&mut self, id: &str) -> bool {
        match Installer::new(&self.store).and_then(|i| i.select(id)) {
            Ok(_) => {
                self.clear_redux_selection();
                self.refresh_redux();
                self.redux.slot.as_ref().is_some_and(|s| s.id == id)
            }
            Err(e) => {
                self.error = Some(format!("Select installation: {e:#}"));
                false
            }
        }
    }

    fn clear_redux_selection(&mut self) {
        self.error = None;
        self.redux.retry = None;
        self.redux.offer_installed = false;
        self.redux.clear_prompts();
    }

    pub(super) fn redux_library(&mut self, ui: &mut egui::Ui) {
        use super::installation_cards::{
            library_header, CardAction, CardKind, InstallationCard, LibraryAction,
        };

        let ready = self.available() && !self.game_running && self.smoke_output.is_none();
        let refresh = self.take_refresh(ui.ctx());
        match library_header(ui, ready, &mut self.library_nav, refresh) {
            Some(LibraryAction::New) => self.open_version_dialog(None),
            Some(LibraryAction::Refresh) => {
                self.refresh_redux();
                if self.account_io_enabled && self.smoke_output.is_none() && !self.offline_mode {
                    self.redux_catalog();
                }
                self.artwork_dirty = true;
            }
            None => {}
        }
        let releases = catalog_list(&self.redux.catalog);
        let mut clicked = None;
        for slot in &self.redux.slots {
            let active = self.redux.slot.as_ref().is_some_and(|s| s.id == slot.id);
            let action = if active {
                self.redux.status.action
            } else {
                slot.action
            };
            let version = target_name(
                &slot.target,
                displayed_version(&slot.target, slot.version.as_deref(), releases),
            );
            let card = InstallationCard {
                kind: CardKind::Redux,
                play_id: egui::Id::unique(("redux-card", &slot.id)),
                name: &slot.name,
                version: &version,
                icon: &slot.icon,
                last_played: slot.last_played.as_deref(),
                selected: active,
                folder_available: slot.has_folder,
                primary: action.label(),
                enabled: ready,
            };
            if let Some(control) = card.show(ui, &self.artwork, &mut self.library_nav, &mut self.play_shortcut) {
                clicked = Some((slot.id.clone(), active, control));
            }
        }
        if self.redux.slots.is_empty() {
            ui.label("No Installations");
        }
        let Some((id, active, control)) = clicked else {
            return;
        };
        if !active && !self.select_redux_slot(&id) {
            return;
        }
        match control {
            CardAction::Primary => self.redux_primary(),
            CardAction::Edit => {
                if let Some(slot) = self.redux.slot.clone() {
                    self.open_version_dialog(Some(&slot));
                }
            }
            CardAction::Folder => {
                match Installer::for_slot(&self.store, &id).and_then(|i| i.installation_folder()) {
                    Ok(path) => self.open_folder(path),
                    Err(e) => self.error = Some(format!("Open Redux installation folder: {e:#}")),
                }
            }
            _ => {}
        }
    }

    fn save_redux_dialog(&mut self, dialog: &VersionDialog) -> Result<()> {
        if let Some(id) = &dialog.slot_id {
            let slot = self
                .redux
                .slot
                .as_ref()
                .filter(|s| s.id == *id)
                .context("Installation selection changed. Reopen the editor.")?;
            let change_version = slot.target != dialog.target;
            anyhow::ensure!(
                !change_version || dialog.warning,
                "Confirm the version change first."
            );
            if dialog.details_changed(slot) {
                Installer::for_slot(&self.store, id)?.edit_details(
                    slot,
                    &dialog.name,
                    &dialog.icon,
                )?;
                self.refresh_redux();
            }
            if change_version {
                anyhow::ensure!(
                    self.redux.slot.as_ref().is_some_and(|s| s.id == *id),
                    "Installation selection changed. Reopen the editor."
                );
                self.redux_intent(Intent::Change(dialog.target.clone()));
            }
        } else {
            Installer::new(&self.store)?.create_with_icon(
                &dialog.name,
                dialog.target.clone(),
                &dialog.icon,
            )?;
            self.clear_redux_selection();
            self.refresh_redux();
        }
        Ok(())
    }

    pub(super) fn redux_version_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.redux.dialog.take() else {
            return;
        };
        let mut close = false;
        let mut refresh = false;
        let mut apply = false;
        let mut open_folder = false;
        let mut name_editor = None;
        let list = catalog_list(&self.redux.catalog);
        let target = target_name(&dialog.target, candidate(&dialog.target, list));
        let editing = dialog.slot_id.is_some();
        if dialog.warning {
            self.form_nav = Default::default();
            egui::Modal::new(egui::Id::unique("redux-version-warning")).show(ctx, |ui| {
                ui.set_width(420.0_f32.min(ctx.content_rect().width() - 48.0));
                ui.heading("Change installation version?");
                if let Some(slot) = &self.redux.slot {
                    let from = target_name(&slot.target, self.redux.status.version.as_deref());
                    ui.label(format!("{}: {from} to {target}", dialog.name));
                    if dialog.details_changed(slot) {
                        ui.label("Your name and icon changes will be saved before switching versions.");
                    }
                }
                ui.label("This installation will keep its saves. Other game versions may be unable to open them. Make your own backup before switching if you want to protect these saves.");
                ui.horizontal(|ui| {
                    close = ui.button("Cancel").clicked();
                    if ui.button("Back").clicked() { dialog.warning = false; }
                    apply = ui.add_enabled(self.available(), egui::Button::new("Change version")).clicked();
                });
                if let Some(error) = &dialog.error { ui.colored_label(egui::Color32::LIGHT_RED, error); }
            });
        } else {
            let mode = if editing {
                form::Mode::Edit
            } else {
                form::Mode::New
            };
            let available = self.available();
            let family = self.play_shortcut.icon.filter(|_| editing);
            let ready = self.launcher_input_available() && !self.system_keyboard_active() && available;
            let shortcut = self.form_nav.shortcut.take()
                .filter(|_| ready && editing && !egui::Popup::is_any_open(ctx));
            self.form_nav.begin(
                editing && self.shell_focus != super::ShellFocus::Standard,
                if ready { self.controller.scroll_axis() } else { 0.0 },
            );
            let selected = self
                .redux
                .slot
                .as_ref()
                .filter(|s| Some(&s.id) == dialog.slot_id.as_ref());
            let open = form::window(ctx, mode, |ui| {
                ui.add_enabled_ui(available, |ui| {
                    let choices = |ui: &mut egui::Ui| {
                        for channel in [ReleaseTarget::Stable, ReleaseTarget::Preview] {
                            let label = target_name(&channel, candidate(&channel, list));
                            if ui
                                .selectable_value(&mut dialog.target, channel, label)
                                .clicked()
                            {
                                ui.close();
                            }
                        }
                        let mut pins = pinned_choices(selected.map(|s| &s.target), list).peekable();
                        if pins.peek().is_some() {
                            ui.separator();
                        }
                        for tag in pins {
                            if ui
                                .selectable_value(
                                    &mut dialog.target,
                                    ReleaseTarget::Pinned(tag.into()),
                                    tag,
                                )
                                .clicked()
                            {
                                ui.close();
                            }
                        }
                    };
                    if editing {
                        let folder = super::prompts::button(
                            ui,
                            family,
                            super::prompts::Glyph::Select,
                            "Installation folder",
                            selected.is_some_and(|s| s.has_folder),
                            false,
                        );
                        self.form_nav.control(&folder);
                        open_folder = folder.clicked()
                            || (folder.enabled() && shortcut == Some(super::Action::Account));
                        ui.separator();
                    }
                    let editor = form::fields(
                        ui,
                        &mut self.form_nav,
                        &self.artwork.blocks,
                        &mut dialog.icon,
                        &mut dialog.name,
                        &target,
                        choices,
                    );
                    let visible = ui.is_rect_visible(editor.rect);
                    name_editor = Some((editor, visible));
                    let missing = matches!(&self.redux.catalog, Some(Ok(_)))
                        && candidate(&dialog.target, list).is_none();
                    if self.redux.loading_catalog {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Loading releases...");
                        });
                    } else if let Some(Err(error)) = &self.redux.catalog {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    } else if missing {
                        ui.label("There is no compatible release on this channel yet.");
                    }
                    let allowed = dialog.can_save(selected, list);
                    let submit = if editing {
                        "Save changes"
                    } else {
                        "Create installation"
                    };
                    match form::footer(ui, submit, allowed, !self.redux.loading_catalog, family, shortcut) {
                        Some(form::Command::Refresh) => refresh = true,
                        Some(form::Command::Cancel) => close = true,
                        Some(form::Command::Submit) => {
                            dialog.warning = editing
                                && selected.is_some_and(|s| s.target != dialog.target);
                            apply = !dialog.warning;
                        }
                        None => {}
                    }
                    if let Some(error) = &dialog.error {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                });
            });
            close |= !open;
        }
        if let Some((editor, visible)) = name_editor {
            self.remember_keyboard_editor(super::Field::ReduxName, &editor, visible);
        }
        if self.smoke_output.is_some() {
            self.redux.dialog = Some(dialog);
            return;
        }
        if let (true, Some(id)) = (open_folder, &dialog.slot_id) {
            let path = Installer::for_slot(&self.store, id).and_then(|i| i.installation_folder());
            if let Err(error) = path.and_then(|p| open::that(p).map_err(Into::into)) {
                dialog.error = Some(format!("Open folder: {error:#}"));
            }
        }
        if refresh {
            self.redux_catalog();
        }
        if apply {
            match self.save_redux_dialog(&dialog) {
                Ok(()) => close = true,
                Err(e) => {
                    dialog.warning = false;
                    dialog.error = Some(format!("{e:#}"));
                }
            }
        }
        if !close {
            self.redux.dialog = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;

    #[test]
    fn the_current_pin_is_available_without_the_release_catalog() {
        let current = ReleaseTarget::Pinned("v0.5.0-alpha".into());
        assert_eq!(
            pinned_choices(Some(&current), &[]).collect::<Vec<_>>(),
            ["v0.5.0-alpha"]
        );
        assert!(pinned_choices(None, &[]).next().is_none());
    }

    #[test]
    fn start_saves_edits_but_does_not_accept_a_version_warning() {
        let mut app = super::super::tests::app();
        app.proceed_offline();
        app.refresh_redux();
        let slot = app.redux.slot.clone().unwrap();
        app.open_version_dialog(Some(&slot));
        let ctx = egui::Context::default();
        let draw = |app: &mut Launcher, actions| {
            let mut input = egui::RawInput::default();
            app.controller_input(&ctx, &mut input, actions);
            super::super::test_frame(&ctx, input, |_| app.redux_version_dialog(&ctx));
        };
        draw(&mut app, vec![]);
        draw(&mut app, vec![Action::Start]);
        let draft = app.redux.dialog.as_mut().unwrap();
        draft.name = "Controller test".into();
        draft.warning = true;
        draw(&mut app, vec![Action::Start]);
        assert!(app.redux.dialog.as_ref().unwrap().warning);
        draw(&mut app, vec![Action::Back]);
        draw(&mut app, vec![Action::Start]);
        assert!(app.redux.dialog.is_none());
        assert_eq!(Installer::new(&app.store).unwrap().slot().name, "Controller test");
    }

    #[test]
    fn editing_details_works_without_a_release_catalog_or_version_job() {
        let mut app = super::super::tests::app();
        app.proceed_offline();
        app.refresh_redux();
        let slot = app.redux.slot.clone().unwrap();
        app.open_version_dialog(Some(&slot));
        assert!(!app.redux.loading_catalog);
        let mut draft = app.redux.dialog.take().unwrap();
        assert!(!draft.can_save(Some(&slot), &[]));
        draft.icon = "Lava.png".into();
        assert!(draft.can_save(Some(&slot), &[]));
        draft.name = "  ".into();
        assert!(!draft.can_save(Some(&slot), &[]));
        draft.name = "My Redux".into();
        draft.target = ReleaseTarget::Stable;
        assert!(!draft.can_save(Some(&slot), &[]));
        draft.target = ReleaseTarget::Pinned("v0.5.0".into());
        assert!(app.save_redux_dialog(&draft).is_err());
        assert_eq!(Installer::new(&app.store).unwrap().slot().name, slot.name);
        draft.target = slot.target.clone();
        assert!(draft.can_save(Some(&slot), &[]));
        app.save_redux_dialog(&draft).unwrap();
        assert!(!app.busy && app.redux.retry.is_none());
        assert_eq!(app.redux.slot.as_ref().unwrap().name, "My Redux");
        assert_eq!(app.redux.slots[0].icon, "Lava.png");
        let reopened = Installer::new(&app.store).unwrap();
        assert_eq!(reopened.slot().id, slot.id);
        assert_eq!(reopened.slot().name, "My Redux");
        assert_eq!(reopened.slot().icon, "Lava.png");
        assert_eq!(reopened.slot().target, slot.target);
    }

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
            icon: slot.icon,
            target: ReleaseTarget::Pinned("v0.5.1".into()),
            warning: true,
            error: None,
        });
        let draw =
            |app: &mut Launcher| crate::app::test_frame(&ctx, Default::default(), |ui| app.redux_version_dialog(ui.ctx()));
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
        app.dismiss_dialog();
        let draft = app.redux.dialog.as_ref().unwrap();
        assert!(!draft.warning);
        assert_eq!(draft.target, ReleaseTarget::Pinned("v0.5.1".into()));
        app.dismiss_dialog();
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
        let promoted = [
            ReleaseChoice {
                tag: "v2.0.0".into(),
                prerelease: false,
            },
            releases[0].clone(),
        ];
        for channel in [ReleaseTarget::Stable, ReleaseTarget::Preview] {
            assert_eq!(candidate(&channel, &promoted), Some("v2.0.0"));
        }
    }

    #[test]
    fn moving_channels_display_newer_catalog_release_before_install() {
        let releases = vec![
            ReleaseChoice {
                tag: "v0.2.0".into(),
                prerelease: true,
            },
            ReleaseChoice {
                tag: "v0.1.0".into(),
                prerelease: true,
            },
        ];
        assert_eq!(
            target_name(
                &ReleaseTarget::Preview,
                displayed_version(&ReleaseTarget::Preview, Some("v0.1.0"), &releases),
            ),
            "Latest Preview (v0.2.0)"
        );
        assert_eq!(
            target_name(
                &ReleaseTarget::Preview,
                displayed_version(&ReleaseTarget::Preview, Some("v0.1.0"), &[]),
            ),
            "Latest Preview (v0.1.0)"
        );
        assert_eq!(
            target_name(
                &ReleaseTarget::Preview,
                displayed_version(&ReleaseTarget::Preview, Some("v0.3.0"), &releases),
            ),
            "Latest Preview (v0.3.0)"
        );
        assert_eq!(
            target_name(
                &ReleaseTarget::Pinned("v0.1.0".into()),
                displayed_version(&ReleaseTarget::Pinned("v0.1.0".into()), Some("v0.1.0"), &releases),
            ),
            "v0.1.0"
        );
    }
}
