use super::{egui, Field, Launcher, OnScreenKeyboard, Page, ShellFocus};
use crate::{
    keyboard::{self, Keyboard, Outcome},
    platform_keyboard::{self, Status, SystemKeyboard},
};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) struct Editor {
    field: Field,
    id: egui::Id,
}

impl Editor {
    pub(super) fn focus(self, ctx: &egui::Context) {
        ctx.memory_mut(|memory| memory.request_focus(self.id));
    }
}

enum Activation {
    Focused,
    Tap(Editor),
}

#[derive(Default)]
pub(super) struct KeyboardInput {
    pub(super) editor: Vec<Editor>,
    request: Option<Activation>,
    restore_focus: Option<Editor>,
    system: Option<(Editor, SystemKeyboard)>,
    pub(super) builtin: Option<(Editor, Keyboard)>,
    pub(super) accept_held: bool,
    pub(super) reveal_focused: bool,
}

impl Launcher {
    fn can_edit_with_keyboard(&self, field: Field) -> bool {
        if self.close_confirmation || self.delete_confirmation.is_some() || self.updates.show_offer
        {
            return false;
        }
        if self.redux.dialog.is_some() {
            return field == Field::ReduxName;
        }
        if self.editing.is_some() {
            return field == Field::Name;
        }
        if !self.signed_in && !self.offline_mode || self.page == Page::Steam {
            return match field {
                Field::Username | Field::Password => !self.signed_in && self.available(),
                Field::Guard => self
                    .challenge
                    .as_ref()
                    .is_some_and(|challenge| challenge.method != "approval"),
                _ => false,
            };
        }
        match self.page {
            Page::Settings => matches!(
                field,
                Field::Helper | Field::Proton | Field::Wine | Field::SteamRoot
            ),
            Page::Install => matches!(field, Field::Name | Field::Source),
            _ => false,
        }
    }

    // A controller trackpad can send a primary click. Keep controller mode
    // through release only for a press on an active installation name field.
    pub(super) fn controller_name_press(&self, ctx: &egui::Context, pos: egui::Pos2) -> bool {
        self.shell_focus == ShellFocus::Controller
            && self.settings.on_screen_keyboard != OnScreenKeyboard::None
            && self.keyboard.builtin.is_none()
            && !egui::Popup::is_any_open(ctx)
            && self.keyboard.editor.iter().any(|editor| {
                matches!(editor.field, Field::Name | Field::ReduxName)
                    && self.can_edit_with_keyboard(editor.field)
                    && ctx
                        .read_response(editor.id)
                        .is_some_and(|r| r.interact_rect.contains(pos))
            })
    }

    pub(super) fn remember_keyboard_editor(
        &mut self,
        field: Field,
        response: &egui::Response,
        visible: bool,
    ) {
        if !response.enabled() || !visible {
            return;
        }
        let editor = Editor {
            field,
            id: response.id,
        };
        self.keyboard.editor.push(editor);

        // Winit pairs a tap with a primary click. Check the release itself, since
        // a touchscreen laptop can switch back to mouse input on the next click.
        let controller_click = self.shell_focus == ShellFocus::Controller
            && matches!(field, Field::Name | Field::ReduxName);
        if response.clicked_by(egui::PointerButton::Primary)
            && response.ctx.input(|input| {
                input.focused
                    && (controller_click || input.events.iter().any(|event| {
                        matches!(event, egui::Event::Touch { phase: egui::TouchPhase::End, pos, .. }
                        if response.interact_rect.contains(*pos))
                    }))
            })
            && self.settings.on_screen_keyboard != OnScreenKeyboard::None
            && self.keyboard.builtin.is_none()
        {
            // Modal forms can temporarily take their dialog out of Launcher
            // while drawing. Check eligibility once the whole UI is registered.
            self.keyboard.request = Some(Activation::Tap(editor));
        }
    }

    fn visible_editor(&self, target: Editor) -> Option<Editor> {
        self.keyboard.editor.iter().copied().find(|editor| {
            editor.id == target.id
                && editor.field == target.field
                && self.can_edit_with_keyboard(editor.field)
        })
    }

    pub(super) fn system_keyboard_active(&self) -> bool {
        self.keyboard.system.is_some()
    }

    pub(super) fn keyboard_request_pending(&self) -> bool {
        self.keyboard.request.is_some()
            || self
                .keyboard
                .system
                .as_ref()
                .is_some_and(|(_, session)| session.opening())
    }

