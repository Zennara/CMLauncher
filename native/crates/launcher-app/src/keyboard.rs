use crate::controller::{Action, Family};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    Color32, RichText,
};
use std::time::Duration;

const LETTERS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm,.?"];
const SYMBOLS: [[&str; 3]; 2] = [
    ["1234567890", "!@#$%^&*(", ")-_=+[]{}:"],
    ["1234567890", ";:\"'<>,./", "`~\\|€£¥§+?"],
];
const DIGITS: &str = "1234567890";
const DOUBLE_TAP: Duration = Duration::from_millis(300);

#[derive(Clone, Copy)]
enum Key {
    Character(char, Option<char>),
    Caps,
    Shift,
    Symbols,
    Backspace,
    Enter,
    Space,
    Left,
    Right,
}

impl Key {
    fn width(self) -> f32 {
        match self {
            Self::Caps | Self::Backspace => 1.8,
            Self::Shift | Self::Enter => 1.5,
            Self::Symbols => 1.75,
            Self::Space => 7.,
            Self::Left | Self::Right => 1.375,
            Self::Character(..) => 1.,
        }
    }

    fn label(self, symbols: bool, caps: bool, family: Option<Family>) -> String {
        if let Some(family) = family {
            let stick = if family == Family::PlayStation {
                "R3"
            } else {
                "RS"
            };
            match self {
                Self::Caps if caps => return format!("{stick} Caps"),
                Self::Caps => return format!("{stick} x2 Caps"),
                Self::Shift if !caps => return format!("{stick} Shift"),
                _ => {}
            }
        }
        match self {
            Self::Character(c, _) => return c.to_string(),
            Self::Caps => "Caps Lock",
            Self::Shift => "Shift",
            Self::Symbols if symbols => "ABC",
            Self::Symbols => "?123",
            Self::Backspace => "Backspace",
            Self::Enter => "Enter",
            Self::Space => "Space",
            Self::Left => "<",
            Self::Right => ">",
        }
        .into()
    }
}

pub(super) enum Outcome {
    Apply(String),
    Cancel,
}

pub(super) struct Keyboard {
    draft: String,
    selection: CCursorRange,
    row: usize,
    column: usize,
    caps: bool,
    shift: bool,
    rs_tap: Option<(u32, Duration)>,
    symbols: bool,
    secret: bool,
    eye_selected: bool,
    controller_reveal: bool,
    selection_changed: bool,
    first_frame: bool,
    submit_requested: bool,
}

pub(super) const DRAFT_ID: &str = "built-in-keyboard-draft";

impl Keyboard {
    pub fn new(draft: String, secret: bool) -> Self {
        let selection = CCursorRange::one(CCursor::new(draft.chars().count()));
        Self {
            draft,
            selection,
            row: 0,
            column: 0,
            caps: false,
            shift: false,
            rs_tap: None,
            symbols: false,
            secret,
            eye_selected: false,
            controller_reveal: false,
            selection_changed: true,
            first_frame: true,
            submit_requested: false,
        }
    }

    fn stick_shift(&mut self, device: u32, now: Duration) {
        let gap = self
            .rs_tap
            .take()
            .filter(|(id, _)| *id == device)
            .and_then(|(_, first)| now.checked_sub(first));
        if self.caps {
            self.caps = false;
            self.shift = false;
        } else if gap.is_some_and(|elapsed| elapsed <= DOUBLE_TAP) {
            self.shift = false;
            self.caps = true;
        } else {
            // Shift must work immediately, even if the next key is typed very quickly.
            self.shift = !self.shift;
            self.rs_tap = Some((device, now));
        }
    }

    fn rows(&self) -> [Vec<Key>; 4] {
        let layout = if self.symbols {
            SYMBOLS[usize::from(self.shift)]
        } else {
            LETTERS
        };
        let mut rows: [Vec<Key>; 4] = std::array::from_fn(|row| {
            if row == 3 {
                return vec![Key::Symbols, Key::Space, Key::Left, Key::Right];
            }
            layout[row]
                .chars()
                .enumerate()
                .map(|(column, value)| {
                    let letter = if self.caps != self.shift {
                        value.to_ascii_uppercase()
                    } else {
                        value
                    };
                    let digit =
                        (row == 0 && !self.symbols).then(|| DIGITS.as_bytes()[column] as char);
                    Key::Character(letter, digit)
                })
                .collect()
        });
        rows[0].push(Key::Backspace);
        rows[1].insert(0, Key::Caps);
        rows[1].push(Key::Enter);
        rows[2].insert(0, Key::Shift);
        rows
    }

