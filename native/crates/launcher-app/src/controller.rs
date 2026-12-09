use eframe::egui::{Event, Key, Modifiers};
use gilrs::{Axis, Button, EventType, Gilrs};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Accept,
    AcceptReleased,
    Back,
    Keyboard,
    Backspace,
    Previous,
    Next,
}

pub struct Controller {
    gilrs: Option<Gilrs>,
    axis: [i8; 2],
    repeat: Instant,
    pub error: Option<String>,
}

impl Controller {
    pub fn new() -> Self {
        let (gilrs, error) = match Gilrs::new() {
            Ok(g) => (Some(g), None),
            Err(_) => (None, Some("Controller input unavailable. Keyboard, mouse and Steam Input keyboard mappings still work.".into())),
        };
        Self {
            gilrs,
            error,
            axis: [0; 2],
            repeat: Instant::now(),
        }
    }

    pub fn poll(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Some(gilrs) = &mut self.gilrs {
            while let Some(event) = gilrs.next_event() {
                match event.event {
                    EventType::ButtonPressed(button, _) => {
                        if let Some(action) = button_action(button) {
                            actions.push(action);
                        }
                    }
                    EventType::ButtonRepeated(button, _) => {
                        if let Some(action @ (Action::Up | Action::Down | Action::Left | Action::Right | Action::Backspace)) = button_action(button) {
                            actions.push(action);
                        }
                    }
                    EventType::ButtonReleased(Button::South, _) | EventType::Disconnected => {
                        actions.push(Action::AcceptReleased);
                        if matches!(event.event, EventType::Disconnected) {
                            self.axis = [0; 2];
                        }
                    }
                    EventType::AxisChanged(axis, value, _) => {
                        let index = match axis {
                            Axis::LeftStickX => 0,
                            Axis::LeftStickY => 1,
                            _ => continue,
                        };
                        let direction = if value > 0.65 {
                            1
                        } else if value < -0.65 {
                            -1
                        } else {
                            0
                        };
                        if self.axis[index] != direction {
                            self.axis[index] = direction;
                            self.repeat = Instant::now() - Duration::from_millis(200);
                        }
                    }
                    _ => {}
                }
            }
        }
        if self.repeat.elapsed() >= Duration::from_millis(200) {
            match self.axis {
                [_, 1] => actions.push(Action::Up),
                [_, -1] => actions.push(Action::Down),
                [1, _] => actions.push(Action::Right),
                [-1, _] => actions.push(Action::Left),
                _ => {}
            }
            self.repeat = Instant::now();
        }
        actions
    }
    pub fn reset(&mut self) {
        self.axis = [0; 2];
        self.repeat = Instant::now();
    }
}

fn button_action(button: Button) -> Option<Action> {
    Some(match button {
        Button::DPadUp => Action::Up,
        Button::DPadDown => Action::Down,
        Button::DPadLeft => Action::Left,
        Button::DPadRight => Action::Right,
        Button::South => Action::Accept,
        Button::East => Action::Back,
        Button::West => Action::Keyboard,
        Button::North => Action::Backspace,
        Button::LeftTrigger => Action::Previous,
        Button::RightTrigger => Action::Next,
        _ => return None,
    })
}

pub fn navigation_event(action: Action) -> Option<Event> {
    let (key, shift) = match action {
        Action::Up | Action::Left => (Key::Tab, true),
        Action::Down | Action::Right => (Key::Tab, false),
        Action::Accept => (Key::Enter, false),
        Action::Back => (Key::Escape, false),
        _ => return None,
    };
    Some(Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controller_buttons_map_to_keyboard_navigation_and_back() {
        assert_eq!(button_action(Button::South), Some(Action::Accept));
        assert_eq!(button_action(Button::East), Some(Action::Back));
        assert!(matches!(
            navigation_event(Action::Up),
            Some(Event::Key {
                key: Key::Tab,
                modifiers: Modifiers { shift: true, .. },
                ..
            })
        ));
        assert!(matches!(
            navigation_event(Action::Accept),
            Some(Event::Key {
                key: Key::Enter,
                ..
            })
        ));
    }
}
