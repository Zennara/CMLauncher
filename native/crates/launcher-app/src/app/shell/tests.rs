use super::*;

fn offline() -> Launcher {
    let mut app = crate::app::tests::app();
    app.proceed_offline();
    // Keep the What's New tab offline too.
    app.smoke_output = Some(app.store.root().to_owned());
    app
}

fn press(app: &mut Launcher, action: Action) {
    let mut input = egui::RawInput::default();
    app.controller_input(&egui::Context::default(), &mut input, vec![action]);
    assert!(input.events.is_empty());
}

#[test]
fn triggers_follow_the_visible_sidebar_from_any_tab_and_wrap() {
    let mut app = offline();
    app.page = Page::Steam;
    let order = [
        Page::Port(Port::CmzRedux),
        Page::Port(Port::CmwRedux),
        Page::Port(Port::CmRedux),
        Page::Play,
        Page::Play,
        Page::Resurrection,
        Page::Changelog,
        Page::Settings,
        Page::Steam,
    ];
    for (index, page) in order.into_iter().enumerate() {
        press(&mut app, Action::SidebarDown);
        assert_eq!(app.page, page);
        match index {
            0 => app.page = Page::ReduxPatchNotes,
            3 => {
                assert_eq!(app.game, Game::Cmz);
                app.page = Page::Library;
            }
            4 => assert_eq!(app.game, Game::Cmw),
            _ => {
                press(&mut app, Action::Previous);
                assert_eq!(app.page, page);
            }
        }
    }
    for page in order.into_iter().rev().skip(1).chain([Page::Steam]) {
        press(&mut app, Action::SidebarUp);
        assert_eq!(app.page, page);
    }
}

#[test]
fn bumpers_cycle_tabs_without_changing_the_selected_game() {
    let mut app = offline();
    for entry in [
        Entry::Game(Game::Cmz),
        Entry::Game(Game::Cmw),
        Entry::Port(Port::CmzRedux),
    ] {
        app.open_entry(entry);
        let play = app.page;
        let (library, notes) = if entry == Entry::Port(Port::CmzRedux) {
            (Page::ReduxLibrary, Page::ReduxPatchNotes)
        } else {
            (Page::Library, Page::PatchNotes)
        };
        for (action, expected) in [
            (Action::Next, library),
            (Action::Next, notes),
            (Action::Next, play),
            (Action::Previous, notes),
            (Action::Previous, library),
            (Action::Previous, play),
        ] {
            press(&mut app, action);
            assert_eq!(app.page, expected);
            assert_eq!(app.entry(), entry);
        }
    }
}

#[test]
fn controller_shortcuts_leave_sign_in_and_overlays_in_control() {
    let mut app = crate::app::tests::app();
    let blocked = |app: &mut Launcher| {
        let page = app.page;
        let entry = app.entry();
        for button in [Action::Next, Action::SidebarDown] {
            press(app, button);
            assert_eq!(app.page, page);
            assert_eq!(app.entry(), entry);
        }
    };
    blocked(&mut app);
    app.proceed_offline();
    app.updates.show_offer = true;
    blocked(&mut app);
    app.updates.show_offer = false;
    app.close_confirmation = true;
    blocked(&mut app);
    app.close_confirmation = false;
    app.page = Page::Settings;
    let editor = app.fake_keyboard_editor(Field::Helper);
    app.keyboard.builtin = Some((editor, keyboard::Keyboard::new(String::new(), false)));
    blocked(&mut app);
    assert!(app.keyboard.builtin.is_some());
}

fn frame(
    app: &mut Launcher,
    ctx: &egui::Context,
    actions: Vec<Action>,
    events: Vec<egui::Event>,
) -> Option<egui::Pos2> {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000., 700.),
        )),
        events,
        ..Default::default()
    };
    app.controller_input(ctx, &mut input, actions);
    test_frame(ctx, input, |root| app.shell(root));
    ctx.memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .map(|r| r.rect.center())
}

#[test]
fn accept_cannot_activate_the_destination_in_the_same_poll() {
    let mut app = offline();
    app.offline_mode = false;
    app.signed_in = true;
    let ctx = egui::Context::default();
    for (change, start, destination) in [
        (Action::SidebarDown, Page::Settings, Page::Steam),
        (Action::Next, Page::Play, Page::Library),
    ] {
        for actions in [vec![Action::Accept, change], vec![change, Action::Accept]] {
            app.page = start;
            frame(&mut app, &ctx, vec![], vec![]);
            frame(&mut app, &ctx, actions, vec![]);
            assert_eq!(app.page, destination);
            assert!(app.signed_in && !app.installation_dialog_open());
        }
    }
}

#[test]
fn installation_picker_closes_on_back_or_selection_before_switching_tabs() {
    let mut app = offline();
    let ctx = egui::Context::default();
    let mut draw = |actions| frame(&mut app, &ctx, actions, vec![]);
    draw(vec![]);
    draw(vec![Action::SidebarUp; 3]);
    draw(vec![Action::Accept]);
    assert!(egui::Popup::is_any_open(&ctx));
    draw(vec![Action::Next, Action::SidebarDown]);
    assert!(egui::Popup::is_any_open(&ctx));
    draw(vec![Action::Back]);
    assert!(!egui::Popup::is_any_open(&ctx));
    draw(vec![Action::Accept]);
    assert!(egui::Popup::is_any_open(&ctx));
    draw(vec![Action::Down]);
    draw(vec![Action::Accept]);
    assert!(!egui::Popup::is_any_open(&ctx));
    draw(vec![Action::Next]);
    assert_eq!(app.page, Page::ReduxLibrary);
}

#[test]
fn controller_focus_stays_in_content_but_keyboard_tab_can_reach_the_sidebar() {
    let mut app = offline();
    let ctx = egui::Context::default();
    let draw = |app: &mut Launcher, actions, events| frame(app, &ctx, actions, events);
    let tab = || navigation_event(Action::Down).unwrap();
    draw(&mut app, vec![], vec![]);
    assert!(draw(&mut app, vec![], vec![tab()]).unwrap().x < 200.);
    let in_content = |p: egui::Pos2| p.x >= 200. && p.y > 60.;
    let first = draw(&mut app, vec![Action::Down], vec![]).unwrap();
    assert!(in_content(first), "{first:?}");
    let library = draw(&mut app, vec![Action::Next], vec![]).unwrap();
    assert!(in_content(library) && library.y < 630., "{library:?}");
    for direction in [Action::Right, Action::Down, Action::Up, Action::Left] {
        for _ in 0..8 {
            draw(&mut app, vec![direction], vec![]);
            // egui applies reverse focus on the following pass.
            let focused = draw(&mut app, vec![], vec![]).unwrap();
            assert!(in_content(focused), "{direction:?}: {focused:?}");
            assert_eq!(app.page, Page::Library);
        }
    }
    ctx.memory_mut(|m| m.stop_text_input());
    assert!(draw(&mut app, vec![], vec![tab()]).unwrap().x < 200.);
}
