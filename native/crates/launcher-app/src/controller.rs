use eframe::egui::{Event, Key, Modifiers};
use sdl3_sys::everything::*;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Family {
    #[default]
    Xbox,
    PlayStation,
    Steam,
    Nintendo,
    GameCube,
}

impl Family {
    fn from_sdl(kind: SDL_GamepadType, south: SDL_GamepadButtonLabel, vendor: u16) -> Self {
        match kind {
            SDL_GAMEPAD_TYPE_PS3 | SDL_GAMEPAD_TYPE_PS4 | SDL_GAMEPAD_TYPE_PS5 => Self::PlayStation,
            SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO
            | SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_LEFT
            | SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_RIGHT
            | SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR => Self::Nintendo,
            SDL_GAMEPAD_TYPE_STEAM => Self::Steam,
            SDL_GAMEPAD_TYPE_GAMECUBE => Self::GameCube,
            _ if south == SDL_GAMEPAD_BUTTON_LABEL_CROSS || vendor == 0x054c => Self::PlayStation,
            _ if south == SDL_GAMEPAD_BUTTON_LABEL_B => Self::Nintendo,
            _ if vendor == 0x28de => Self::Steam,
            _ => Self::Xbox,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Accept,
    AcceptReleased,
    Disconnected,
    Start,
    Account,
    Back,
    West,
    North,
    // Polling may drain multiple clicks together after a slow frame.
    RightStick(u32, Duration),
    Previous,
    Next,
    SidebarUp,
    SidebarDown,
}

pub struct Controller {
    pads: Option<Gamepads>,
    pub error: Option<String>,
}

impl Controller {
    pub fn new() -> Self {
        Self {
            pads: None,
            error: None,
        }
    }

    pub fn poll(&mut self, keyboard_open: bool) -> Vec<Action> {
        // Only initialize SDL on the event-loop thread, when input is requested.
        if self.pads.is_none() && self.error.is_none() {
            self.pads = Gamepads::open();
            if self.pads.is_none() {
                self.error = Some("Controller input unavailable. Keyboard, mouse and Steam Input keyboard mappings still work.".into());
            }
        }
        self.pads
            .as_mut()
            .map_or_else(Vec::new, |pads| pads.poll(keyboard_open))
    }

    pub fn family(&self) -> Option<Family> {
        self.pads
            .as_ref()
            .and_then(Gamepads::active_pad)
            .map(|pad| pad.family)
    }

    pub fn next_erase_delay(&self) -> Option<Duration> {
        self.pads.as_ref()?.devices.iter()
            .filter_map(|pad| pad.input.next_erase)
            .min()
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    pub fn scroll_axis(&self) -> f32 {
        self.pads
            .as_ref()
            .and_then(Gamepads::active_pad)
            .map_or(0., |pad| pad.input.scroll)
    }

    pub fn reset(&mut self) {
        if let Some(pads) = &mut self.pads {
            for pad in &mut pads.devices {
                // A trigger pressed in the background must be released before
                // another axis update can switch pages after focus returns.
                pad.input = Input {
                    triggers: pad.input.triggers,
                    ..Input::default()
                };
            }
        }
    }
}

#[derive(Default)]
struct Gamepads {
    devices: Vec<Pad>,
    active: Option<SDL_JoystickID>,
}

struct Pad {
    id: SDL_JoystickID,
    handle: NonNull<SDL_Gamepad>,
    family: Family,
    input: Input,
}

impl Drop for Pad {
    fn drop(&mut self) {
        unsafe { SDL_CloseGamepad(self.handle.as_ptr()) };
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        self.devices.clear();
        unsafe { SDL_QuitSubSystem(SDL_INIT_GAMEPAD) };
    }
}

impl Gamepads {
    fn active_pad(&self) -> Option<&Pad> {
        self.devices.iter().find(|pad| Some(pad.id) == self.active)
    }

    fn open() -> Option<Self> {
        unsafe {
            SDL_SetMainReady();
            SDL_InitSubSystem(SDL_INIT_GAMEPAD).then(Self::default)
        }
    }

    fn poll(&mut self, keyboard_open: bool) -> Vec<Action> {
        let now = Instant::now();
        let mut actions = Vec::new();
        let mut keyboard_release = None;
        let mut event = SDL_Event::default();
        // The launcher sleeps between frames. Drain events so short taps still
        // arrive even if a press and release both happened during the sleep.
        while unsafe { SDL_PollEvent(&mut event) } {
            // Each union member below is read only for its matching SDL tag.
            match SDL_EventType(unsafe { event.r#type }) {
                SDL_EVENT_GAMEPAD_ADDED => {
                    let id = unsafe { event.gdevice.which };
                    if !self.devices.iter().any(|pad| pad.id == id) {
                        if let Some(handle) = NonNull::new(unsafe { SDL_OpenGamepad(id) }) {
                            // Query only an opened handle. Steam Input can expose a virtual pad.
                            let family = unsafe {
                                Family::from_sdl(
                                    SDL_GetGamepadType(handle.as_ptr()),
                                    SDL_GetGamepadButtonLabel(
                                        handle.as_ptr(),
                                        SDL_GAMEPAD_BUTTON_SOUTH,
                                    ),
                                    SDL_GetGamepadVendor(handle.as_ptr()),
                                )
                            };
                            self.devices.push(Pad {
                                id,
                                handle,
                                family,
                                input: Input::default(),
                            });
                        }
                    }
                }
                SDL_EVENT_GAMEPAD_REMOVED => {
                    let id = unsafe { event.gdevice.which };
                    // SDL can synthesize South-up immediately before removal.
                    if let Some((device, index)) = keyboard_release {
                        if device == id {
                            actions[index] = Action::Disconnected;
                        }
                    }
                    if let Some(index) = self.devices.iter().position(|pad| pad.id == id) {
                        if self.active == Some(id) {
                            self.active = None;
                            if !actions.contains(&Action::Disconnected) {
                                actions.push(Action::Disconnected);
                            }
                        }
                        if self.devices.swap_remove(index).input.accept {
                            if keyboard_open && !actions.contains(&Action::Disconnected) {
                                actions.push(Action::Disconnected);
                            }
                            actions.push(Action::AcceptReleased);
                        }
                    }
                }
                SDL_EVENT_GAMEPAD_BUTTON_DOWN | SDL_EVENT_GAMEPAD_BUTTON_UP => {
                    let button = unsafe { event.gbutton };
                    if let Some(pad) = self.devices.iter_mut().find(|pad| pad.id == button.which) {
                        let key = SDL_GamepadButton(button.button.into());
                        let action = if keyboard_open && key == SDL_GAMEPAD_BUTTON_RIGHT_STICK {
                            Some(Action::RightStick(
                                pad.id.0,
                                Duration::from_nanos(button.timestamp),
                            ))
                        } else {
                            button_action(key)
                        };
                        if let Some(action) = action {
                            if button.down {
                                self.active = Some(pad.id);
                            }
                            if keyboard_open && action == Action::Accept && !button.down {
                                keyboard_release = Some((pad.id, actions.len()));
                            }
                            if action == Action::West {
                                pad.input.hold_erase(keyboard_open && button.down, now);
                            }
                            pad.input.button(action, button.down, now, &mut actions);
                        }
                    }
                }
                SDL_EVENT_GAMEPAD_AXIS_MOTION => {
                    let axis = unsafe { event.gaxis };
                    if let Some(pad) = self.devices.iter_mut().find(|pad| pad.id == axis.which) {
                        let before = actions.len();
                        pad.input.axis(
                            SDL_GamepadAxis(axis.axis.into()),
                            axis.value,
                            now,
                            &mut actions,
                        );
                        if actions.len() != before
                            || (SDL_GamepadAxis(axis.axis.into()) == SDL_GAMEPAD_AXIS_RIGHTY
                                && pad.input.scroll != 0.)
                        {
                            self.active = Some(pad.id);
                        }
                    }
                }
                _ => {}
            }
        }
        for pad in &mut self.devices {
            pad.input.repeat(now, &mut actions);
            pad.input.repeat_erase(keyboard_open && self.active == Some(pad.id), now, &mut actions);
        }
        actions
    }
}

#[derive(Default)]
struct Input {
    stick: [i16; 2],
    scroll: f32,
    triggers: [bool; 2],
    dpad: Option<Action>,
    accept: bool,
    held: Option<(Action, Instant)>,
    next_erase: Option<Instant>,
}

impl Input {
    fn button(&mut self, action: Action, down: bool, now: Instant, actions: &mut Vec<Action>) {
        match action {
            Action::Up | Action::Down | Action::Left | Action::Right => {
                if down {
                    self.dpad = Some(action);
                } else if self.dpad == Some(action) {
                    self.dpad = None;
                }
                self.direction(now, actions);
            }
            Action::Accept => {
                self.accept = down;
                actions.push(if down {
                    Action::Accept
                } else {
                    Action::AcceptReleased
                });
            }
            _ if down => actions.push(action),
            _ => {}
        }
    }

    fn axis(&mut self, axis: SDL_GamepadAxis, value: i16, now: Instant, actions: &mut Vec<Action>) {
        match axis {
            SDL_GAMEPAD_AXIS_LEFTX => self.stick[0] = value,
            SDL_GAMEPAD_AXIS_LEFTY => self.stick[1] = value,
            SDL_GAMEPAD_AXIS_RIGHTY => {
                // Keep small resting offsets from scrolling the page or switching prompts.
                let value = (f32::from(value) / 32767.).clamp(-1., 1.);
                self.scroll = value.signum() * ((value.abs() - 0.25) / 0.75).max(0.);
                return;
            }
            SDL_GAMEPAD_AXIS_LEFT_TRIGGER | SDL_GAMEPAD_AXIS_RIGHT_TRIGGER => {
                // SDL reports trigger travel from 0 to 32767. Fire once at
                // half travel, and rearm below a quarter to tolerate jitter.
                let right = axis == SDL_GAMEPAD_AXIS_RIGHT_TRIGGER;
                let held = &mut self.triggers[usize::from(right)];
                if value >= 16_384 && !*held {
                    *held = true;
                    actions.push(if right {
                        Action::SidebarDown
                    } else {
                        Action::SidebarUp
                    });
                } else if value < 8_192 {
                    *held = false;
                }
                return;
            }
            _ => return,
        }
        self.direction(now, actions);
    }

    fn direction(&mut self, now: Instant, actions: &mut Vec<Action>) {
        let [x, y] = self.stick;
        let direction = self.dpad.or_else(|| {
            const LIMIT: i16 = 21_299;
            if y < -LIMIT {
                Some(Action::Up)
            } else if y > LIMIT {
                Some(Action::Down)
            } else if x < -LIMIT {
                Some(Action::Left)
            } else if x > LIMIT {
                Some(Action::Right)
            } else {
                None
            }
        });
        if self.held.map(|(action, _)| action) != direction {
            self.held = direction.map(|action| {
                actions.push(action);
                (action, now + Duration::from_millis(350))
            });
        }
    }

    fn hold_erase(&mut self, held: bool, now: Instant) {
        self.next_erase = held.then(|| now + Duration::from_millis(350));
    }

    fn repeat_erase(&mut self, keyboard_active: bool, now: Instant, actions: &mut Vec<Action>) {
        // Never repeat X on the surrounding page, even if the keyboard closed mid-hold.
        if !keyboard_active {
            self.next_erase = None;
        } else if self.next_erase.is_some_and(|next| now >= next) {
            actions.push(Action::West);
            self.next_erase = Some(now + Duration::from_millis(65));
        }
    }

    fn repeat(&mut self, now: Instant, actions: &mut Vec<Action>) {
        if let Some((action, next)) = &mut self.held {
            if now >= *next {
                actions.push(*action);
                *next = now + Duration::from_millis(150);
            }
        }
    }
}

fn button_action(button: SDL_GamepadButton) -> Option<Action> {
    Some(match button {
        SDL_GAMEPAD_BUTTON_DPAD_UP => Action::Up,
        SDL_GAMEPAD_BUTTON_DPAD_DOWN => Action::Down,
        SDL_GAMEPAD_BUTTON_DPAD_LEFT => Action::Left,
        SDL_GAMEPAD_BUTTON_DPAD_RIGHT => Action::Right,
        SDL_GAMEPAD_BUTTON_SOUTH => Action::Accept,
        SDL_GAMEPAD_BUTTON_START => Action::Start,
        SDL_GAMEPAD_BUTTON_BACK => Action::Account,
        SDL_GAMEPAD_BUTTON_EAST => Action::Back,
        SDL_GAMEPAD_BUTTON_WEST => Action::West,
        SDL_GAMEPAD_BUTTON_NORTH => Action::North,
        SDL_GAMEPAD_BUTTON_LEFT_SHOULDER => Action::Previous,
        SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER => Action::Next,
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
    fn backspace_repeats_only_until_release_or_keyboard_close() {
        let mut input = Input::default();
        let mut actions = Vec::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        input.hold_erase(true, start);
        input.button(Action::West, true, start, &mut actions);
        input.repeat_erase(true, at(349), &mut actions);
        assert_eq!(actions, [Action::West]);
        input.repeat_erase(true, at(350), &mut actions);
        input.repeat_erase(true, at(414), &mut actions);
        assert_eq!(actions, [Action::West; 2]);
        input.repeat_erase(true, at(415), &mut actions);
        input.hold_erase(false, at(416));
        input.repeat_erase(true, at(800), &mut actions);
        input.hold_erase(true, at(1000));
        input.repeat_erase(false, at(1400), &mut actions);
        input.repeat_erase(true, at(1800), &mut actions);
        assert_eq!(actions, [Action::West; 3]);
    }

    #[test]
    fn held_directions_repeat_but_accept_and_back_do_not() {
        let mut input = Input::default();
        let mut actions = Vec::new();
        let now = Instant::now();
        input.axis(SDL_GAMEPAD_AXIS_LEFTY, i16::MIN, now, &mut actions);
        input.button(Action::Up, true, now, &mut actions);
        input.repeat(now + Duration::from_millis(349), &mut actions);
        assert_eq!(actions, [Action::Up]);
        input.repeat(now + Duration::from_millis(350), &mut actions);
        input.button(Action::Up, false, now, &mut actions);
        input.axis(SDL_GAMEPAD_AXIS_LEFTY, 0, now, &mut actions);
        input.button(Action::Accept, true, now, &mut actions);
        input.repeat(now + Duration::from_secs(1), &mut actions);
        input.button(Action::Accept, false, now, &mut actions);
        input.button(Action::Back, true, now, &mut actions);
        input.repeat(now + Duration::from_secs(2), &mut actions);
        assert_eq!(
            actions,
            [
                Action::Up,
                Action::Up,
                Action::Accept,
                Action::AcceptReleased,
                Action::Back
            ]
        );
    }

    #[test]
    fn controller_prompts_follow_sdl_type_and_button_labels() {
        let a = SDL_GAMEPAD_BUTTON_LABEL_A;
        assert_eq!(
            Family::from_sdl(SDL_GAMEPAD_TYPE_GAMECUBE, a, 0),
            Family::GameCube
        );
        assert_eq!(
            Family::from_sdl(SDL_GAMEPAD_TYPE_XBOX360, a, 0),
            Family::Xbox
        );
        assert_eq!(
            Family::from_sdl(SDL_GAMEPAD_TYPE_PS5, a, 0),
            Family::PlayStation
        );
        assert_eq!(
            Family::from_sdl(SDL_GAMEPAD_TYPE_STEAM, a, 0),
            Family::Steam
        );
        assert_eq!(
            Family::from_sdl(SDL_GAMEPAD_TYPE_STANDARD, SDL_GAMEPAD_BUTTON_LABEL_CROSS, 0),
            Family::PlayStation
        );
        assert_eq!(
            Family::from_sdl(SDL_GAMEPAD_TYPE_STANDARD, SDL_GAMEPAD_BUTTON_LABEL_B, 0),
            Family::Nintendo
        );
    }

    #[test]
    fn right_stick_scroll_is_analog_and_does_not_move_focus() {
        let mut input = Input::default();
        let mut actions = vec![];
        for (value, expected) in [
            (7000, 0.),
            (i16::MAX, 1.),
            (20480, 0.5),
            (i16::MIN, -1.),
            (0, 0.),
        ] {
            input.axis(SDL_GAMEPAD_AXIS_RIGHTY, value, Instant::now(), &mut actions);
            assert!((input.scroll - expected).abs() < 0.001);
        }
        assert!(actions.is_empty());
    }

    #[test]
    fn triggers_step_once_per_press_independently_of_stick_repeat() {
        let mut input = Input::default();
        let mut actions = Vec::new();
        let now = Instant::now();
        input.axis(SDL_GAMEPAD_AXIS_LEFTY, i16::MAX, now, &mut actions);
        for value in [0, 3_000, 16_383, 16_384, 15_800, 17_000, i16::MAX] {
            input.axis(SDL_GAMEPAD_AXIS_LEFT_TRIGGER, value, now, &mut actions);
        }
        input.axis(SDL_GAMEPAD_AXIS_RIGHT_TRIGGER, i16::MAX, now, &mut actions);
        input.repeat(now + Duration::from_millis(351), &mut actions);
        for value in [8_192, 20_000, 0, 20_000] {
            input.axis(SDL_GAMEPAD_AXIS_LEFT_TRIGGER, value, now, &mut actions);
        }
        assert_eq!(
            actions,
            [
                Action::Down,
                Action::SidebarUp,
                Action::SidebarDown,
                Action::Down,
                Action::SidebarUp,
            ]
        );
    }

    #[test]
    fn virtual_pad_delivers_taps_and_releases_on_disconnect() {
        let mut pads = Gamepads::open().expect("SDL3 gamepad subsystem");
        unsafe {
            let id = SDL_AttachVirtualJoystick(&SDL_VirtualJoystickDesc {
                r#type: SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
                naxes: 6,
                nbuttons: 15,
                ..Default::default()
            });
            assert_ne!(id.0, 0);
            let stick = SDL_OpenJoystick(id);
            assert!(!stick.is_null());
            pads.poll(false);
            assert!(pads.devices.iter().any(|pad| pad.id == id));
            for value in [i16::MAX, 0] {
                assert!(SDL_SetJoystickVirtualAxis(
                    stick,
                    SDL_GAMEPAD_AXIS_RIGHTY.0,
                    value
                ));
                SDL_UpdateGamepads();
                pads.poll(false);
                let active = pads.active_pad().unwrap();
                assert_eq!(active.id.0, id.0);
                assert_eq!(active.input.scroll, if value == 0 { 0. } else { 1. });
            }
            for (axis, expected) in [
                (SDL_GAMEPAD_AXIS_LEFT_TRIGGER, Action::SidebarUp),
                (SDL_GAMEPAD_AXIS_RIGHT_TRIGGER, Action::SidebarDown),
            ] {
                // Virtual joysticks use the entire signed range for a trigger.
                for value in [i16::MIN, i16::MAX, i16::MIN] {
                    assert!(SDL_SetJoystickVirtualAxis(stick, axis.0, value));
                    SDL_UpdateGamepads();
                }
                assert!(pads.poll(false).contains(&expected));
            }
            for pressed in [true, false] {
                assert!(SDL_SetJoystickVirtualButton(
                    stick,
                    SDL_GAMEPAD_BUTTON_NORTH.0,
                    pressed
                ));
                SDL_UpdateGamepads();
            }
            assert!(pads.poll(false).contains(&Action::North));
            for keyboard_open in [false, true] {
                pads.active = None;
                for pressed in [true, false, true, false] {
                    assert!(SDL_SetJoystickVirtualButton(
                        stick,
                        SDL_GAMEPAD_BUTTON_RIGHT_STICK.0,
                        pressed
                    ));
                    SDL_UpdateGamepads();
                }
                let clicks = pads
                    .poll(keyboard_open)
                    .into_iter()
                    .filter(|a| matches!(a, Action::RightStick(source, _) if *source == id.0))
                    .count();
                assert_eq!(clicks, if keyboard_open { 2 } else { 0 });
                assert_eq!(pads.active.map(|pad| pad.0), keyboard_open.then_some(id.0));
            }
            for (button, action) in [
                (SDL_GAMEPAD_BUTTON_START, Action::Start),
                (SDL_GAMEPAD_BUTTON_BACK, Action::Account),
            ] {
                for pressed in [true, false] {
                    assert!(SDL_SetJoystickVirtualButton(stick, button.0, pressed));
                    SDL_UpdateGamepads();
                }
                assert_eq!(pads.poll(false).iter().filter(|&&a| a == action).count(), 1);
                assert!(!pads.poll(false).contains(&action));
            }
            assert!(SDL_SetJoystickVirtualButton(
                stick,
                SDL_GAMEPAD_BUTTON_SOUTH.0,
                true
            ));
            assert!(pads.poll(false).contains(&Action::Accept));
            SDL_CloseJoystick(stick);
            assert!(SDL_DetachVirtualJoystick(id));
            assert!(pads.poll(true).contains(&Action::Disconnected));
            assert!(!pads.devices.iter().any(|pad| pad.id == id));
            assert!(pads.active_pad().is_none());
        }
    }

    #[test]
    fn controller_buttons_map_to_keyboard_navigation_and_back() {
        assert_eq!(button_action(SDL_GAMEPAD_BUTTON_WEST), Some(Action::West));
        assert_eq!(button_action(SDL_GAMEPAD_BUTTON_NORTH), Some(Action::North));
        assert_eq!(button_action(SDL_GAMEPAD_BUTTON_START), Some(Action::Start));
        assert!(navigation_event(Action::Start).is_none());
        assert_eq!(
            button_action(SDL_GAMEPAD_BUTTON_BACK),
            Some(Action::Account)
        );
        assert!(navigation_event(Action::Account).is_none());
        assert_eq!(button_action(SDL_GAMEPAD_BUTTON_RIGHT_STICK), None);
        assert!(navigation_event(Action::RightStick(0, Duration::ZERO)).is_none());
        assert_eq!(
            button_action(SDL_GAMEPAD_BUTTON_LEFT_SHOULDER),
            Some(Action::Previous)
        );
        assert_eq!(
            button_action(SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER),
            Some(Action::Next)
        );
        assert_eq!(
            button_action(SDL_GAMEPAD_BUTTON_SOUTH),
            Some(Action::Accept)
        );
        assert_eq!(button_action(SDL_GAMEPAD_BUTTON_EAST), Some(Action::Back));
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
