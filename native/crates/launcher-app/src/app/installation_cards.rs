use super::{
    assets::Artwork,
    prompts::{self, Glyph},
    shell::{PlayShortcut, ACCENT},
    Action,
};
use eframe::egui::{self, Color32, RichText};

mod last_played;
mod navigation;
pub(super) use navigation::{Navigation, Row};

pub(super) enum LibraryAction {
    New,
    Refresh,
}

pub(super) fn library_header(
    ui: &mut egui::Ui,
    enabled: bool,
    nav: &Navigation,
    shortcut: Option<Action>,
) -> Option<LibraryAction> {
    let mut action = None;
    ui.horizontal(|ui| {
        ui.heading("Installations");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let new = prompts::button(ui, nav.hints, Glyph::West, "New Installation", enabled, true);
            let refresh = prompts::button(ui, nav.hints, Glyph::North, "Refresh", enabled, false);
            if new.clicked() || (new.enabled() && shortcut == Some(Action::West)) {
                action = Some(LibraryAction::New);
            } else if refresh.clicked() || (refresh.enabled() && shortcut == Some(Action::North)) {
                action = Some(LibraryAction::Refresh);
            }
        });
    });
    ui.add_space(12.);
    action
}

pub(super) fn installation_picker(id: &'static str, selected: String) -> egui::ComboBox<'static> {
    egui::ComboBox::from_id_salt(id)
        .width(200.)
        .selected_text(RichText::new(selected).size(12.))
}

fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(ACCENT)
}

#[derive(Clone, Copy)]
pub(super) enum CardKind {
    Steam,
    Original,
    Redux,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CardAction {
    Select,
    Primary,
    Folder,
    Edit,
    Copy,
    Duplicate,
    Delete,
}

pub(super) struct InstallationCard<'a> {
    pub kind: CardKind,
    pub play_id: egui::Id,
    pub name: &'a str,
    pub version: &'a str,
    pub icon: &'a str,
    pub last_played: Option<&'a str>,
    pub selected: bool,
    pub folder_available: bool,
    pub primary: &'a str,
    pub enabled: bool,
}

