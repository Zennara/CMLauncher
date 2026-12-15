use super::*;

pub(super) const ACCENT: Color32 = Color32::from_rgb(183, 28, 28);
const SIDEBAR: Color32 = Color32::from_rgb(26, 26, 26);
const HEADER: Color32 = Color32::from_rgb(27, 27, 27);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShellFocus {
    Standard,
    Controller,
    EnterPage,
}

// Start activates Play, the focused installation's Play, or Wishlist.
// Require the same enabled button on both sides of the input poll. A press
// cannot carry over to a new page, a newly finished install or a restored window.
#[derive(Default)]
pub(super) struct PlayShortcut {
    visible: Option<egui::Id>,
    requested: Option<egui::Id>,
    pub(super) icon: Option<crate::controller::Family>,
}

impl PlayShortcut {
    pub(super) fn begin_input(&mut self, start: bool) {
        self.requested = self.visible.take().filter(|_| start);
    }

    pub(super) fn card(&mut self, id: egui::Id) -> bool {
        self.visible = Some(id);
        self.requested.take() == Some(id)
    }

    pub(super) fn clicked(&mut self, ui: &egui::Ui, button: egui::Response, play: bool) -> bool {
        // The first row of a scroll area can straddle a fractional pixel at its top edge.
        let clip = ui.clip_rect().expand(0.5 / ui.ctx().pixels_per_point());
        if play && button.enabled() && ui.is_visible() && clip.contains_rect(button.rect) {
            self.visible = Some(button.id);
            if let Some(family) = self.icon {
                let center = button.rect.left_center()
                    + egui::vec2(if button.rect.width() > 100. { 24. } else { 15. }, 0.);
                prompts::start(ui.painter(), center, family);
            }
            if self.requested.take() == Some(button.id) {
                return true;
            }
        }
        button.clicked()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Account,
    Product(Entry),
    WhatsNew,
    Settings,
}

impl Section {
    const TRIGGER_ORDER: [Self; 8] = [
        Self::Product(Entry::Port(Port::CmzRedux)),
        Self::Product(Entry::Port(Port::CmwRedux)),
        Self::Product(Entry::Port(Port::CmRedux)),
        Self::Product(Entry::Game(Game::Cmz)),
        Self::Product(Entry::Game(Game::Cmw)),
        Self::Product(Entry::Resurrection),
        Self::WhatsNew,
        Self::Settings,
    ];

    fn tabs(self) -> &'static [(Page, &'static str)] {
        match self {
            Self::Product(Entry::Port(Port::CmzRedux)) => &[
                (Page::Port(Port::CmzRedux), "Play"),
                (Page::ReduxLibrary, "Installations"),
                (Page::ReduxPatchNotes, "Patch Notes"),
            ],
            Self::Product(Entry::Game(_)) => &[
                (Page::Play, "Play"),
                (Page::Library, "Installations"),
                (Page::PatchNotes, "Patch Notes"),
            ],
            _ => &[],
        }
    }
}