    pub(super) fn request_focused_keyboard(&mut self, ctx: &egui::Context) -> bool {
        if self.settings.on_screen_keyboard == OnScreenKeyboard::None {
            return false;
        }
        if self.keyboard_request_pending() {
            return true;
        }
        self.keyboard.request = self.focused_editor(ctx).map(|_| Activation::Focused);
        self.keyboard.request.is_some()
    }

    fn focused_editor(&self, ctx: &egui::Context) -> Option<Editor> {
        let focused = ctx.memory(|memory| memory.focused());
        self.keyboard
            .editor
            .iter()
            .find(|e| Some(e.id) == focused && self.can_edit_with_keyboard(e.field))
            .copied()
    }

    pub(super) fn cancel_keyboard_request(&mut self) -> bool {
        let requested = self.keyboard.request.take().is_some();
        let active = self
            .keyboard
            .system
            .take()
            .is_some_and(|(_, mut session)| !session.closed());
        requested || active
    }

    fn keyboard_value(&mut self, field: Field) -> Option<&mut String> {
        if field == Field::ReduxName {
            self.redux
                .dialog
                .as_mut()
                .and_then(|dialog| dialog.editable_name())
        } else {
            Some(self.field_value(field))
        }
    }

    fn start_builtin_keyboard(&mut self, context: &egui::Context, editor: Editor) {
        if self.keyboard.builtin.is_some() {
            return;
        }
        if let Some(text) = self.keyboard_value(editor.field) {
            context.data_mut(|data| {
                data.remove::<egui::text_edit::TextEditState>(egui::Id::unique(keyboard::DRAFT_ID))
            });
            self.keyboard.builtin = Some((
                editor,
                Keyboard::new(text.clone(), editor.field == Field::Password),
            ));
        }
    }

    pub(super) fn finish_keyboard(&mut self, ctx: &egui::Context, outcome: Outcome) {
        let Some((editor, _)) = self.keyboard.builtin.take() else {
            return;
        };
        // A release can still be queued behind Start or B in this SDL poll.
        self.keyboard.accept_held = false;
        ctx.data_mut(|data| {
            data.remove::<egui::text_edit::TextEditState>(egui::Id::unique(keyboard::DRAFT_ID))
        });
        if self.visible_editor(editor).is_some() {
            if let Outcome::Apply(text) = outcome {
                if let Some(value) = self.keyboard_value(editor.field) {
                    *value = text;
                }
            }
            // egui can clear focus while registering the form behind the previous
            // modal layer. Restore it after the form has been laid out again.
            self.keyboard.restore_focus = Some(editor);
            ctx.request_repaint();
        }
    }

    fn system_keyboard_target(&self, ctx: &egui::Context, editor: Editor) -> bool {
        self.settings.on_screen_keyboard == OnScreenKeyboard::System
            && ctx.input(|input| input.focused)
            && ctx.memory(|memory| memory.has_focus(editor.id))
            && self.visible_editor(editor).is_some()
    }

    pub(super) fn show_keyboard(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some(editor) = self
            .keyboard
            .restore_focus
            .take()
            .and_then(|e| self.visible_editor(e))
        {
            editor.focus(ctx);
        }
        // Shift+Tab may finish moving focus after the controller input hook.
        let target = match self.keyboard.request.take() {
            Some(Activation::Focused) => self.focused_editor(ctx),
            Some(Activation::Tap(editor)) => self.visible_editor(editor),
            None => None,
        };
        if let Some(editor) = target {
            editor.focus(ctx);
            match self.settings.on_screen_keyboard {
                OnScreenKeyboard::System => {
                    // Desktop keyboards send input to the focused field. A tap on
                    // another editor can reuse the same window's open request.
                    let session = self
                        .keyboard
                        .system
                        .take()
                        .map(|(_, session)| session)
                        .and_then(|mut session| session.reactivate().then_some(session))
                        .or_else(|| platform_keyboard::show(frame));
                    self.keyboard.system = session.map(|session| (editor, session));
                    if self.keyboard.system.is_none() {
                        self.start_builtin_keyboard(ctx, editor);
                    }
                }
                OnScreenKeyboard::BuiltIn => self.start_builtin_keyboard(ctx, editor),
                OnScreenKeyboard::None => {}
            }
        }
        if let Some((editor, mut session)) = self.keyboard.system.take() {
            if self.system_keyboard_target(ctx, editor) {
                match session.poll() {
                    Status::Opening | Status::Visible => {
                        if session.opening() {
                            ctx.request_repaint_after(Duration::from_millis(50));
                        }
                        self.keyboard.system = Some((editor, session));
                    }
                    Status::Unavailable => self.start_builtin_keyboard(ctx, editor),
                    Status::Closed => {}
                }
            }
        }
        let valid = self
            .keyboard
            .builtin
            .as_ref()
            .is_none_or(|(editor, _)| self.visible_editor(*editor).is_some());
        if !valid {
            self.finish_keyboard(ctx, Outcome::Cancel);
        }
        if let Some((editor, keyboard)) = &mut self.keyboard.builtin {
            let family = if self.smoke_output.is_some() {
                Some(crate::controller::Family::Xbox)
            } else if self.shell_focus != super::ShellFocus::Standard {
                self.controller.family()
            } else {
                None
            };
            if let Some(outcome) = keyboard.show(ctx, editor.field.label(), family) {
                self.finish_keyboard(ctx, outcome);
            }
        }
    }