impl InstallationCard<'_> {
    pub fn show(
        &self,
        ui: &mut egui::Ui,
        artwork: &Artwork,
        nav: &mut Navigation,
        shortcut: &mut PlayShortcut,
    ) -> Option<CardAction> {
        let mut action = None;
        let mut row = Row::default();
        let mut play_rect = None;
        let card = egui::Frame::new()
            .fill(Color32::from_gray(if self.selected { 60 } else { 45 }))
            .corner_radius(3)
            .inner_margin(15.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                // Reserve the controls first. A long installation name truncates before them.
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 48.),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let tools_enabled = self.enabled || matches!(self.kind, CardKind::Steam);
                        ui.add_enabled_ui(tools_enabled, |ui| {
                            if matches!(self.kind, CardKind::Steam) {
                                if row
                                    .track(3, ui.button("Copy"))
                                    .on_hover_text(
                                        "Create a separate installation from this game folder",
                                    )
                                    .clicked()
                                {
                                    action = Some(CardAction::Copy);
                                }
                            } else {
                                let menu = ui.menu_button("...", |ui| {
                                    if nav.choice(ui.button("Edit"), true) {
                                        action = Some(CardAction::Edit);
                                        ui.close();
                                    }
                                    if matches!(self.kind, CardKind::Original) {
                                        if nav.choice(ui.button("Duplicate"), false) {
                                            action = Some(CardAction::Duplicate);
                                            ui.close();
                                        }
                                        if nav.choice(ui.button("Delete installation"), false) {
                                            action = Some(CardAction::Delete);
                                            ui.close();
                                        }
                                    }
                                });
                                nav.popup(&menu);
                                row.track(3, menu.response);
                            }
                            let tooltip = match self.kind {
                                CardKind::Redux => "Open installation folder",
                                _ => "Open game files / mods",
                            };
                            let folder =
                                ui.add_enabled(self.folder_available, egui::Button::new("Folder"));
                            if row.track(2, folder).on_hover_text(tooltip).clicked() {
                                action = Some(CardAction::Folder);
                            }
                            let mut button = primary_button(self.primary);
                            if nav.hints.is_some() && self.primary == "Play" {
                                button = button.min_size(egui::vec2(82., 28.));
                            }
                            let primary = ui.add_enabled(self.enabled, button);
                            let clip = ui.clip_rect().expand(0.5 / ui.ctx().pixels_per_point());
                            if primary.enabled() && self.primary == "Play"
                                && ui.is_visible() && clip.contains_rect(primary.rect)
                            {
                                play_rect = Some(primary.rect);
                            }
                            if row.track(1, primary).clicked() {
                                action = Some(CardAction::Primary);
                            }
                        });
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let image = artwork
                                .blocks
                                .iter()
                                .find(|(name, _)| name == self.icon)
                                .or_else(|| {
                                    artwork.blocks.iter().find(|(name, _)| name == "Grass.png")
                                });
                            if let Some((_, image)) = image {
                                ui.add(
                                    egui::Image::new(image).fit_to_exact_size(egui::vec2(48., 48.)),
                                );
                            } else {
                                ui.allocate_space(egui::vec2(48., 48.));
                            }
                            ui.add_space(4.);
                            ui.vertical(|ui| {
                                let name = RichText::new(self.name).size(16.).color(Color32::WHITE);
                                let selectable =
                                    self.enabled || !matches!(self.kind, CardKind::Redux);
                                let mut title = egui::Button::selectable(false, name).truncate();
                                if nav.controller {
                                    title = title.sense(egui::Sense::CLICK);
                                }
                                if ui.add_enabled(selectable, title).clicked() {
                                    action = Some(CardAction::Select);
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("Version: {}", self.version))
                                            .size(12.),
                                    )
                                    .truncate(),
                                );
                                if !matches!(self.kind, CardKind::Steam) {
                                    let last_played = last_played::label(
                                        self.last_played,
                                        std::time::SystemTime::now(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Last played: {last_played}"))
                                                .size(11.)
                                                .color(Color32::GRAY),
                                        )
                                        .truncate(),
                                    );
                                }
                            });
                        });
                    },
                );
            });
        let moving_here = nav.targets(&row);
        if nav.row(row, &card.response, self.selected) {
            if nav.controller {
                // Select once per move. An idle frame must never retry a failed disk write.
                if moving_here && self.enabled && !self.selected && action.is_none() {
                    action = Some(CardAction::Select);
                }
                ui.painter().rect_stroke(
                    card.response.rect,
                    3.,
                    egui::Stroke::new(2., Color32::from_gray(215)),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(rect) = play_rect {
                if let Some(family) = nav.hints {
                    Glyph::Start.paint(
                        ui.painter(),
                        rect.left_center() + egui::vec2(13., 0.),
                        family,
                    );
                }
                // A refresh can reorder slots. Match the saved identity, not the row index.
                if shortcut.card(self.play_id) {
                    action = Some(CardAction::Primary);
                }
            }
        }
        if action == Some(CardAction::Select) {
            nav.select_current_row();
        }
        ui.add_space(2.);
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_cards_align_at_the_minimum_library_width() {
        let ctx = egui::Context::default();
        let art = Artwork::fallback(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(554., 400.),
            )),
            ..Default::default()
        };
        let frame = crate::app::test_frame(&ctx, input, |root| {
            egui::CentralPanel::default().show(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut nav = Navigation::default();
                    library_header(ui, true, &nav, None);
                    for (kind, name) in
                        [(CardKind::Original, "Original"), (CardKind::Redux, "Redux")]
                    {
                        InstallationCard {
                            kind,
                            play_id: egui::Id::unique(name),
                            name,
                            version: "v1.0.0",
                            icon: "Grass.png",
                            last_played: None,
                            selected: false,
                            folder_available: true,
                            primary: "Play",
                            enabled: true,
                        }
                        .show(
                            ui,
                            &art,
                            &mut nav,
                            &mut PlayShortcut::default(),
                        );
                    }
                });
            });
        });
        let label_positions = |label: &str| -> Vec<_> {
            frame
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        if text.galley.text() == label {
                            return Some(text.pos);
                        }
                    }
                    None
                })
                .collect()
        };
        let original = label_positions("Original")[0];
        let redux = label_positions("Redux")[0];
        assert_eq!(original.x, redux.x);
        assert!(original.y < redux.y && redux.y < 300.);
        let mut x = original.x;
        for label in ["Play", "Folder", "..."] {
            let positions = label_positions(label);
            assert_eq!(positions.len(), 2);
            assert_eq!(positions[0].x, positions[1].x);
            assert!(x < positions[0].x && positions[0].x < 540.);
            x = positions[0].x;
        }
        assert_eq!(label_positions("Version: v1.0.0").len(), 2);
        assert_eq!(label_positions("Last played: never").len(), 2);
    }
}
