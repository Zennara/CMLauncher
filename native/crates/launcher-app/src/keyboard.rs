use crate::controller::Action;
use eframe::egui;

const KEYS: &str = "1234567890qwertyuiopasdfghjkl;zxcvbnm,./@_-:+=!?()[]{}\\|\"'<>#$%^&*~`";
#[derive(Default)]
pub struct Keyboard {
    pub open: bool,
    pub cursor: usize,
    pub shift: bool,
}
pub enum Edit {
    Text(String),
    Backspace,
}

impl Keyboard {
    pub fn action(&mut self, action: Action) -> Option<Edit> {
        let count = KEYS.len();
        match action {
            Action::Left => self.cursor = (self.cursor + count - 1) % count,
            Action::Right => self.cursor = (self.cursor + 1) % count,
            Action::Up => self.cursor = (self.cursor + count - 10) % count,
            Action::Down => self.cursor = (self.cursor + 10) % count,
            Action::Accept => return Some(self.key(self.cursor)),
            Action::Back | Action::Keyboard => self.open = false,
            Action::Backspace => return Some(Edit::Backspace),
            Action::Previous => return Some(Edit::Text(" ".into())),
            Action::Next => self.shift = !self.shift,
        }
        None
    }
    fn key(&self, index: usize) -> Edit {
        let c = KEYS.as_bytes()[index] as char;
        Edit::Text(
            if self.shift {
                c.to_ascii_uppercase()
            } else {
                c
            }
            .to_string(),
        )
    }
    pub fn show(&mut self, ctx: &egui::Context, field_name: &str, preview: &str) -> Option<Edit> {
        if !self.open {
            return None;
        }
        let mut result = None;
        egui::TopBottomPanel::bottom("on-screen-keyboard").show(ctx, |ui| {
            ui.label(format!("Keyboard · {field_name}"));
            ui.label(preview);
            ui.small("D-pad / stick: move    A: type    Y: backspace    LB: space    RB: shift    B: close");
            for row in 0..KEYS.len().div_ceil(10) {
                ui.horizontal(|ui| {
                    for index in row * 10..((row + 1) * 10).min(KEYS.len()) {
                        let c = KEYS.as_bytes()[index] as char;
                        let label = if self.shift { c.to_ascii_uppercase() } else { c }.to_string();
                        let response = ui.add_sized([42., 32.], egui::Button::new(label).selected(index == self.cursor));
                        if response.clicked() { self.cursor = index; result = Some(self.key(index)); }
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.button("Shift").clicked() { self.shift = !self.shift; }
                if ui.button("Space").clicked() { result = Some(Edit::Text(" ".into())); }
                if ui.button("Backspace").clicked() { result = Some(Edit::Backspace); }
                if ui.button("Done").clicked() { self.open = false; }
            });
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controller_keyboard_wraps_and_types_without_touch_input() {
        let mut keyboard = Keyboard {
            open: true,
            ..Default::default()
        };
        keyboard.action(Action::Left);
        assert_eq!(keyboard.cursor, KEYS.len() - 1);
        keyboard.action(Action::Right);
        assert_eq!(keyboard.cursor, 0);
        assert!(matches!(keyboard.action(Action::Accept), Some(Edit::Text(s)) if s == "1"));
        assert!(matches!(
            keyboard.action(Action::Backspace),
            Some(Edit::Backspace)
        ));
        keyboard.action(Action::Back);
        assert!(!keyboard.open);
    }
}