    fn center(row: &[Key], column: usize) -> f32 {
        let total: f32 = row.iter().map(|key| key.width()).sum();
        let left: f32 = row[..column].iter().map(|key| key.width()).sum();
        (left + row[column].width() * 0.5) / total
    }

    pub fn action(&mut self, action: Action) -> Option<Outcome> {
        if let Action::RightStick(device, when) = action {
            self.stick_shift(device, when);
            return None;
        }
        let rows = self.rows();
        match action {
            Action::Back => return Some(Outcome::Cancel),
            Action::Accept if self.eye_selected => self.controller_reveal = true,
            Action::Accept => return self.apply_key(rows[self.row][self.column], false),
            Action::AcceptReleased => self.controller_reveal = false,
            Action::Backspace => return self.apply_key(Key::Backspace, false),
            Action::Previous => return self.apply_key(Key::Space, false),
            Action::Next => return self.apply_key(Key::Shift, false),
            Action::Down if self.eye_selected => {
                self.eye_selected = false;
                self.controller_reveal = false;
            }
            Action::Up if self.secret && self.row == 0 => self.eye_selected = true,
            Action::Left | Action::Right if !self.eye_selected => {
                let count = rows[self.row].len();
                let delta = if action == Action::Left { count - 1 } else { 1 };
                self.column = (self.column + delta) % count;
            }
            Action::Up | Action::Down if !self.eye_selected => {
                let source = Self::center(&rows[self.row], self.column);
                self.row = (self.row + if action == Action::Up { 3 } else { 1 }) % 4;
                self.column = (0..rows[self.row].len())
                    .min_by(|&a, &b| {
                        let distance =
                            |column| (Self::center(&rows[self.row], column) - source).abs();
                        distance(a).total_cmp(&distance(b))
                    })
                    .unwrap_or(0);
            }
            _ => {}
        }
        None
    }

    pub fn focus_lost(&mut self) {
        self.controller_reveal = false;
        self.rs_tap = None;
    }

    pub fn request_submit(&mut self) {
        self.submit_requested = true;
    }

    fn apply_key(&mut self, key: Key, use_digit: bool) -> Option<Outcome> {
        self.rs_tap = None;
        let [start, end] = self.selection.sorted_cursors().map(|cursor| cursor.index.0);
        let length = self.draft.chars().count();
        let (start, end) = (start.min(length), end.min(length));
        let next = match key {
            Key::Caps => {
                self.caps = !self.caps;
                return None;
            }
            Key::Shift => {
                self.shift = !self.shift;
                return None;
            }
            Key::Symbols => {
                self.symbols = !self.symbols;
                self.shift = false;
                return None;
            }
            Key::Enter => return Some(Outcome::Apply(std::mem::take(&mut self.draft))),
            Key::Backspace => {
                let first = if start == end {
                    start.saturating_sub(1)
                } else {
                    start
                };
                self.replace(first, end, None);
                first
            }
            Key::Left => {
                if start == end {
                    start.saturating_sub(1)
                } else {
                    start
                }
            }
            Key::Right => {
                if start == end {
                    (end + 1).min(length)
                } else {
                    end
                }
            }
            Key::Space | Key::Character(..) => {
                let value = match key {
                    Key::Character(c, digit) if use_digit => digit.unwrap_or(c),
                    Key::Character(c, _) => c,
                    _ => ' ',
                };
                self.replace(start, end, Some(value));
                self.shift = false;
                start + 1
            }
        };
        self.selection = CCursorRange::one(CCursor::new(next));
        self.selection_changed = true;
        None
    }