    pub(super) fn clear_keyboard_events(
        &mut self,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) {
        if self.keyboard.builtin.is_some() && input.focused {
            let draft_focused =
                ctx.memory(|memory| memory.has_focus(egui::Id::unique(keyboard::DRAFT_ID)));
            let mut close = None;
            input.events.retain(|event| match event {
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => {
                    close = Some(false);
                    false
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } if draft_focused => {
                    close = Some(true);
                    false
                }
                _ => true,
            });
            if let Some(apply) = close {
                if apply {
                    self.keyboard.builtin.as_mut().unwrap().1.request_submit();
                } else {
                    self.finish_keyboard(ctx, Outcome::Cancel);
                }
            }
        } else if self.keyboard.request.is_some() || self.keyboard.system.is_some() {
            let escape = |event: &egui::Event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
                )
            };
            if input.events.iter().any(escape) && self.cancel_keyboard_request() {
                input.events.retain(|event| !escape(event));
            }
        }
    }

    #[cfg(test)]
    pub(super) fn fake_keyboard_editor(&mut self, field: Field) -> Editor {
        let editor = Editor {
            field,
            id: egui::Id::unique("keyboard-test-field"),
        };
        self.keyboard.editor.push(editor);
        editor
    }

    pub(super) fn smoke_keyboard(&mut self, context: &egui::Context) {
        if let Some(editor) = self
            .keyboard
            .editor
            .iter()
            .find(|e| e.field == Field::Password)
            .copied()
        {
            self.start_builtin_keyboard(context, editor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::test_frame, controller::Action};

    fn form(
        app: &mut Launcher,
        ctx: &egui::Context,
        actions: Vec<Action>,
        events: Vec<egui::Event>,
    ) {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000., 700.),
            )),
            events,
            ..Default::default()
        };
        app.controller_input(ctx, &mut input, actions);
        app.clear_keyboard_events(ctx, &mut input);
        test_frame(ctx, input, |root| {
            if app.offline_mode {
                eframe::App::ui(app, root, &mut eframe::Frame::_new_kittest());
            } else {
                app.keyboard.editor.clear();
                app.show_password_sign_in = true;
                app.sign_in_screen(root);
                app.show_keyboard(ctx, &eframe::Frame::_new_kittest());
            }
        });
    }

    fn click(app: &mut Launcher, ctx: &egui::Context, field: Editor, touch: bool) {
        let pos = ctx.read_response(field.id).unwrap().rect.center();
        for pressed in [true, false] {
            let mut events = Vec::new();
            if touch {
                events.push(egui::Event::Touch {
                    device_id: egui::TouchDeviceId(0),
                    id: egui::TouchId(1),
                    phase: if pressed {
                        egui::TouchPhase::Start
                    } else {
                        egui::TouchPhase::End
                    },
                    pos,
                    force: None,
                });
            }
            if pressed {
                events.push(egui::Event::PointerMoved(pos));
            }
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
            if touch && !pressed {
                events.push(egui::Event::PointerGone);
            }
            form(app, ctx, vec![], events);
        }
    }

    #[test]
    fn tap_opens_the_tapped_field_and_mouse_clicks_still_edit_in_place() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        form(&mut app, &ctx, vec![], vec![]);
        let username = app.keyboard.editor[0];
        let password = app.keyboard.editor[1];
        click(&mut app, &ctx, username, false);
        assert!(ctx.memory(|m| m.has_focus(username.id)));
        assert!(app.keyboard.builtin.is_none());
        click(&mut app, &ctx, password, true);
        assert!(app
            .keyboard
            .builtin
            .as_ref()
            .is_some_and(|(e, _)| e.field == Field::Password));
        form(&mut app, &ctx, vec![Action::Back], vec![]);
        assert!(app.keyboard.builtin.is_none());
        click(&mut app, &ctx, username, false);
        assert!(app.keyboard.builtin.is_none());
        form(
            &mut app,
            &ctx,
            vec![],
            vec![egui::Event::Text("test".into())],
        );
        assert_eq!(app.username, "test");
        app.settings.on_screen_keyboard = OnScreenKeyboard::None;
        click(&mut app, &ctx, password, true);
        assert!(app.keyboard.builtin.is_none());
        assert!(ctx.memory(|m| m.has_focus(password.id)));
    }

    #[test]
    fn tapping_the_name_in_a_new_redux_installation_targets_the_dialog() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.proceed_offline();
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        app.open_version_dialog(None);
        for _ in 0..3 {
            form(&mut app, &ctx, vec![], vec![]);
        }
        let name = app.keyboard.editor[0];
        click(&mut app, &ctx, name, true);
        assert!(app
            .keyboard
            .builtin
            .as_ref()
            .is_some_and(|(e, _)| e.field == Field::ReduxName));
        form(&mut app, &ctx, vec![Action::Back], vec![]);
        assert!(app.keyboard.builtin.is_none());
        assert!(app.redux.dialog.is_some());
    }

    #[test]
    fn controller_can_activate_and_cancel_the_name_in_each_installation_editor() {
        use crate::app::{Game, Installation, Metadata};
        for game in [Some(Game::Cmz), Some(Game::Cmw), None] {
            let mut app = super::super::tests::app();
            let ctx = egui::Context::default();
            app.proceed_offline();
            app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
            if let Some(game) = game {
                app.select_game(game);
                app.page = Page::Library;
                app.name = "Original".into();
                app.editing = Some(Installation {
                    game,
                    root: app.store.installations_path(game).join("Original"),
                    name: app.name.clone(),
                    metadata: Metadata::default(),
                });
            } else {
                app.page = Page::ReduxLibrary;
                app.refresh_redux();
                let slot = app.redux.slot.clone().unwrap();
                app.open_version_dialog(Some(&slot));
            }
            let page = app.page;
            for _ in 0..4 {
                form(&mut app, &ctx, vec![], vec![]);
            }
            let name = app.keyboard.editor[0];
            click(&mut app, &ctx, name, false);
            assert!(app.keyboard.builtin.is_none());

            ctx.memory_mut(|m| m.surrender_focus(name.id));
            for _ in 0..12 {
                form(&mut app, &ctx, vec![Action::Down], vec![]);
                if ctx.memory(|m| m.has_focus(name.id)) {
                    break;
                }
            }
            assert!(ctx.memory(|m| m.has_focus(name.id)), "{page:?}");
            assert!(app.keyboard.builtin.is_none());
            form(&mut app, &ctx, vec![Action::Accept], vec![]);
            assert!(app.keyboard.builtin.is_some());
            form(
                &mut app,
                &ctx,
                vec![Action::AcceptReleased, Action::Back],
                vec![],
            );
            assert!(app.keyboard.builtin.is_none() && app.installation_dialog_open());
            form(&mut app, &ctx, vec![], vec![]);
            assert!(ctx.memory(|m| m.has_focus(name.id)));
            click(&mut app, &ctx, name, false);
            assert!(app
                .keyboard
                .builtin
                .as_ref()
                .is_some_and(|(e, _)| e.id == name.id));
            app.finish_keyboard(&ctx, Outcome::Apply("New name".into()));
            assert_eq!(app.keyboard_value(name.field).unwrap(), "New name");
            form(&mut app, &ctx, vec![Action::Back], vec![]);
            assert!(!app.installation_dialog_open());
            assert_eq!(app.page, page);
        }
    }

    #[test]
    fn steam_back_mapping_closes_one_layer_and_never_changes_the_tab() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.proceed_offline();
        app.page = Page::ReduxLibrary;
        app.open_version_dialog(None);
        let escape = || crate::controller::navigation_event(Action::Back).unwrap();
        form(&mut app, &ctx, vec![], vec![]);
        let popup = egui::Id::unique("test-version-picker");
        egui::Popup::open_id(&ctx, popup);
        form(&mut app, &ctx, vec![], vec![escape()]);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(app.installation_dialog_open());
        app.close_confirmation = true;
        form(&mut app, &ctx, vec![Action::Back], vec![escape()]);
        assert!(!app.close_confirmation && app.installation_dialog_open());
        form(&mut app, &ctx, vec![], vec![escape()]);
        assert!(!app.installation_dialog_open());
        form(&mut app, &ctx, vec![], vec![escape()]);
        assert_eq!(app.page, Page::ReduxLibrary);
    }

    #[test]
    fn quick_navigation_and_accept_cannot_open_the_previous_field() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        form(&mut app, &ctx, vec![], vec![]);
        let username = app.keyboard.editor[0];
        username.focus(&ctx);
        form(&mut app, &ctx, vec![Action::Down, Action::Accept], vec![]);
        assert!(app.keyboard.builtin.is_none());
        assert!(!ctx.memory(|m| m.has_focus(username.id)));
    }

    #[test]
    fn reverse_traversal_cannot_reopen_the_field_being_left() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        form(&mut app, &ctx, vec![], vec![]);
        let password = app.keyboard.editor[1];
        password.focus(&ctx);
        form(&mut app, &ctx, vec![Action::Up], vec![]);
        form(&mut app, &ctx, vec![Action::Accept], vec![]);
        assert!(!ctx.memory(|m| m.has_focus(password.id)));
        assert!(app.keyboard.builtin.is_none());
    }

    #[test]
    fn navigation_only_focuses_the_field_accept_opens_it_and_back_cancels() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        app.page = Page::Steam;
        form(&mut app, &ctx, vec![], vec![]);
        form(&mut app, &ctx, vec![Action::Down], vec![]);
        assert!(ctx.memory(|m| m.has_focus(app.keyboard.editor[0].id)));
        assert!(app.keyboard.builtin.is_none());
        form(&mut app, &ctx, vec![Action::Accept], vec![]);
        assert!(app
            .keyboard
            .builtin
            .as_ref()
            .is_some_and(|(e, _)| e.field == Field::Username));
        form(
            &mut app,
            &ctx,
            vec![Action::AcceptReleased, Action::Accept, Action::Back],
            vec![],
        );
        assert!(app.keyboard.builtin.is_none());
        assert!(app.username.is_empty());
        assert_eq!(app.page, Page::Steam);
        assert!(ctx.memory(|m| m.has_focus(app.keyboard.editor[0].id)));
        form(&mut app, &ctx, vec![Action::Back], vec![]);
        assert_eq!(app.page, Page::Steam);
    }

    #[test]
    fn none_suppresses_keyboard_requests_and_previous_pages_cannot_edit_stale_fields() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        app.fake_keyboard_editor(Field::Password).focus(&ctx);
        app.settings.on_screen_keyboard = OnScreenKeyboard::None;
        assert!(!app.request_focused_keyboard(&ctx));
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        assert!(app.request_focused_keyboard(&ctx));
        assert!(app.cancel_keyboard_request());
        app.proceed_offline();
        app.page = Page::Library;
        assert!(!app.request_focused_keyboard(&ctx));
    }

    #[test]
    fn built_in_keyboard_returns_a_password_draft_without_submitting_it() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        let editor = app.fake_keyboard_editor(Field::Password);
        app.password = "old".into();
        app.start_builtin_keyboard(&ctx, editor);
        app.finish_keyboard(&ctx, Outcome::Apply("new pass".into()));
        assert_eq!(app.password, "new pass");
        assert!(app.login_pending.is_none());
        assert!(app.active_request.is_empty());
    }

    #[test]
    fn platform_fallback_follows_the_original_text_field_and_escape_cancels_requests() {
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        form(&mut app, &ctx, vec![], vec![]);
        let editor = app.keyboard.editor[0];
        editor.focus(&ctx);
        assert!(app.system_keyboard_target(&ctx, editor));
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("another-visible-field")));
        assert!(!app.system_keyboard_target(&ctx, editor));

        assert!(!app.request_focused_keyboard(&ctx));
        editor.focus(&ctx);
        assert!(app.request_focused_keyboard(&ctx));
        let mut input = egui::RawInput {
            focused: true,
            events: vec![
                crate::controller::navigation_event(crate::controller::Action::Back).unwrap(),
            ],
            ..Default::default()
        };
        app.clear_keyboard_events(&ctx, &mut input);
        assert!(!app.cancel_keyboard_request());
        assert!(input.events.is_empty());
        input.focused = false;
        test_frame(&ctx, input, |_| editor.focus(&ctx));
        assert!(!app.system_keyboard_target(&ctx, editor));
    }
}
