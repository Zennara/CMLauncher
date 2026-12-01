use super::*;

pub(super) const ACCENT: Color32 = Color32::from_rgb(183, 28, 28);
const SIDEBAR: Color32 = Color32::from_rgb(26, 26, 26);
const HEADER: Color32 = Color32::from_rgb(27, 27, 27);

impl Launcher {
    pub(super) fn shell(&mut self, ctx: &egui::Context) {
        let dialog_open = self.page == Page::Install
            || self.editing.is_some()
            || self.delete_confirmation.is_some();
        egui::SidePanel::left("navigation")
            .exact_width(200.)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                if dialog_open {
                    ui.disable();
                }
                egui::Frame::new()
                    .fill(HEADER)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        let response =
                            ui.add_sized([188., 52.], egui::Button::new("").frame(false));
                        let rect = response.rect;
                        let avatar_rect = egui::Rect::from_center_size(
                            egui::pos2(rect.left() + 24., rect.center().y),
                            egui::vec2(28., 28.),
                        );
                        if let Some(avatar) = &self.avatar {
                            ui.painter().image(
                                avatar.id(),
                                avatar_rect,
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                Color32::WHITE,
                            );
                        } else {
                            ui.painter()
                                .rect_filled(avatar_rect, 0., Color32::from_gray(60));
                        }
                        let name = if self.signed_in {
                            if self.persona_name.is_empty() {
                                self.username.as_str()
                            } else {
                                self.persona_name.as_str()
                            }
                        } else {
                            "Offline"
                        };
                        let name: String = name.chars().take(19).collect();
                        ui.painter().text(
                            egui::pos2(rect.left() + 46., rect.center().y - 8.),
                            egui::Align2::LEFT_CENTER,
                            name,
                            egui::FontId::proportional(12.),
                            Color32::WHITE,
                        );
                        ui.painter().text(
                            egui::pos2(rect.left() + 46., rect.center().y + 8.),
                            egui::Align2::LEFT_CENTER,
                            "Steam Account",
                            egui::FontId::proportional(11.),
                            Color32::from_gray(170),
                        );
                        ui.painter().text(
                            egui::pos2(rect.right() - 12., rect.center().y),
                            egui::Align2::CENTER_CENTER,
                            "v",
                            egui::FontId::proportional(12.),
                            Color32::from_gray(170),
                        );
                        if response.clicked() {
                            self.page = Page::Steam;
                        }
                    });
                ui.add_space(5.);
                for entry in Entry::SIDEBAR {
                    let selected = self.entry() == entry
                        && !matches!(self.page, Page::Settings | Page::Changelog | Page::Steam);
                    let initial = match entry {
                        Entry::Game(Game::Cmw) => "W",
                        Entry::Port(Port::CmwRedux) => "WR",
                        Entry::Port(Port::CmzRedux) => "ZR",
                        Entry::Resurrection => "R",
                        Entry::Port(Port::CmRedux) => "CR",
                        _ => "Z",
                    };
                    if sidebar_button(
                        ui,
                        entry.label(),
                        self.artwork.sidebar_icon(entry),
                        initial,
                        selected,
                    )
                    .clicked()
                    {
                        self.open_entry(entry);
                    }
                    ui.add_space(2.);
                }
                if ui.available_height() >= 120. {
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            ui.add_space(15.);
                            ui.label(
                                RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                    .size(11.)
                                    .color(Color32::from_gray(119)),
                            );
                        });
                        if sidebar_button(ui, "SETTINGS", None, "⚙", self.page == Page::Settings)
                            .clicked()
                        {
                            self.page = Page::Settings;
                        }
                        if sidebar_button(ui, "WHAT'S NEW", None, "=", self.page == Page::Changelog)
                            .clicked()
                        {
                            self.page = Page::Changelog;
                        }
                    });
                }
            });

        let game_page = !matches!(self.page, Page::Steam | Page::Settings | Page::Changelog);
        egui::TopBottomPanel::top("edition-header")
            .exact_height(60.)
            .frame(egui::Frame::new().fill(HEADER))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                ui.spacing_mut().interact_size.y = 16.;
                if dialog_open {
                    ui.disable();
                }
                if game_page {
                    ui.add_space(5.);
                    ui.horizontal(|ui| {
                        ui.add_space(20.);
                        ui.label(
                            RichText::new(self.entry().label())
                                .size(12.)
                                .strong()
                                .color(Color32::WHITE),
                        );
                    });
                    let redux = self.entry() == Entry::Port(Port::CmzRedux);
                    if redux || !self.product_page() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.;
                            let tabs: &[(Page, &str)] = if redux {
                                &[
                                    (Page::Port(Port::CmzRedux), "Play"),
                                    (Page::ReduxLibrary, "Installations"),
                                ]
                            } else {
                                &[
                                    (Page::Play, "Play"),
                                    (Page::Library, "Installations"),
                                    (Page::PatchNotes, "Patch Notes"),
                                ]
                            };
                            for &(page, text) in tabs {
                                let active = self.page == page
                                    || (page == Page::Library && self.page == Page::Install);
                                let response = ui.add_sized(
                                    [
                                        if matches!(page, Page::Library | Page::ReduxLibrary) {
                                            118.
                                        } else if matches!(page, Page::Play | Page::Port(_)) {
                                            66.
                                        } else {
                                            114.
                                        },
                                        36.,
                                    ],
                                    egui::Button::new(RichText::new(text).size(14.)).frame(false),
                                );
                                if active {
                                    ui.painter().line_segment(
                                        [response.rect.left_bottom(), response.rect.right_bottom()],
                                        egui::Stroke::new(2_f32, ACCENT),
                                    );
                                }
                                if response.clicked() {
                                    self.page = page;
                                }
                            }
                        });
                    }
                }
            });

        if game_page {
            self.play_bar(ctx);
        }
        let content_page = self.page;
        let hero = matches!(
            content_page,
            Page::Play | Page::Resurrection | Page::Port(_)
        );
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(if hero {
                        Color32::from_gray(18)
                    } else {
                        Color32::from_gray(32)
                    })
                    .inner_margin(if hero { 0. } else { 20. }),
            )
            .show(ctx, |ui| {
                if dialog_open {
                    ui.disable();
                }
                if hero {
                    self.hero(ui);
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| match content_page {
                        Page::Library | Page::Install => self.library(ui),
                        Page::ReduxLibrary => self.redux_library(ui),
                        Page::Steam => self.steam_page(ui),
                        Page::Settings => self.settings_page(ui),
                        Page::PatchNotes => self.patch_notes(ui),
                        Page::Changelog => {
                            ui.heading("What's New");
                            ui.add_space(12.);
                            ui.label(RichText::new("Native launcher preview").size(18.).strong());
                            for line in [
                                "Original CastleMiner Launcher interface",
                                "Windows and Linux support",
                                "Steam account sign-in and version downloads",
                                "Controller navigation and on-screen keyboard",
                            ] {
                                ui.label(format!("• {line}"));
                            }
                        }
                        _ => {}
                    });
                }
            });
        if self.page == Page::Install {
            let mut open = true;
            egui::Window::new("New Installation")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(380.)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(420.)
                        .show(ui, |ui| {
                            self.install_page(ui);
                        });
                });
            if !open && self.page == Page::Install {
                self.page = Page::Library;
            }
        }
    }

    fn play_bar(&mut self, ctx: &egui::Context) {
        let dialog_open = self.page == Page::Install
            || self.editing.is_some()
            || self.delete_confirmation.is_some();
        egui::TopBottomPanel::bottom("play-bar")
            .exact_height(68.)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(10.))
            .show(ctx, |ui| {
                if dialog_open {
                    ui.disable();
                }
                ui.horizontal(|ui| {
                    if self.entry() == Entry::Port(Port::CmzRedux) {
                        self.redux_slot_picker(ui);
                    } else if !self.product_page() {
                        let steam_present = self
                            .steam_installs
                            .iter()
                            .any(|install| install.game == self.game);
                        if !steam_present {
                            self.steam_selected = false;
                        } else if self.installations.is_empty() {
                            self.steam_selected = true;
                        }
                        let selected = self.installations.get(self.selected_install);
                        let label = if self.steam_selected {
                            "Steam Installation\nSteam Version".into()
                        } else {
                            selected
                                .map(|install| {
                                    format!("{}\n{}", install.name, install.metadata.version)
                                })
                                .unwrap_or_else(|| "No Installations".into())
                        };
                        egui::ComboBox::from_id_salt("play-installation")
                            .width(200.)
                            .selected_text(RichText::new(label).size(12.))
                            .show_ui(ui, |ui| {
                                if steam_present
                                    && ui
                                        .selectable_label(self.steam_selected, "Steam Installation")
                                        .clicked()
                                {
                                    self.steam_selected = true;
                                }
                                for (index, installation) in self.installations.iter().enumerate() {
                                    if ui
                                        .selectable_label(
                                            !self.steam_selected && self.selected_install == index,
                                            format!(
                                                "{}   {}",
                                                installation.name, installation.metadata.version
                                            ),
                                        )
                                        .clicked()
                                    {
                                        self.selected_install = index;
                                        self.steam_selected = false;
                                    }
                                }
                                if self.installations.is_empty() && !steam_present {
                                    ui.label("No Installations");
                                }
                            });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.entry() == Entry::Port(Port::CmzRedux) {
                            self.redux_button(ui);
                            return;
                        }
                        let resurrection = self.page == Page::Resurrection;
                        let port = matches!(self.page, Page::Port(_));
                        let can_play = !port
                            && self.available()
                            && !self.game_running
                            && (resurrection
                                || self.steam_selected
                                || self.installations.get(self.selected_install).is_some());
                        let button = egui::Button::new(
                            RichText::new(if resurrection {
                                "WISHLIST"
                            } else if port {
                                "COMING SOON"
                            } else {
                                "PLAY"
                            })
                            .size(16.)
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .corner_radius(4.);
                        if ui
                            .add_enabled(can_play, button.min_size(egui::vec2(202., 46.)))
                            .clicked()
                        {
                            if resurrection {
                                if let Err(error) = open::that("steam://store/3631230") {
                                    self.error = Some(format!("Open wishlist: {error}"));
                                }
                            } else if self.steam_selected {
                                if let Err(error) =
                                    open::that(format!("steam://rungameid/{}", self.game.app_id()))
                                {
                                    self.error = Some(format!("Open Steam: {error}"));
                                }
                            } else if let Some(installation) =
                                self.installations.get(self.selected_install).cloned()
                            {
                                self.launch(installation);
                            }
                        }
                    });
                });
            });
    }

    fn hero(&self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let entry = self.entry();
        let artwork = self.artwork.title(entry);
        if let Some(texture) = artwork.and_then(|art| art.backdrop.as_ref()) {
            let aspect = texture.size_vec2().x / texture.size_vec2().y;
            let target = rect.width() / rect.height().max(1.);
            let uv = if target > aspect {
                let height = aspect / target;
                egui::Rect::from_min_max(
                    egui::pos2(0., (1. - height) / 2.),
                    egui::pos2(1., (1. + height) / 2.),
                )
            } else {
                let width = target / aspect;
                egui::Rect::from_min_max(
                    egui::pos2((1. - width) / 2., 0.),
                    egui::pos2((1. + width) / 2., 1.),
                )
            };
            ui.painter()
                .image(texture.id(), rect, uv, Color32::from_white_alpha(230));
        } else {
            let mut panel = egui::Mesh::default();
            let top = Color32::from_rgb(55, 48, 55);
            let bottom = Color32::from_rgb(24, 25, 30);
            panel.colored_vertex(rect.left_top(), top);
            panel.colored_vertex(rect.right_top(), Color32::from_rgb(45, 43, 48));
            panel.colored_vertex(rect.right_bottom(), bottom);
            panel.colored_vertex(rect.left_bottom(), bottom);
            panel.add_triangle(0, 1, 2);
            panel.add_triangle(0, 2, 3);
            ui.painter().add(panel);
        }
        let center = egui::pos2(rect.center().x, rect.center().y - 65.);
        if let Some(texture) = artwork.and_then(|art| art.wordmark.as_ref()) {
            let original = texture.size_vec2();
            let width = 520f32.min((rect.width() - 40.).max(1.));
            let scale = (width / original.x).min((rect.height() * 0.50).max(1.) / original.y);
            let size = original * scale;
            ui.painter().image(
                texture.id(),
                egui::Rect::from_center_size(center, size),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::from_white_alpha(242),
            );
        } else {
            ui.painter().text(
                center,
                egui::Align2::CENTER_CENTER,
                entry.label(),
                egui::FontId::proportional(42.),
                Color32::WHITE,
            );
        }
        // The WPF launcher has five decorative news placeholders, not a live feed.
        let prefix = entry.news_prefix();
        for index in 0..5 {
            let card = egui::Rect::from_min_size(
                egui::pos2(
                    rect.left() + 25. + index as f32 * 190.,
                    rect.bottom() - 140.,
                ),
                egui::vec2(180., 100.),
            );
            ui.painter()
                .rect_filled(card, 3., Color32::from_rgba_unmultiplied(30, 30, 30, 180));
            let caption = egui::Rect::from_min_max(
                egui::pos2(card.left(), card.bottom() - 26.),
                card.right_bottom(),
            );
            ui.painter()
                .rect_filled(caption, 0., Color32::from_black_alpha(120));
            ui.painter().text(
                caption.left_center() + egui::vec2(10., 0.),
                egui::Align2::LEFT_CENTER,
                format!("{prefix} News {}", index + 1),
                egui::FontId::proportional(12.),
                Color32::WHITE,
            );
        }
    }
}

fn sidebar_button(
    ui: &mut egui::Ui,
    text: &str,
    texture: Option<&egui::TextureHandle>,
    glyph: &str,
    selected: bool,
) -> egui::Response {
    let response = ui.add_sized(
        [200., 40.],
        egui::Button::new("")
            .fill(if selected {
                Color32::from_gray(32)
            } else {
                Color32::TRANSPARENT
            })
            .stroke(egui::Stroke::NONE)
            .corner_radius(0.),
    );
    let rect = response.rect;
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            0.,
            Color32::from_gray(if response.is_pointer_button_down_on() {
                51
            } else if selected {
                46
            } else {
                42
            }),
        );
    }
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 24., rect.center().y),
                egui::vec2(18., 18.),
            ),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    } else {
        ui.painter().text(
            egui::pos2(rect.left() + 24., rect.center().y),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(14.),
            Color32::from_gray(204),
        );
    }
    ui.painter().text(
        egui::pos2(rect.left() + 43., rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(14.),
        if selected || response.hovered() {
            Color32::WHITE
        } else {
            Color32::from_gray(204)
        },
    );
    response
}