/// Scroll only the main page, independently of the mouse position and focused widget.
pub(super) fn scroll_page(
    ui: &mut egui::Ui,
    area: egui::ScrollArea,
    axis: f32,
    contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let output = area.animated(axis == 0.).show(ui, |ui| {
        contents(ui);
        if axis != 0. && !egui::Popup::is_any_open(ui.ctx()) {
            let dt = ui.input(|input| input.stable_dt.min(0.05));
            ui.scroll_with_delta(egui::vec2(0., -axis * 850. * dt));
        }
    });
    let overflow = output.content_size.y > output.inner_rect.height() + 1.;
    if axis != 0. && overflow {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    overflow
}

fn adjacent<T>(items: &[T], forward: bool, current: impl Fn(&T) -> bool) -> Option<&T> {
    let index = items.iter().position(current)?;
    let step = if forward { 1 } else { items.len() - 1 };
    Some(&items[(index + step) % items.len()])
}

impl Launcher {
    fn section(&self) -> Section {
        match self.page {
            Page::Steam => Section::Account,
            Page::Changelog => Section::WhatsNew,
            Page::Settings => Section::Settings,
            _ => Section::Product(self.entry()),
        }
    }

    pub(super) fn open_account(&mut self) {
        if self.page != Page::Steam {
            self.account_return = (self.signed_in || self.offline_mode).then_some(self.page);
            self.page = Page::Steam;
        }
    }

    fn open_section(&mut self, section: Section) {
        if section != Section::Account {
            self.account_return = None;
        }
        match section {
            Section::Account => self.open_account(),
            Section::Product(entry) => self.open_entry(entry),
            Section::WhatsNew => {
                self.page = Page::Changelog;
                self.load_launcher_history();
            }
            Section::Settings => self.page = Page::Settings,
        }
    }

    pub(super) fn navigate_shell(&mut self, action: Action) {
        let section = self.section();
        match action {
            Action::Back | Action::Account if section == Section::Account => {
                let Some(page) = self.account_return.take() else { return };
                if self.qr_sign_in.is_some() || self.challenge.is_some() {
                    self.cancel();
                }
                self.redux.resume_install = false;
                self.page = page;
            }
            Action::Account => self.open_section(Section::Account),
            Action::Previous | Action::Next => {
                let Some(&(page, _)) = adjacent(section.tabs(), action == Action::Next, |tab| {
                    tab.0 == self.page
                }) else {
                    return;
                };
                self.page = page;
            }
            Action::SidebarUp | Action::SidebarDown => {
                let order = &Section::TRIGGER_ORDER;
                let down = action == Action::SidebarDown;
                let Some(&next) = adjacent(order, down, |s| *s == section) else {
                    return;
                };
                self.open_section(next);
            }
            _ => return,
        }
        self.shell_focus = ShellFocus::EnterPage;
    }

    pub(super) fn shell(&mut self, root: &mut egui::Ui) {
        // A background job can raise an update prompt after raw input.
        if self.play_shortcut.requested.is_some() && !self.can_press_play(root.ctx()) {
            self.play_shortcut.requested = None;
        }
        let dialog_open = self.installation_dialog_open();
        let controller_active =
            self.shell_focus != ShellFocus::Standard || self.controller.scroll_axis() != 0.;
        let family = if self.smoke_output.is_some() {
            Some(crate::controller::Family::Xbox)
        } else {
            self.controller.family()
        };
        // Background hints stay in place while a popup owns input.
        let hints = family.filter(|_| controller_active);
        self.play_shortcut.icon = hints;
        // Controller directions use egui's Tab traversal. Keep the shell clickable
        // but leave it out of that traversal until keyboard or pointer input resumes.
        let nav_sense = if self.shell_focus == ShellFocus::Standard {
            egui::Sense::click()
        } else {
            egui::Sense::CLICK
        };
        let sidebar = egui::Panel::left("navigation")
            .exact_size(200.)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR))
            .show(root, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                if dialog_open {
                    ui.disable();
                }
                egui::Frame::new()
                    .fill(HEADER)
                    .show(ui, |ui| {
                        let response = sidebar_row(
                            ui,
                            "Steam Account",
                            60.,
                            self.section() == Section::Account,
                            nav_sense,
                        );
                        let rect = response.rect;
                        let avatar_rect = egui::Rect::from_center_size(
                            egui::pos2(rect.left() + 30., rect.center().y),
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
                        let left = rect.left() + 52.;
                        let right = if let Some(family) = hints {
                            let center = egui::pos2(rect.right() - 20., rect.center().y);
                            prompts::account(ui.painter(), center, family);
                            center.x - 16.
                        } else {
                            rect.right() - 10.
                        };
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            name.to_owned(),
                            egui::FontId::proportional(12.),
                            Color32::WHITE,
                        );
                        job.wrap = egui::text::TextWrapping::truncate_at_width(right - left);
                        let galley = ui.painter().layout_job(job);
                        ui.painter().galley(
                            egui::pos2(left, rect.center().y - 8. - galley.size().y / 2.),
                            galley,
                            Color32::WHITE,
                        );
                        ui.painter().text(
                            egui::pos2(left, rect.center().y + 8.),
                            egui::Align2::LEFT_CENTER,
                            "Steam Account",
                            egui::FontId::proportional(11.),
                            Color32::from_gray(170),
                        );
                        if response.clicked() {
                            self.open_section(Section::Account);
                        }
                    });
                ui.add_space(5.);
                for section in Section::TRIGGER_ORDER {
                    let Section::Product(entry) = section else {
                        continue;
                    };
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
                        self.artwork.sidebar_icon(entry)
                            .map_or(SidebarIcon::Text(initial), SidebarIcon::Image),
                        self.section() == section,
                        nav_sense,
                    )
                    .clicked()
                    {
                        self.open_section(section);
                    }
                    ui.add_space(2.);
                }
                let mut gap = ui.available_rect_before_wrap();
                if ui.available_height() >= 120. {
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            ui.add_space(15.);
                            ui.label(
                                RichText::new(env!("CMLAUNCHER_DISPLAY_VERSION"))
                                    .size(11.)
                                    .color(Color32::from_gray(119)),
                            );
                        });
                        for (section, text, icon) in [
                            (Section::Settings, "SETTINGS", SidebarIcon::Gear),
                            (Section::WhatsNew, "WHAT'S NEW", SidebarIcon::Text("=")),
                        ] {
                            let button = sidebar_button(
                                ui,
                                text,
                                icon,
                                self.section() == section,
                                nav_sense,
                            );
                            gap.max.y = button.rect.top();
                            if button.clicked() {
                                self.open_section(section);
                            }
                        }
                    });
                }
                (ui.painter().clone(), gap)
            })
            .inner;

        let section = self.section();
        let game_page = matches!(section, Section::Product(_));
        egui::Panel::top("edition-header")
            .exact_size(if self.page == Page::Changelog {
                0.
            } else {
                60.
            })
            .frame(egui::Frame::new().fill(HEADER))
            .show(root, |ui| {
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
                    let tabs = section.tabs();
                    if !tabs.is_empty() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.;
                            prompts::bumper(ui, hints, false);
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
                                    egui::Button::new(RichText::new(text).size(14.))
                                        .frame(false)
                                        .sense(nav_sense),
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
                            prompts::bumper(ui, hints, true);
                        });
                    }
                }
            });

        let content_page = self.page;
        let hero = matches!(
            content_page,
            Page::Play | Page::Resurrection | Page::Port(_)
        );
        let enter_page = self.shell_focus == ShellFocus::EnterPage;
        let card_navigation = controller_active
            && matches!(content_page, Page::Library | Page::ReduxLibrary | Page::Install);
        // Restore focus after mouse input or a dialog, only when the list owns input.
        let focus_selected = card_navigation
            && self.shell_input_available()
            && self.available()
            && !self.system_keyboard_active()
            && !egui::Popup::is_any_open(root.ctx())
            && (enter_page || self.library_nav.focused_action(root.ctx()).is_none());
        self.library_nav
            .begin(content_page, focus_selected, card_navigation, hints);
        if enter_page || focus_selected {
            self.shell_focus = ShellFocus::Controller;
            root.memory_mut(|m| m.stop_text_input());
        }
        // The play bar is drawn first, but only the Play page should start there.
        if enter_page && hero {
            root.memory_mut(|m| m.move_focus(egui::FocusDirection::Next));
        }
        if game_page && !card_navigation {
            self.play_bar(root);
        }
        // Signed-in accounts only have a destructive sign-out button.
        if enter_page
            && !hero
            && !card_navigation
            && !(content_page == Page::Steam && self.signed_in)
        {
            root.memory_mut(|m| m.move_focus(egui::FocusDirection::Next));
        }
        let scroll = if self.shell_input_available()
            && !self.operation_progress_open()
            && !self.system_keyboard_active()
            && !egui::Popup::is_any_open(root.ctx())
        {
            self.controller.scroll_axis()
        } else {
            0.
        };
        let overflow =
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
                .show(root, |ui| {
                    if dialog_open {
                        ui.disable();
                    }
                    if hero {
                        self.hero(ui);
                        false
                    } else if content_page == Page::Changelog {
                        self.whats_new(ui, scroll)
                    } else if content_page == Page::ReduxPatchNotes {
                        self.redux_patch_notes(ui, scroll)
                    } else if matches!(
                        content_page,
                        Page::Library | Page::Install | Page::ReduxLibrary
                    ) {
                        let redux = content_page == Page::ReduxLibrary;
                        // Keep the header visible and button IDs stable when switching
                        // input modes adds or removes the bottom Play bar.
                        let library = egui::UiBuilder::new()
                            .scope_id(egui::Id::unique("installation-library"));
                        ui.scope_builder(library, |ui| {
                            if redux {
                                self.redux_library_header(ui);
                            } else {
                                self.library_header(ui);
                            }
                            scroll_page(ui, egui::ScrollArea::vertical(), scroll, |ui| {
                                if redux {
                                    self.redux_library(ui);
                                } else {
                                    self.library(ui);
                                }
                            })
                        })
                        .inner
                    } else {
                        scroll_page(ui, egui::ScrollArea::vertical(), scroll, |ui| {
                            match content_page {
                                Page::Steam => self.steam_page(ui),
                                Page::Settings => self.settings_page(ui),
                                Page::PatchNotes => self.patch_notes(ui),
                                _ => {}
                            }
                        })
                    }
                })
                .inner;
        if let Some(family) = hints {
            let (painter, bounds) = sidebar;
            prompts::sidebar(&painter, bounds, family, overflow, self.page == Page::Steam);
        }
        if self.page == Page::Install {
            let open = installation_form::window(root.ctx(), installation_form::Mode::New, |ui| {
                self.install_page(ui)
            });
            if !open && self.page == Page::Install {
                self.page = Page::Library;
            }
        }
    }

    fn play_bar(&mut self, root: &mut egui::Ui) {
        let dialog_open = self.installation_dialog_open();
        egui::Panel::bottom("play-bar")
            .exact_size(68.)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(10.))
            .show(root, |ui| {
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
                        let picker = super::installation_cards::installation_picker(
                            "play-installation",
                            label,
                        )
                        .show_ui(ui, |ui| {
                            if steam_present
                                && self.library_nav.choice(
                                    ui.selectable_label(self.steam_selected, "Steam Installation"),
                                    self.steam_selected,
                                )
                            {
                                self.steam_selected = true;
                                ui.close();
                            }
                            for (index, installation) in self.installations.iter().enumerate() {
                                let selected =
                                    !self.steam_selected && self.selected_install == index;
                                let name = format!(
                                    "{}   {}",
                                    installation.name, installation.metadata.version
                                );
                                if self
                                    .library_nav
                                    .choice(ui.selectable_label(selected, name), selected)
                                {
                                    self.selected_install = index;
                                    self.steam_selected = false;
                                    ui.close();
                                }
                            }
                            if self.installations.is_empty() && !steam_present {
                                ui.label("No Installations");
                            }
                        });
                        self.library_nav.picker(picker);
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
                        let play = ui.add_enabled(can_play, button.min_size(egui::vec2(202., 46.)));
                        let play = self.library_nav.bar.track(4, play);
                        if self.play_shortcut.clicked(ui, play, !port) {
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
            let aspect = texture.resolution_vec2().x / texture.resolution_vec2().y;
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
            let original = texture.resolution_vec2();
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

enum SidebarIcon<'a> {
    Image(&'a egui::TextureHandle),
    Text(&'a str),
    Gear,
}

fn sidebar_row(
    ui: &mut egui::Ui,
    text: &str,
    height: f32,
    selected: bool,
    sense: egui::Sense,
) -> egui::Response {
    let response = ui.add_sized(
        [200., height],
        egui::Button::new("")
            .sense(sense)
            .fill(if selected {
                Color32::from_gray(32)
            } else {
                Color32::TRANSPARENT
            })
            .stroke(egui::Stroke::NONE)
            .corner_radius(0.),
    );
    let rect = response.rect;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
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
    response
}

fn sidebar_button(
    ui: &mut egui::Ui,
    text: &str,
    icon: SidebarIcon<'_>,
    selected: bool,
    sense: egui::Sense,
) -> egui::Response {
    let response = sidebar_row(ui, text, 40., selected, sense);
    let rect = response.rect;
    let center = egui::pos2(rect.left() + 24., rect.center().y);
    let color = Color32::from_gray(204);
    let painter = ui.painter();
    match icon {
        SidebarIcon::Image(texture) => {
            painter.image(
                texture.id(),
                egui::Rect::from_center_size(center, egui::vec2(18., 18.)),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        SidebarIcon::Text(glyph) => {
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                glyph,
                egui::FontId::proportional(14.),
                color,
            );
        }
        SidebarIcon::Gear => {
            // The bundled font has no gear glyph.
            painter.circle_stroke(center, 4.6, egui::Stroke::new(3.2, color));
            for tooth in 0..8 {
                let axis = egui::Vec2::angled(tooth as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment(
                    [center + axis * 5.4, center + axis * 8.3],
                    egui::Stroke::new(2.6, color),
                );
            }
        }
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

#[cfg(test)]
mod tests;
