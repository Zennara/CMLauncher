use super::{
    prompts::{self, Glyph},
    Action, Field,
};
use crate::controller::Family;
use eframe::egui::{self, RichText};
use launcher_core::{CatalogEntry, Game};

mod navigation;
pub(super) use navigation::Navigation;

#[derive(Clone, Copy)]
pub(super) enum Mode {
    New,
    Edit,
}

pub(super) fn window(
    ctx: &egui::Context,
    mode: Mode,
    contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let (title, width) = match mode {
        Mode::New => ("New Installation", 380.),
        Mode::Edit => ("Edit installation", 420.),
    };
    let mut open = true;
    egui::Window::new(title)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .default_width(width)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(420.0_f32.min((ctx.content_rect().height() - 80.).max(100.)))
                .show(ui, contents);
        });
    open
}

pub(super) fn fields(
    ui: &mut egui::Ui,
    nav: &mut Navigation,
    blocks: &[(String, egui::TextureHandle)],
    icon: &mut String,
    name: &mut String,
    version: &str,
    versions: impl FnOnce(&mut egui::Ui, &mut Navigation),
) -> egui::Response {
    ui.set_width(360.);
    icon_picker(ui, blocks, icon, nav);
    ui.add_space(8.);
    ui.label(Field::Name.label());
    let response = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
    nav.control(&response);
    let version = version_picker(ui, version, |ui| versions(ui, nav));
    nav.popup(&version, false);
    response
}

// Shortcuts for New Installation only. The catalog and saved version stay
// unchanged, even when the same manifest appears twice in this list.
fn pins(game: Game, catalog: &[CatalogEntry]) -> Vec<(usize, &'static str)> {
    if game != Game::Cmz {
        return Vec::new();
    }
    [
        ("4451772915347819054", "1.9.9.8b8 (Modern)"),
        ("4705789583458261140", "1.9.8.0 (Legacy)"),
        ("8554863209670347105", "1.6.3.8b3 (Classic)"),
    ]
    .into_iter()
    .filter_map(|(manifest, label)| {
        catalog.iter().position(|v| v.manifest_id == manifest).map(|i| (i, label))
    })
    .collect()
}

pub(super) fn new_versions(
    ui: &mut egui::Ui,
    nav: &mut Navigation,
    game: Game,
    catalog: &[CatalogEntry],
    current: &mut usize,
) {
    let pinned = pins(game, catalog);
    // Give only one copy initial controller focus.
    let mut selected = (*current, pinned.iter().any(|(i, _)| *i == *current));
    if !pinned.is_empty() {
        for (i, label) in pinned {
            nav.version(ui, &mut selected, (i, true), label);
        }
        ui.separator();
    }
    for (i, version) in catalog.iter().enumerate() {
        nav.version(ui, &mut selected, (i, false), &version.version);
    }
    *current = selected.0;
}

#[test]
fn shortcuts_preserve_catalog_indices_and_skip_missing_versions() {
    let mut catalog = launcher_core::bundled_catalog(Game::Cmz).unwrap();
    assert!(pins(Game::Cmw, &catalog).is_empty());
    for _ in 0..2 {
        let rows = pins(Game::Cmz, &catalog);
        assert_eq!(rows.len(), 3);
        for ((i, label), expected) in rows.iter().zip(["1.9.9.8b8", "1.9.8.0", "1.6.3.8b3"]) {
            assert_eq!(catalog[*i].version, expected);
            assert!(label.starts_with(expected));
        }
        catalog.reverse();
    }
    catalog.retain(|v| v.version == "1.9.8.0");
    assert_eq!(pins(Game::Cmz, &catalog), [(0, "1.9.8.0 (Legacy)")]);
    assert!(pins(Game::Cmz, &[]).is_empty());
}

pub(super) fn version_picker(
    ui: &mut egui::Ui,
    selected: &str,
    choices: impl FnOnce(&mut egui::Ui),
) -> egui::InnerResponse<Option<()>> {
    ui.label(RichText::new("Version").strong());
    egui::ComboBox::from_id_salt("installation-version")
        .selected_text(selected)
        .width(360.)
        .show_ui(ui, choices)
}

