use super::{shell::ACCENT, Field};
use eframe::egui::{self, Color32, RichText};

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

pub(super) fn new_fields(
    ui: &mut egui::Ui,
    blocks: &[(String, egui::TextureHandle)],
    icon: &mut String,
    name: &mut String,
    version: &str,
    versions: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    ui.set_width(360.);
    icon_picker(ui, blocks, icon);
    ui.add_space(8.);
    ui.label(Field::Name.label());
    let response = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
    version_picker(ui, version, versions);
    response
}

pub(super) fn version_picker(
    ui: &mut egui::Ui,
    selected: &str,
    choices: impl FnOnce(&mut egui::Ui),
) {
    ui.label(RichText::new("Version").strong());
    egui::ComboBox::from_id_salt("installation-version")
        .selected_text(selected)
        .width(360.)
        .show_ui(ui, choices);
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
) -> Option<Command> {
    let mut command = None;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(can_refresh, egui::Button::new("Refresh versions").small())
            .clicked()
        {
            command = Some(Command::Refresh);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button =
                egui::Button::new(RichText::new(submit).color(Color32::WHITE)).fill(ACCENT);
            if ui.add_enabled(can_submit, button).clicked() {
                command = Some(Command::Submit);
            }
            if ui.button("Cancel").clicked() {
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
) {
    ui.horizontal(|ui| {
        if let Some((_, image)) = blocks.iter().find(|(name, _)| name == selected_icon) {
            ui.add(egui::Image::new(image).fit_to_exact_size(egui::vec2(56., 56.)));
        }
        ui.menu_button("Choose icon", |ui| {
            egui::ScrollArea::vertical()
                .max_height(260.)
                .show(ui, |ui| {
                    egui::Grid::new("block-icons")
                        .num_columns(7)
                        .show(ui, |ui| {
                            for (index, (name, image)) in blocks.iter().enumerate() {
                                if ui
                                    .add(egui::Button::image(
                                        egui::Image::new(image)
                                            .fit_to_exact_size(egui::vec2(40., 40.)),
                                    ))
                                    .on_hover_text(name)
                                    .clicked()
                                {
                                    selected_icon.clone_from(name);
                                    ui.close();
                                }
                                if index % 7 == 6 {
                                    ui.end_row();
                                }
                            }
                        });
                });
        });
    });
}