    fn replace(&mut self, start: usize, end: usize, new: Option<char>) {
        let byte = |index| {
            self.draft
                .char_indices()
                .nth(index)
                .map_or(self.draft.len(), |(n, _)| n)
        };
        let range = byte(start)..byte(end);
        let mut buf = [0; 4];
        self.draft
            .replace_range(range, new.map_or("", |c| c.encode_utf8(&mut buf)));
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        field_name: &str,
        family: Option<Family>,
    ) -> Option<Outcome> {
        let rows = self.rows();
        let mut chosen = None;
        let result = egui::Modal::new(egui::Id::unique("built-in-keyboard")).show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 48.).clamp(1., 568.);
            let height = ((ctx.content_rect().height() - 120.) / 5.).clamp(22., 40.);
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(field_name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").on_hover_text("Cancel").clicked() {
                        ui.close();
                    }
                });
            });
            ui.separator();
            let id = egui::Id::unique(DRAFT_ID);
            if self.selection_changed {
                let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                state.cursor.set_char_range(Some(self.selection));
                state.store(ctx, id);
            }
            let editor = if self.secret {
                password_edit(
                    ui,
                    &mut self.draft,
                    id,
                    self.eye_selected,
                    self.controller_reveal,
                )
                .0
            } else {
                egui::TextEdit::singleline(&mut self.draft)
                    .id(id)
                    .desired_width(width)
                    .show(ui)
            };
            if editor.response.changed() {
                self.rs_tap = None;
                self.shift = false;
            }
            if let Some(selection) = editor.cursor_range {
                self.selection = selection;
            }
            if self.first_frame {
                editor.response.request_focus();
                self.first_frame = false;
            }
            self.selection_changed = false;
            for (row, keys) in rows.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    ui.spacing_mut().button_padding.x = 4.;
                    let weight: f32 = keys.iter().map(|key| key.width()).sum();
                    let columns = (width - 4. * (keys.len() - 1) as f32).max(1.) / weight;
                    for (column, &key) in keys.iter().enumerate() {
                        let selected =
                            !self.eye_selected && (self.row, self.column) == (row, column);
                        let toggled = matches!(key, Key::Caps) && self.caps
                            || matches!(key, Key::Shift) && self.shift;
                        let mut button = egui::Button::new(
                            RichText::new(key.label(self.symbols, self.caps, family)).size(13.),
                        )
                        .truncate()
                        .selected(selected || toggled);
                        if matches!(key, Key::Enter) {
                            button = button.fill(Color32::from_rgb(183, 28, 28));
                        }
                        let response = ui.add_sized([columns * key.width(), height], button);
                        if toggled {
                            let rect = response.rect.shrink(3.);
                            ui.painter().line_segment(
                                [rect.left_bottom(), rect.right_bottom()],
                                egui::Stroke::new(2., Color32::WHITE),
                            );
                        }
                        if let Key::Character(_, Some(digit)) = key {
                            ui.painter().text(
                                response.rect.left_top() + egui::vec2(4., 1.),
                                egui::Align2::LEFT_TOP,
                                digit,
                                egui::FontId::proportional(9.),
                                Color32::from_gray(174),
                            );
                        }
                        if response.clicked() || response.long_touched() {
                            self.eye_selected = false;
                            self.controller_reveal = false;
                            (self.row, self.column) = (row, column);
                            chosen = Some((key, response.long_touched()));
                        }
                    }
                });
            }
        });
        if result.should_close() {
            Some(Outcome::Cancel)
        } else if self.submit_requested {
            self.apply_key(Key::Enter, false)
        } else {
            chosen.and_then(|(key, use_digit)| self.apply_key(key, use_digit))
        }
    }
}

