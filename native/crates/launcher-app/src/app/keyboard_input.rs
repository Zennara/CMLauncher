use super::{egui, Field, Launcher, OnScreenKeyboard, Page};
use crate::{
    keyboard::{self, Keyboard, Outcome},
    platform_keyboard::{self, Attempt, Pending},
};
use std::{sync::mpsc::TryRecvError, time::Duration};

#[derive(Clone, Copy)]
pub(super) struct Editor {
    field: Field,
    id: egui::Id,
    rect: egui::Rect,
    focused: bool,
}

#[derive(Default)]
pub(super) struct KeyboardInput {
    pub(super) editor: Vec<Editor>,
    request: Option<Editor>,
    pending: Option<(Editor, Pending)>,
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

    pub(super) fn remember_keyboard_editor(
        &mut self,
        field: Field,
        response: &egui::Response,
        visible: bool,
    ) {
        if response.has_focus() || response.clicked() {
            self.field = field;
        }
        if response.enabled() && visible {
            self.keyboard.editor.push(Editor {
                field,
                id: response.id,
                rect: response.rect,
                focused: response.has_focus(),
            });
        }
    }

    pub(super) fn keyboard_request_pending(&self) -> bool {
        self.keyboard.request.is_some() || self.keyboard.pending.is_some()
    }

    pub(super) fn request_keyboard(&mut self, focused_only: bool) -> bool {
        if self.settings.on_screen_keyboard == OnScreenKeyboard::None {
            return false;
        }
        if self.keyboard_request_pending() {
            return true;
        }
        let mut candidates = self
            .keyboard
            .editor
            .iter()
            .filter(|e| self.can_edit_with_keyboard(e.field));
        let focused = candidates.clone().find(|editor| editor.focused);
        let editor = if focused_only {
            focused
        } else {
            focused
                .or_else(|| candidates.clone().find(|editor| editor.field == self.field))
                .or_else(|| candidates.next())
        };
        self.keyboard.request = editor.copied();
        self.keyboard.request.is_some()
    }

    pub(super) fn cancel_keyboard_request(&mut self) -> bool {
        let requested = self.keyboard.request.take().is_some();
        let pending = self.keyboard.pending.take().is_some();
        requested || pending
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
        ctx.data_mut(|data| {
            data.remove::<egui::text_edit::TextEditState>(egui::Id::unique(keyboard::DRAFT_ID))
        });
        if self.can_edit_with_keyboard(editor.field)
            && self
                .keyboard
                .editor
                .iter()
                .any(|visible| visible.id == editor.id)
        {
            if let Outcome::Apply(text) = outcome {
                if let Some(value) = self.keyboard_value(editor.field) {
                    *value = text;
                }
            }
            ctx.memory_mut(|memory| memory.request_focus(editor.id));
        }
    }

    fn pending_keyboard_target(&self, ctx: &egui::Context, editor: Editor) -> bool {
        self.settings.on_screen_keyboard == OnScreenKeyboard::System
            && self.can_edit_with_keyboard(editor.field)
            && ctx.memory(|memory| memory.has_focus(editor.id))
            && self
                .keyboard
                .editor
                .iter()
                .any(|visible| visible.id == editor.id)
    }

    pub(super) fn show_keyboard(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if let Some((editor, pending)) = self.keyboard.pending.take() {
            if self.pending_keyboard_target(ctx, editor) {
                match pending.try_recv() {
                    Ok(true) => {}
                    Ok(false) | Err(TryRecvError::Disconnected) => {
                        self.start_builtin_keyboard(ctx, editor)
                    }
                    Err(TryRecvError::Empty) => {
                        self.keyboard.pending = Some((editor, pending));
                        ctx.request_repaint_after(Duration::from_millis(50));
                    }
                }
            }
        }
        if let Some(requested) = self.keyboard.request.take() {
            let editor = self
                .keyboard
                .editor
                .iter()
                .copied()
                .find(|e| e.id == requested.id);
            if let Some(editor) = editor.filter(|e| self.can_edit_with_keyboard(e.field)) {
                ctx.memory_mut(|memory| memory.request_focus(editor.id));
                match self.settings.on_screen_keyboard {
                    OnScreenKeyboard::System => {
                        let scale = ctx.pixels_per_point();
                        let rect = [
                            editor.rect.min.x,
                            editor.rect.min.y,
                            editor.rect.width(),
                            editor.rect.height(),
                        ]
                        .map(|value| (value * scale).round() as i32);
                        match platform_keyboard::show(
                            frame,
                            Some(rect),
                            editor.field == Field::Password,
                        ) {
                            Attempt::Shown => {}
                            Attempt::Unavailable => self.start_builtin_keyboard(ctx, editor),
                            Attempt::Pending(pending) => {
                                self.keyboard.pending = Some((editor, pending));
                                ctx.request_repaint_after(Duration::from_millis(50));
                            }
                        }
                    }
                    OnScreenKeyboard::BuiltIn => self.start_builtin_keyboard(ctx, editor),
                    OnScreenKeyboard::None => {}
                }
            }
        }
        let valid = self.keyboard.builtin.as_ref().is_none_or(|(editor, _)| {
            self.can_edit_with_keyboard(editor.field)
                && self
                    .keyboard
                    .editor
                    .iter()
                    .any(|visible| visible.id == editor.id)
        });
        if !valid {
            self.finish_keyboard(ctx, Outcome::Cancel);
        }
        if let Some((editor, keyboard)) = &mut self.keyboard.builtin {
            if let Some(outcome) = keyboard.show(ctx, editor.field.label()) {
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
        } else if self.keyboard.request.is_some() || self.keyboard.pending.is_some() {
            let mut escape = false;
            input.events.retain(|event| {
                if matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        ..
                    }
                ) {
                    escape = true;
                    false
                } else {
                    true
                }
            });
            if escape {
                self.cancel_keyboard_request();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn fake_keyboard_editor(&mut self, field: Field) -> Editor {
        let editor = Editor {
            field,
            id: egui::Id::unique("keyboard-test-field"),
            rect: egui::Rect::ZERO,
            focused: true,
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

    #[test]
    fn none_suppresses_keyboard_requests_and_previous_pages_cannot_edit_stale_fields() {
        let mut app = super::super::tests::app();
        app.fake_keyboard_editor(Field::Password);
        app.settings.on_screen_keyboard = OnScreenKeyboard::None;
        assert!(!app.request_keyboard(false));
        app.settings.on_screen_keyboard = OnScreenKeyboard::BuiltIn;
        assert!(app.request_keyboard(true));
        assert!(app.cancel_keyboard_request());
        app.proceed_offline();
        app.page = Page::Library;
        assert!(!app.request_keyboard(false));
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
        let editor = app.fake_keyboard_editor(Field::Username);
        ctx.memory_mut(|memory| memory.request_focus(editor.id));
        assert!(app.pending_keyboard_target(&ctx, editor));
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("another-visible-field")));
        assert!(!app.pending_keyboard_target(&ctx, editor));

        assert!(app.request_keyboard(false));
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
    }
}
