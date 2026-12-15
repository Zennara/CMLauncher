use super::Action;
use eframe::egui::{self, Id, Response};

pub(super) const COLUMNS: usize = 7;

#[derive(Default)]
pub(in crate::app) struct Navigation {
    controls: Vec<Id>,
    edit: bool,
    enter: bool,
    choices: Vec<Id>,
    grid: bool,
    picker: Option<Id>,
    scroll_to: Option<Id>,
    pub(super) scroll: f32,
    pub(in crate::app) shortcut: Option<Action>,
}

impl Navigation {
    pub(in crate::app) fn begin(&mut self, edit: bool, scroll: f32) {
        // An egui window can spend its first frame sizing disabled controls.
        self.enter = edit && (!self.edit || self.enter);
        self.edit = edit;
        self.scroll = scroll;
        self.controls.clear();
        self.choices.clear();
    }

    pub(in crate::app) fn control(&mut self, response: &Response) {
        if !self.edit || !response.enabled() {
            return;
        }
        self.controls.push(response.id);
        if self.enter {
            self.enter = false;
            if !egui::Popup::is_any_open(&response.ctx) {
                response.request_focus();
                self.scroll_to = Some(response.id);
            }
        }
        self.reveal(response);
    }

    fn reveal(&mut self, response: &Response) {
        if self.scroll_to == Some(response.id) {
            response.scroll_to_me(None);
            self.scroll_to = None;
        }
    }

    fn choice(&mut self, item: &Response, selected: bool) {
        self.choices.push(item.id);
        if self.picker.is_none() && (selected || self.choices.len() == 1) {
            item.request_focus();
            self.scroll_to = Some(item.id);
        }
        self.reveal(item);
    }

    pub(in crate::app) fn version<T: PartialEq>(
        &mut self,
        ui: &mut egui::Ui,
        current: &mut T,
        value: T,
        label: &str,
    ) {
        let selected = *current == value;
        let item = ui.selectable_value(current, value, label);
        self.choice(&item, selected);
        if item.clicked() {
            ui.close();
        }
    }