pub(super) fn password_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    id: egui::Id,
    eye_selected: bool,
    controller_held: bool,
) -> (egui::text_edit::TextEditOutput, egui::Response) {
    let eye_width = 34.;
    let width = (ui.available_width() - eye_width).max(1.);
    let row_size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row_size, layout, |ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let eye = ui
            .add_sized(
                [eye_width, ui.spacing().interact_size.y],
                egui::Button::new("").selected(eye_selected),
            )
            .on_hover_text("Hold to show password");
        eye.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                eye.enabled(),
                "Hold to show password",
            )
        });
        let focused = eye.has_focus();
        let held =
            eye.is_pointer_button_down_on() || ((focused || eye_selected) && controller_held);
        let reveal = ui.input(|i| {
            i.focused
                && (held
                    || (focused && (i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter))))
        });
        let center = eye.rect.center();
        let color = ui.visuals().text_color();
        let line = egui::Stroke::new(1.2_f32, color);
        let outline = [
            center + egui::vec2(-7., 0.),
            center + egui::vec2(-4., -3.),
            center + egui::vec2(0., -4.),
            center + egui::vec2(4., -3.),
            center + egui::vec2(7., 0.),
            center + egui::vec2(4., 3.),
            center + egui::vec2(0., 4.),
            center + egui::vec2(-4., 3.),
        ];
        ui.painter()
            .add(egui::Shape::closed_line(outline.to_vec(), line));
        ui.painter().circle_filled(center, 1.8, color);
        if reveal {
            ui.painter().line_segment(
                [center + egui::vec2(-6., 5.), center + egui::vec2(6., -5.)],
                line,
            );
        }
        (
            egui::TextEdit::singleline(text)
                .id(id)
                .password(!reveal)
                .desired_width(width)
                .show(ui),
            eye,
        )
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_shift_types_once_and_caps_lock_lasts_until_the_next_click() {
        let mut keyboard = Keyboard::new(String::new(), false);
        keyboard.action(Action::RightStick(1, Duration::ZERO));
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.action(Action::Accept);
        keyboard.action(Action::Accept);
        assert_eq!(keyboard.draft, "Qq");
        let now = Duration::from_millis(50);
        keyboard.action(Action::RightStick(1, now));
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.action(Action::RightStick(1, now + DOUBLE_TAP));
        assert!(!keyboard.shift && keyboard.caps);
        keyboard.action(Action::Accept);
        keyboard.action(Action::Accept);
        keyboard.action(Action::RightStick(1, Duration::from_secs(1)));
        assert!(!keyboard.shift && !keyboard.caps);
        keyboard.action(Action::Accept);
        assert_eq!(keyboard.draft, "QqQQq");
    }

    #[test]
    fn separate_clicks_and_intervening_actions_do_not_lock_caps() {
        let mut keyboard = Keyboard::new(String::new(), true);
        keyboard.action(Action::RightStick(1, Duration::ZERO));
        keyboard.action(Action::RightStick(1, DOUBLE_TAP + Duration::from_millis(1)));
        let now = Duration::from_secs(1);
        assert!(!keyboard.caps && !keyboard.shift);
        keyboard.focus_lost();
        keyboard.stick_shift(1, now);
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.action(Action::Previous);
        keyboard.stick_shift(1, now);
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.action(Action::Next);
        assert!(!keyboard.shift && !keyboard.caps);
        keyboard.stick_shift(1, now);
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.stick_shift(2, now);
        assert!(!keyboard.caps);
    }

    #[test]
    fn caps_shift_and_selection_edit_the_draft_without_submitting_a_form() {
        let mut keyboard = Keyboard::new("éx".into(), false);
        keyboard.apply_key(Key::Caps, false);
        keyboard.action(Action::Accept);
        keyboard.action(Action::Next);
        keyboard.action(Action::Accept);
        keyboard.action(Action::Accept);
        assert_eq!(keyboard.draft, "éxQqQ");
        keyboard.apply_key(Key::Left, false);
        keyboard.action(Action::Backspace);
        assert!(
            matches!(keyboard.apply_key(Key::Enter, false), Some(Outcome::Apply(text)) if text == "éxQQ")
        );
    }

    #[test]
    fn held_controller_reveal_closes_on_release_and_focus_loss() {
        let mut keyboard = Keyboard::new("example".into(), true);
        keyboard.action(Action::Up);
        keyboard.action(Action::Accept);
        assert!(keyboard.controller_reveal);
        keyboard.action(Action::AcceptReleased);
        assert!(!keyboard.controller_reveal);
        keyboard.action(Action::Accept);
        keyboard.focus_lost();
        assert!(!keyboard.controller_reveal);
        assert!(matches!(
            keyboard.action(Action::Back),
            Some(Outcome::Cancel)
        ));
    }
}