pub(super) enum Command {
    Refresh,
    Cancel,
    Submit,
}

pub(super) fn footer(
    ui: &mut egui::Ui,
    submit: &str,
    can_submit: bool,
    can_refresh: bool,
    family: Option<Family>,
    shortcut: Option<Action>,
) -> Option<Command> {
    let mut command = None;
    ui.horizontal(|ui| {
        let refresh = prompts::button(
            ui,
            family,
            Glyph::North,
            "Refresh versions",
            can_refresh,
            false,
        );
        if refresh.clicked() || (shortcut == Some(Action::North) && refresh.enabled()) {
            command = Some(Command::Refresh);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let save = prompts::button(ui, family, Glyph::Start, submit, can_submit, true);
            if save.clicked() || (shortcut == Some(Action::Start) && save.enabled()) {
                command = Some(Command::Submit);
            }
            if prompts::button(ui, family, Glyph::Back, "Cancel", true, false).clicked() {
                command = Some(Command::Cancel);
            }
        });
    });
    command
}

pub(super) enum Shortcut {
    Primary,
    Folder,
    Saves,
}

pub(super) fn edit_shortcuts(
    ui: &mut egui::Ui,
    play_shortcut: &mut super::shell::PlayShortcut,
    primary: &str,
    folder: &str,
    has_folder: bool,
    has_saves: bool,
) -> Option<Shortcut> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        let mut action = egui::Button::new(RichText::new(primary).strong());
        if primary == "Play" {
            action = action.min_size(egui::vec2(84., 26.));
        }
        let button = ui.add(action);
        if play_shortcut.clicked(ui, button, primary == "Play") {
            clicked = Some(Shortcut::Primary);
        }
        if ui
            .add_enabled(has_folder, egui::Button::new(folder))
            .clicked()
        {
            clicked = Some(Shortcut::Folder);
        }
        if ui
            .add_enabled(has_saves, egui::Button::new("Saves"))
            .clicked()
        {
            clicked = Some(Shortcut::Saves);
        }
    });
    clicked
}

fn icon_picker(
    ui: &mut egui::Ui,
    blocks: &[(String, egui::TextureHandle)],
    selected_icon: &mut String,
    nav: &mut Navigation,
) {
    ui.horizontal(|ui| {
        // Keep the button's position and widget ID stable when an unknown
        // or missing icon is replaced by the user's first selection.
        let preview = egui::vec2(56., 56.);
        if let Some((_, image)) = blocks.iter().find(|(name, _)| name == selected_icon) {
            ui.add(egui::Image::new(image).fit_to_exact_size(preview));
        } else {
            ui.allocate_space(preview);
        }
        let menu = ui.menu_button("Choose icon", |ui| {
            let axis = nav.scroll;
            egui::ScrollArea::vertical()
                .animated(axis == 0.)
                .max_height(260.)
                .show(ui, |ui| {
                    egui::Grid::new("block-icons")
                        .num_columns(navigation::COLUMNS)
                        .show(ui, |ui| {
                            for (index, (name, image)) in blocks.iter().enumerate() {
                                let item = ui
                                    .add(
                                        egui::Button::image(
                                            egui::Image::new(image)
                                                .fit_to_exact_size(egui::vec2(40., 40.)),
                                        )
                                        .selected(name == selected_icon),
                                    )
                                    .on_hover_text(crate::block_art::icon_label(name));
                                if nav.icon(&item, name == selected_icon) {
                                    selected_icon.clone_from(name);
                                    ui.close();
                                }
                                if (index + 1) % navigation::COLUMNS == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                    if axis != 0. {
                        let dt = ui.input(|i| i.stable_dt.min(0.05));
                        ui.scroll_with_delta(egui::vec2(0., -axis * 850. * dt));
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(16));
                    }
                });
        });
        nav.popup(&menu, true);
    });
}
