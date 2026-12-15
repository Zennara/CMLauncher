use crate::{
    app::prompts::Glyph,
    controller::{Action, Family},
};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    Color32, RichText,
};
use std::time::{Duration, Instant};

const LETTERS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm,.?"];
const SYMBOLS: [[&str; 3]; 2] = [
    ["1234567890", "!@#$%^&*(", ")-_=+[]{}:"],
    ["1234567890", ";:\"'<>,./", "`~\\|€£¥§+?"],
];
const DIGITS: &str = "1234567890";
const DOUBLE_TAP: Duration = Duration::from_millis(300);
const HOLD_DELAY: Duration = Duration::from_millis(450);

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
            Self::Caps | Self::Backspace | Self::Shift | Self::Enter => 1.5,
            Self::Symbols => 1.75,
            Self::Space => 7.,
            Self::Left | Self::Right => 1.375,
            Self::Character(..) => 1.,
        }
    }

    fn label(self, symbols: bool, pad: bool) -> String {
        match self {
            Self::Character(c, _) => return c.to_string(),
            Self::Caps if pad => "Caps",
            Self::Caps => "Caps Lock",
            Self::Shift => "Shift",
            Self::Symbols if symbols => "ABC",
            Self::Symbols => "?123",
            Self::Backspace if pad => "Erase",
            Self::Backspace => "Backspace",
            Self::Enter => "Enter",
            Self::Space => "Space",
            Self::Left => "<",
            Self::Right => ">",
        }
        .into()
    }

    fn glyph(self, caps: bool) -> Option<Glyph> {
        Some(match self {
            Self::Caps => Glyph::Stick,
            Self::Shift if !caps => Glyph::Stick,
            Self::Symbols => Glyph::Symbols,
            Self::Backspace => Glyph::West,
            Self::Enter => Glyph::Start,
            Self::Space => Glyph::North,
            Self::Left => Glyph::Left,
            Self::Right => Glyph::Right,
            _ => return None,
        })
    }

    // Match Redux's long-press ordering, including the top row's number first.
    fn alternatives(self) -> Vec<char> {
        let Self::Character(ch, digit) = self else {
            return vec![];
        };
        let accents = match ch {
            'a' => "áàâäãåæ",
            'A' => "ÁÀÂÄÃÅÆ",
            'c' => "ç",
            'C' => "Ç",
            'd' => "ð",
            'D' => "Ð",
            'e' => "éèêë",
            'E' => "ÉÈÊË",
            'i' => "íìîï",
            'I' => "ÍÌÎÏ",
            'n' => "ñ",
            'N' => "Ñ",
            'o' => "óòôöõø",
            'O' => "ÓÒÔÖÕØ",
            's' => "ß",
            'T' => "Þ",
            'u' => "úùûü",
            'U' => "ÚÙÛÜ",
            'Y' => "Ý",
            _ => "",
        };
        if digit.is_none() && accents.is_empty() {
            return vec![];
        }
        std::iter::once(digit.unwrap_or(ch))
            .chain(accents.chars())
            .collect()
    }
}

struct HeldKey {
    key: Key,
    choices: Vec<char>,
    choice: usize,
    started: Instant,
    pointer: bool,
}

impl HeldKey {
    fn begin(key: Key, pointer: bool) -> Option<Self> {
        let choices = key.alternatives();
        (!choices.is_empty()).then(|| Self {
            key,
            choices,
            choice: 0,
            started: Instant::now(),
            pointer,
        })
    }