    pub(super) fn icon(&mut self, item: &Response, selected: bool) -> bool {
        self.choice(item, selected);
        if item.has_focus() {
            item.ctx
                .layer_painter(item.layer_id)
                .with_clip_rect(item.rect.intersect(item.interact_rect))
                .rect_stroke(
                    item.rect,
                    2.,
                    egui::Stroke::new(2., egui::Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
        }
        item.clicked()
    }

    pub(super) fn popup(&mut self, menu: &egui::InnerResponse<Option<()>>, grid: bool) {
        self.control(&menu.response);
        if menu.inner.is_some() {
            self.picker = Some(menu.response.id);
            self.grid = grid;
            if !egui::Popup::is_any_open(&menu.response.ctx) {
                self.close_popup(&menu.response.ctx);
            }
        } else if self.picker == Some(menu.response.id) {
            self.close_popup(&menu.response.ctx);
        }
    }

    // A scroll can leave focus outside the viewport. Use the first press to
    // bring that choice back before allowing Enter to activate it.
    pub(in crate::app) fn reveal_hidden_choice(&mut self, ctx: &egui::Context) -> bool {
        if self.picker.is_none() || !egui::Popup::is_any_open(ctx) {
            return false;
        }
        let Some(id) = ctx
            .memory(|m| m.focused())
            .filter(|id| self.choices.contains(id))
        else {
            return true;
        };
        if ctx
            .read_response(id)
            .is_some_and(|r| r.interact_rect.contains(r.rect.center()))
        {
            return false;
        }
        self.scroll_to = Some(id);
        true
    }

    pub(in crate::app) fn close_popup(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.picker.take() {
            ctx.memory_mut(|m| m.request_focus(id));
            self.choices.clear();
            self.scroll_to = None;
        }
    }

    pub(in crate::app) fn navigate(&mut self, ctx: &egui::Context, action: Action) -> bool {
        let popup = egui::Popup::is_any_open(ctx);
        let items = if popup && self.picker.is_some() {
            &self.choices
        } else if !popup && self.edit {
            &self.controls
        } else {
            return false;
        };
        if items.is_empty() {
            return true;
        }
        let current = ctx
            .memory(|m| m.focused())
            .and_then(|focus| items.iter().position(|&id| id == focus));
        let next = match current {
            None => 0,
            Some(i) if popup && self.grid => neighbor(i, items.len(), action),
            Some(i) if matches!(action, Action::Up | Action::Left) => i.saturating_sub(1),
            Some(i) => (i + 1).min(items.len() - 1),
        };
        let id = items[next];
        ctx.memory_mut(|m| m.request_focus(id));
        self.scroll_to = Some(id);
        true
    }
}

fn neighbor(i: usize, count: usize, action: Action) -> usize {
    match action {
        Action::Left if i % COLUMNS > 0 => i - 1,
        Action::Right if (i + 1) % COLUMNS != 0 && i + 1 < count => i + 1,
        Action::Up if i >= COLUMNS => i - COLUMNS,
        Action::Down if (i / COLUMNS + 1) * COLUMNS < count => (i + COLUMNS).min(count - 1),
        _ => i,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{test_frame, Entry, Launcher, Page, Port, ShellFocus};

    fn draw(app: &mut Launcher, ctx: &egui::Context, actions: Vec<Action>) -> Option<Id> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000., 700.),
            )),
            ..Default::default()
        };
        app.controller_input(ctx, &mut input, actions);
        test_frame(ctx, input, |root| {
            app.shell(root);
            app.redux_version_dialog(root.ctx());
        });
        ctx.memory(|m| m.focused())
    }

    #[test]
    fn edit_focus_enters_the_folder_and_returns_from_the_icon_grid() {
        let ctx = egui::Context::default();
        let mut app = crate::app::tests::app();
        app.proceed_offline();
        app.smoke_output = Some(app.store.root().to_owned());
        app.open_entry(Entry::Port(Port::CmzRedux));
        app.page = Page::ReduxLibrary;
        app.refresh_redux();
        let mut slot = app.redux.slot.clone().unwrap();
        slot.has_folder = true;
        app.redux.slot = Some(slot.clone());
        let texture = ctx.load_texture(
            "block",
            egui::ColorImage::filled([2, 2], egui::Color32::RED),
            Default::default(),
        );
        app.artwork.blocks = (0..50).map(|i| (i.to_string(), texture.clone())).collect();
        app.open_version_dialog(Some(&slot));
        app.shell_focus = ShellFocus::Controller;
        draw(&mut app, &ctx, vec![]);
        let first = draw(&mut app, &ctx, vec![]);
        let controls = app.form_nav.controls.clone();
        assert_eq!(controls.len(), 4);
        assert_eq!(first, Some(controls[0]));
        assert_eq!(draw(&mut app, &ctx, vec![Action::Down]), Some(controls[1]));
        draw(&mut app, &ctx, vec![Action::Accept]);
        let icon = draw(&mut app, &ctx, vec![Action::AcceptReleased]);
        assert!(egui::Popup::is_any_open(&ctx));
        assert_eq!(icon, Some(app.form_nav.choices[0]));
        let next = draw(&mut app, &ctx, vec![Action::Down, Action::Right]);
        assert_eq!(next, Some(app.form_nav.choices[8]));
        // Reproduce the focus left behind by a right-stick scroll.
        let hidden = app.form_nav.choices[49];
        ctx.memory_mut(|m| m.request_focus(hidden));
        assert!(!ctx
            .read_response(hidden)
            .unwrap()
            .interact_rect
            .is_positive());
        draw(&mut app, &ctx, vec![Action::Accept]);
        assert!(egui::Popup::is_any_open(&ctx));
        draw(&mut app, &ctx, vec![Action::AcceptReleased]);
        for _ in 0..24 {
            draw(&mut app, &ctx, vec![]);
        }
        assert!(ctx
            .read_response(hidden)
            .unwrap()
            .interact_rect
            .is_positive());
        draw(&mut app, &ctx, vec![Action::Accept]);
        assert_eq!(
            draw(&mut app, &ctx, vec![Action::AcceptReleased]),
            Some(controls[1])
        );
        assert!(!egui::Popup::is_any_open(&ctx));
        draw(&mut app, &ctx, vec![Action::Accept]);
        draw(&mut app, &ctx, vec![Action::AcceptReleased]);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            app.form_nav.choices.last().copied()
        );
        assert_eq!(draw(&mut app, &ctx, vec![Action::Back]), Some(controls[1]));
        assert!(!egui::Popup::is_any_open(&ctx));
        assert_eq!(draw(&mut app, &ctx, vec![Action::Down]), Some(controls[2]));
        assert_eq!(draw(&mut app, &ctx, vec![Action::Down]), Some(controls[3]));
        draw(&mut app, &ctx, vec![Action::Accept]);
        draw(&mut app, &ctx, vec![Action::AcceptReleased]);
        assert!(egui::Popup::is_any_open(&ctx));
        let last = draw(
            &mut app,
            &ctx,
            vec![Action::Down, Action::Down, Action::Down],
        );
        assert_eq!(last, app.form_nav.choices.last().copied());
        assert_eq!(draw(&mut app, &ctx, vec![Action::Back]), Some(controls[3]));
        assert_eq!(draw(&mut app, &ctx, vec![Action::Up]), Some(controls[2]));
        assert_eq!(
            draw(&mut app, &ctx, vec![Action::Up, Action::Up]),
            Some(controls[0])
        );
        draw(&mut app, &ctx, vec![Action::Back]);
        assert!(app.redux.dialog.is_none());
    }

    #[test]
    fn right_stick_scrolls_the_grid_in_both_directions() {
        let ctx = egui::Context::default();
        let mut nav = Navigation::default();
        let texture = ctx.load_texture(
            "block",
            egui::ColorImage::filled([2, 2], egui::Color32::RED),
            Default::default(),
        );
        let blocks: Vec<_> = (0..84).map(|i| (i.to_string(), texture.clone())).collect();
        let mut selected = "0".to_owned();
        let mut draw = |open: bool, axis: f32| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                ..Default::default()
            };
            if open {
                input
                    .events
                    .push(crate::controller::navigation_event(Action::Accept).unwrap());
            }
            test_frame(&ctx, input, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    nav.begin(true, axis);
                    super::super::icon_picker(ui, &blocks, &mut selected, &mut nav);
                });
            });
            nav.choices
                .first()
                .and_then(|id| ctx.read_response(*id))
                .map(|r| r.rect.top())
        };
        draw(false, 0.);
        draw(true, 0.);
        let top = draw(false, 0.).unwrap();
        for _ in 0..12 {
            draw(false, 1.);
        }
        let down = draw(false, 0.).unwrap();
        assert!(down < top);
        for _ in 0..12 {
            draw(false, -1.);
        }
        assert!(draw(false, 0.).unwrap() > down);
        assert_eq!(selected, "0");
    }

    #[test]
    fn grid_edges_and_partial_last_row() {
        assert_eq!(neighbor(6, 16, Action::Right), 6);
        assert_eq!(neighbor(7, 16, Action::Left), 7);
        assert_eq!(neighbor(6, 16, Action::Down), 13);
        assert_eq!(neighbor(13, 16, Action::Down), 15);
        assert_eq!(neighbor(15, 16, Action::Up), 8);
        assert_eq!(neighbor(15, 16, Action::Down), 15);
    }
}