    fn value(&self) -> Key {
        if self.started.elapsed() < HOLD_DELAY {
            self.key
        } else {
            Key::Character(self.choices[self.choice], None)
        }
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
    held_key: Option<HeldKey>,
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
            held_key: None,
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
        if action == Action::Back {
            return Some(Outcome::Cancel);
        }
        if action == Action::Disconnected {
            self.focus_lost();
            return None;
        }
        if let Some(mut held) = self.held_key.take() {
            if !held.pointer {
                if matches!(
                    action,
                    Action::Up | Action::Down | Action::Left | Action::Right
                ) {
                    if held.started.elapsed() >= HOLD_DELAY {
                        match action {
                            Action::Left => held.choice = held.choice.saturating_sub(1),
                            Action::Right => {
                                held.choice = (held.choice + 1).min(held.choices.len() - 1)
                            }
                            _ => {}
                        }
                    }
                    self.held_key = Some(held);
                    return None;
                }
                if action == Action::AcceptReleased {
                    self.apply_key(held.value());
                }
            }
        }
        if let Action::RightStick(device, when) = action {
            self.stick_shift(device, when);
            return None;
        }
        let rows = self.rows();
        match action {
            Action::Start => return self.apply_key(Key::Enter),
            Action::Accept if self.eye_selected => self.controller_reveal = true,
            Action::Accept => {
                let key = rows[self.row][self.column];
                self.held_key = HeldKey::begin(key, false);
                if self.held_key.is_none() {
                    return self.apply_key(key);
                }
            }
            Action::AcceptReleased => self.controller_reveal = false,
            Action::Backspace => return self.apply_key(Key::Backspace),
            Action::North => return self.apply_key(Key::Space),
            Action::Previous => return self.apply_key(Key::Left),
            Action::Next => return self.apply_key(Key::Right),
            Action::SidebarUp => return self.apply_key(Key::Symbols),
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
        self.held_key = None;
        self.rs_tap = None;
    }

    pub fn request_submit(&mut self) {
        self.submit_requested = true;
    }

    fn apply_key(&mut self, key: Key) -> Option<Outcome> {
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

    fn show_choices(&mut self, ui: &egui::Ui, key_rect: egui::Rect) -> Option<Key> {
        let held = self.held_key.as_mut()?;
        let held_for = held.started.elapsed();
        let released = held.pointer && !ui.input(|i| i.pointer.primary_down());
        if held_for < HOLD_DELAY {
            ui.ctx().request_repaint_after(HOLD_DELAY - held_for);
            if released {
                self.held_key = None;
            }
            return None;
        }
        let cell = key_rect.width().min(48.);
        let width = cell * held.choices.len() as f32;
        let left = (key_rect.center().x - width / 2.).clamp(
            ui.min_rect().left(),
            (ui.min_rect().right() - width).max(ui.min_rect().left()),
        );
        let top = if self.row == 0 {
            key_rect.bottom() + 4.
        } else {
            key_rect.top() - cell - 4.
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let strip = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, cell));
        let over_strip = pointer.is_some_and(|p| strip.contains(p));
        if held.pointer {
            held.choice = pointer.filter(|_| over_strip).map_or(0, |p| {
                (((p.x - left) / cell) as usize).min(held.choices.len() - 1)
            });
        }
        let p = ui.painter();
        p.rect_filled(strip.expand(3.), 2., Color32::from_gray(20));
        for (i, ch) in held.choices.iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(left + i as f32 * cell, top),
                egui::Vec2::splat(cell),
            );
            p.rect_filled(
                rect.shrink(1.),
                2.,
                if i == held.choice {
                    Color32::from_rgb(183, 28, 28)
                } else {
                    Color32::from_gray(70)
                },
            );
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                ch,
                egui::FontId::proportional(17.),
                Color32::WHITE,
            );
        }
        if released {
            let held = self.held_key.take()?;
            return (over_strip || pointer.is_some_and(|p| key_rect.contains(p)))
                .then(|| held.value());
        }
        None
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        field_name: &str,
        family: Option<Family>,
    ) -> Option<Outcome> {
        let rows = self.rows();
        let mut chosen = None;
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.held_key = None;
            self.controller_reveal = false;
        }
        let result = egui::Modal::new(egui::Id::unique("built-in-keyboard")).show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 48.).clamp(1., 680.);
            let height = ((ctx.content_rect().height() - 120.) / 5.).clamp(25., 48.);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 4.;
            ui.horizontal(|ui| {
                ui.strong(field_name);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = if let Some(family) = family {
                        let r = ui.add_sized([32., 26.], egui::Button::new(""));
                        Glyph::Back.paint(ui.painter(), r.rect.center(), family);
                        r
                    } else {
                        ui.small_button("×")
                    };
                    if close.on_hover_text("Cancel").clicked() {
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
                self.held_key = None;
            }
            if let Some(selection) = editor.cursor_range {
                self.selection = selection;
            }
            if self.first_frame {
                editor.response.request_focus();
                self.first_frame = false;
            }
            self.selection_changed = false;
            let mut held_rect = None;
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
                        let label = key.label(self.symbols, family.is_some());
                        let glyph = family.zip(key.glyph(self.caps));
                        let text = if glyph.is_some() { "" } else { &label };
                        let button =
                            egui::Button::new(RichText::new(text).color(Color32::WHITE).size(
                                if matches!(key, Key::Character(..)) {
                                    16.
                                } else {
                                    13.
                                },
                            ))
                            .truncate()
                            .corner_radius(2.)
                            .fill(if matches!(key, Key::Enter) {
                                Color32::from_rgb(183, 28, 28)
                            } else if selected || toggled {
                                Color32::from_gray(103)
                            } else {
                                Color32::from_gray(62)
                            });
                        let response = ui.add_sized([columns * key.width(), height], button);
                        if let Some((family, icon)) = glyph {
                            icon.label(ui, response.rect, family, &label, Color32::WHITE);
                        }
                        if selected || response.hovered() {
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(
                                    response.rect.left_top(),
                                    egui::vec2(response.rect.width(), 2.),
                                ),
                                0.,
                                Color32::WHITE,
                            );
                        }
                        if toggled {
                            let rect = response.rect.shrink(3.);
                            ui.painter().line_segment(
                                [rect.left_bottom(), rect.right_bottom()],
                                egui::Stroke::new(2., Color32::WHITE),
                            );
                        }
                        let hint = match key {
                            Key::Character(_, Some(digit)) => Some(digit.to_string()),
                            Key::Caps if family.is_some() && !self.caps => Some("x2".into()),
                            _ => None,
                        };
                        if let Some(hint) = hint {
                            ui.painter().text(
                                response.rect.left_top() + egui::vec2(4., 1.),
                                egui::Align2::LEFT_TOP,
                                hint,
                                egui::FontId::proportional(9.),
                                Color32::from_gray(174),
                            );
                        }
                        if response.is_pointer_button_down_on() && self.held_key.is_none() {
                            self.held_key = HeldKey::begin(key, true);
                            self.eye_selected = false;
                            (self.row, self.column) = (row, column);
                        }
                        if self.held_key.is_some() && (self.row, self.column) == (row, column) {
                            held_rect = Some(response.rect);
                        }
                        if response.clicked() {
                            self.eye_selected = false;
                            self.controller_reveal = false;
                            (self.row, self.column) = (row, column);
                            chosen = Some(key);
                        }
                    }
                });
            }
            if let Some(rect) = held_rect {
                if let Some(key) = self.show_choices(ui, rect) {
                    chosen = Some(key);
                }
            }
        });
        if result.should_close() {
            Some(Outcome::Cancel)
        } else if self.submit_requested {
            self.apply_key(Key::Enter)
        } else {
            chosen.and_then(|key| self.apply_key(key))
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
            egui::WidgetInfo::labeled(egui::Role::Button, eye.enabled(), "Hold to show password")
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
        keyboard.action(Action::AcceptReleased);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
        assert_eq!(keyboard.draft, "Qq");
        let now = Duration::from_millis(50);
        keyboard.action(Action::RightStick(1, now));
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.action(Action::RightStick(1, now + DOUBLE_TAP));
        assert!(!keyboard.shift && keyboard.caps);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
        keyboard.action(Action::RightStick(1, Duration::from_secs(1)));
        assert!(!keyboard.shift && !keyboard.caps);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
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
        keyboard.action(Action::North);
        keyboard.stick_shift(1, now);
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.action(Action::North);
        assert!(!keyboard.shift && !keyboard.caps);
        keyboard.stick_shift(1, now);
        assert!(keyboard.shift && !keyboard.caps);
        keyboard.stick_shift(2, now);
        assert!(!keyboard.caps);
    }

    #[test]
    fn caps_shift_and_selection_edit_the_draft_without_submitting_a_form() {
        let mut keyboard = Keyboard::new("éx".into(), false);
        keyboard.apply_key(Key::Caps);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
        keyboard.apply_key(Key::Shift);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
        keyboard.action(Action::Accept);
        keyboard.action(Action::AcceptReleased);
        assert_eq!(keyboard.draft, "éxQqQ");
        keyboard.apply_key(Key::Left);
        keyboard.action(Action::Backspace);
        assert!(
            matches!(keyboard.apply_key(Key::Enter), Some(Outcome::Apply(text)) if text == "éxQQ")
        );
    }

    #[test]
    fn keyboard_shortcuts_edit_the_draft_and_start_only_applies_it() {
        let mut kb = Keyboard::new("abcd".into(), false);
        for action in [
            Action::Previous,
            Action::Previous,
            Action::Backspace,
            Action::North,
            Action::Next,
            Action::SidebarUp,
            Action::Accept,
            Action::AcceptReleased,
        ] {
            assert!(kb.action(action).is_none());
        }
        assert!(matches!(kb.action(Action::Start),Some(Outcome::Apply(s)) if s=="a c1d"));
    }

    #[test]
    fn shortcuts_and_disconnect_discard_a_held_letter() {
        for action in [Action::Backspace, Action::Disconnected, Action::North] {
            let mut kb = Keyboard::new("abc".into(), false);
            kb.action(Action::Accept);
            kb.action(action);
            kb.action(Action::AcceptReleased);
            assert_eq!(
                kb.draft,
                match action {
                    Action::Backspace => "ab",
                    Action::North => "abc ",
                    _ => "abc",
                }
            );
        }
    }

    #[test]
    fn holding_a_gives_the_digit_then_accents_and_focus_loss_cancels() {
        let mut kb = Keyboard::new(String::new(), false);
        kb.column = 2;
        for steps in [0, 1, 2] {
            kb.action(Action::Accept);
            kb.held_key.as_mut().unwrap().started -= HOLD_DELAY;
            for _ in 0..steps {
                kb.action(Action::Right);
            }
            kb.action(Action::AcceptReleased);
        }
        assert_eq!(kb.draft, "3éè");
        kb.action(Action::Accept);
        kb.focus_lost();
        kb.action(Action::AcceptReleased);
        assert_eq!(kb.draft, "3éè");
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
