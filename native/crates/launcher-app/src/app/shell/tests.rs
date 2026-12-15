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
fn triggers_wrap_without_entering_the_account() {
    let mut app = offline();
    app.page = Page::Settings;
    let order = [
        Page::Port(Port::CmzRedux),
        Page::Port(Port::CmwRedux),
        Page::Port(Port::CmRedux),
        Page::Play,
        Page::Play,
        Page::Resurrection,
        Page::Changelog,
        Page::Settings,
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
    press(&mut app, Action::SidebarDown);
    assert_eq!(app.page, order[0]);
    for page in order.into_iter().rev() {
        press(&mut app, Action::SidebarUp);
        assert_eq!(app.page, page);
    }
}

#[test]
fn select_and_back_restore_the_exact_page_while_triggers_stay_in_account() {
    let mut app = offline();
    app.select_game(Game::Cmw);
    for page in [
        Page::Library,
        Page::PatchNotes,
        Page::Port(Port::CmzRedux),
        Page::ReduxLibrary,
        Page::ReduxPatchNotes,
        Page::Changelog,
        Page::Resurrection,
        Page::Settings,
    ] {
        app.page = page;
        for close in [Action::Back, Action::Account] {
            press(&mut app, Action::Account);
            assert_eq!(app.page, Page::Steam);
            for key in [
                Action::SidebarUp,
                Action::SidebarDown,
                Action::Next,
                Action::Previous,
            ] {
                press(&mut app, key);
                assert_eq!(app.page, Page::Steam);
            }
            press(&mut app, close);
            assert_eq!(app.page, page);
            assert_eq!(app.game, Game::Cmw);
            assert_eq!(app.account_return, None);
            press(&mut app, Action::Back);
            assert_eq!(app.page, page);
        }
    }
}

#[test]
fn a_late_sign_in_prompt_returns_to_the_current_tab_without_resuming_install() {
    let mut app = offline();
    app.page = Page::ReduxLibrary;
    app.redux.resume_install = true;
    app.open_account();
    app.open_section(Section::Settings);
    app.challenge = Some(crate::app::Challenge {
        id: "test".into(),
        method: "approval".into(),
        message: String::new(),
    });
    app.open_account();
    app.open_account();
    press(&mut app, Action::Back);
    assert_eq!(app.page, Page::Settings);
    assert!(app.challenge.is_none() && !app.redux.resume_install);
}

#[test]
fn signed_in_account_shows_back_instead_of_triggers_and_closes_prompts_first() {
    let mut app = offline();
    app.offline_mode = false;
    app.signed_in = true;
    app.page = Page::ReduxLibrary;
    press(&mut app, Action::Account);
    let output = sidebar_frame(&mut app, &egui::Context::default(), vec![]);
    let hint = |label: &str| {
        output.shapes.iter().any(|s| {
            matches!(&s.shape,
        egui::Shape::Text(t) if t.pos.x < 200. && t.galley.text() == label)
        })
    };
    assert!(hint("Back") && !hint("LT") && !hint("RT"));
    app.close_confirmation = true;
    press(&mut app, Action::Back);
    assert!(!app.close_confirmation);
    assert_eq!(app.page, Page::Steam);
    press(&mut app, Action::Back);
    assert_eq!(app.page, Page::ReduxLibrary);
    assert!(app.signed_in);
}

fn sidebar_frame(
    app: &mut Launcher,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800., 600.),
        )),
        events,
        ..Default::default()
    };
    app.controller_input(ctx, &mut input, vec![]);
    test_frame(ctx, input, |root| app.shell(root))
}

#[test]
fn account_row_highlights_and_opens_from_the_edge_without_a_dropdown() {
    let mut app = offline();
    let ctx = egui::Context::default();
    let draw = |app: &mut Launcher, events| sidebar_frame(app, &ctx, events);
    let pos = egui::pos2(196., 57.);
    let idle = draw(&mut app, vec![]);
    let hover = draw(&mut app, vec![egui::Event::PointerMoved(pos)]);
    let highlighted = |output: &egui::FullOutput| {
        output.shapes.iter().any(|s| {
            matches!(&s.shape,
            egui::Shape::Rect(r) if r.rect.contains(pos)
                && r.rect.contains(egui::pos2(2., 2.))
                && r.fill == Color32::from_gray(42))
        })
    };
    assert!(!highlighted(&idle) && highlighted(&hover));
    assert!(!hover.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Text(t) if t.galley.text() == "v")));
    for pressed in [true, false] {
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }],
        );
    }
    assert_eq!(app.page, Page::Steam);
    assert!(!egui::Popup::is_any_open(&ctx));
    press(&mut app, Action::Back);
    assert_eq!(app.page, Page::Play);
}

#[test]
fn long_steam_names_leave_room_for_the_controller_view_icon() {
    let mut app = offline();
    app.signed_in = true;
    app.offline_mode = false;
    app.persona_name = "W".repeat(128);
    let ctx = egui::Context::default();
    for controller in [false, true] {
        if controller {
            app.shell_focus = ShellFocus::Controller;
        }
        let output = sidebar_frame(&mut app, &ctx, vec![]);
        let name = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == app.persona_name => Some(t),
                _ => None,
            })
            .unwrap();
        assert_eq!(name.galley.rows.len(), 1);
        assert!(name.pos.x + name.galley.size().x <= if controller { 164. } else { 190. });
        let view_icon = output.shapes.iter().any(|s| {
            matches!(&s.shape,
            egui::Shape::Rect(r) if r.rect.contains(egui::pos2(183., 32.5))
                && r.rect.width() < 20.)
        });
        assert_eq!(view_icon, controller);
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
        for button in [Action::Next, Action::SidebarDown, Action::Account] {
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
    app.busy = true;
    press(&mut app, Action::Account);
    assert_eq!(app.page, Page::Settings);
    app.busy = false;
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
        (Action::Account, Page::Settings, Page::Steam),
        (
            Action::SidebarDown,
            Page::Settings,
            Page::Port(Port::CmzRedux),
        ),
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
    draw(vec![Action::Next, Action::SidebarDown, Action::Account]);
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

fn with_installations(count: usize) -> Launcher {
    let mut app = offline();
    app.select_game(Game::Cmz);
    app.steam_installs.clear();
    app.installations = (0..count)
        .map(|i| Installation {
            game: app.game,
            name: format!("Slot {i}"),
            root: app.store.root().join(i.to_string()),
            metadata: Metadata::default(),
        })
        .collect();
    app
}

#[test]
fn start_only_uses_a_visible_enabled_play_button_across_tabs() {
    use crate::redux_install::Action as ReduxAction;
    let mut app = with_installations(2);
    let ctx = egui::Context::default();
    for page in [
        Page::Play,
        Page::Library,
        Page::PatchNotes,
        Page::Resurrection,
    ] {
        app.page = page;
        frame(&mut app, &ctx, vec![], vec![]);
        assert!(app.play_shortcut.visible.is_some(), "{page:?}");
    }
    for page in [
        Page::Steam,
        Page::Settings,
        Page::Changelog,
        Page::Port(Port::CmRedux),
    ] {
        app.page = page;
        frame(&mut app, &ctx, vec![], vec![]);
        assert!(app.play_shortcut.visible.is_none(), "{page:?}");
    }
    app.open_entry(Entry::Port(Port::CmzRedux));
    for action in [
        ReduxAction::Download,
        ReduxAction::Install,
        ReduxAction::Launch,
    ] {
        app.redux.status.action = action;
        for page in [
            Page::Port(Port::CmzRedux),
            Page::ReduxLibrary,
            Page::ReduxPatchNotes,
        ] {
            app.page = page;
            frame(&mut app, &ctx, vec![], vec![]);
            assert_eq!(
                app.play_shortcut.visible.is_some(),
                action == ReduxAction::Launch
            );
        }
    }
    app.game_running = true;
    frame(&mut app, &ctx, vec![], vec![]);
    assert!(app.play_shortcut.visible.is_none());
}

#[test]
fn start_tracks_the_focused_card_even_on_its_folder_and_never_the_footer() {
    let mut app = with_installations(3);
    let ctx = egui::Context::default();
    app.smoke_output = None;
    let key = egui::Id::unique(("installation-card", &app.installations[1].root));
    for action in [Action::Next, Action::Down, Action::Right] {
        frame(&mut app, &ctx, vec![action], vec![]);
    }
    assert_eq!(app.selected_install, 1);
    assert_eq!(app.play_shortcut.visible, Some(key));
    let mut input = egui::RawInput::default();
    app.controller_input(&ctx, &mut input, vec![Action::Start]);
    assert_eq!(app.play_shortcut.requested, Some(key));
    // Reordering the list before draw must never launch a different game.
    app.installations.swap(1, 2);
    test_frame(&ctx, input, |root| app.shell(root));
    assert!(!app.busy && app.error.is_none() && !app.game_running);
    let last = frame(&mut app, &ctx, vec![Action::Down], vec![]);
    assert_eq!(frame(&mut app, &ctx, vec![Action::Down], vec![]), last);
    app.controller_input(
        &ctx,
        &mut Default::default(),
        vec![Action::Start, Action::Up],
    );
    assert!(app.play_shortcut.requested.is_none());
}

#[test]
fn refresh_stays_on_the_current_page_and_never_fires_through_overlays() {
    let mut app = with_installations(1);
    let ctx = egui::Context::default();
    for page in [
        Page::Library,
        Page::ReduxLibrary,
        Page::PatchNotes,
        Page::ReduxPatchNotes,
        Page::Changelog,
        Page::Settings,
    ] {
        app.page = page;
        let request = |app: &mut Launcher| {
            app.controller_input(&ctx, &mut Default::default(), vec![Action::North])
        };
        request(&mut app);
        assert!(app.take_refresh(&ctx));
        assert!(!app.take_refresh(&ctx));
        request(&mut app);
        app.page = Page::Steam;
        assert!(!app.take_refresh(&ctx));
        app.page = page;
        request(&mut app);
        app.updates.show_offer = true;
        assert!(!app.take_refresh(&ctx));
        app.updates.show_offer = false;
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        app.controller_input(&ctx, &mut input, vec![Action::North]);
        assert!(!app.take_refresh(&ctx));
        egui::Popup::open_id(&ctx, egui::Id::unique("test popup"));
        request(&mut app);
        egui::Popup::close_all(&ctx);
        assert!(!app.take_refresh(&ctx));
    }
}

#[test]
fn controller_click_and_card_popup_keep_the_tab_and_sidebar_hints() {
    let mut app = with_installations(1);
    app.page = Page::Library;
    app.shell_focus = ShellFocus::Controller;
    let ctx = egui::Context::default();
    let press = egui::Event::PointerButton {
        pos: egui::pos2(400., 40.),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    };
    app.controller_input(
        &ctx,
        &mut egui::RawInput {
            events: vec![press],
            ..Default::default()
        },
        vec![],
    );
    assert!(app.shell_focus == ShellFocus::Controller);
    for popup in [false, true] {
        if popup {
            egui::Popup::open_id(&ctx, egui::Id::unique("menu"));
        }
        let output = sidebar_frame(&mut app, &ctx, vec![]);
        for label in ["LB", "RB", "LT", "RT", "X", "Y"] {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label)),
                "missing {label}"
            );
        }
        assert!(!output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="PLAY")));
    }
}

#[test]
fn mouse_activity_between_polls_and_disconnection_restore_the_mouse_layout() {
    let mut app = with_installations(1);
    let ctx = egui::Context::default();
    let pos = egui::pos2(400., 40.);
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    frame(&mut app, &ctx, vec![], vec![egui::Event::PointerMoved(pos)]);
    assert_eq!(app.shell_focus, ShellFocus::Controller);
    frame(
        &mut app,
        &ctx,
        vec![],
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }],
    );
    assert_eq!(app.shell_focus, ShellFocus::Standard);
    app.shell_focus = ShellFocus::Controller;
    frame(&mut app, &ctx, vec![Action::Disconnected], vec![]);
    assert_eq!(app.shell_focus, ShellFocus::Standard);
}

#[test]
fn directions_follow_the_highlighted_row_after_focus_loss() {
    let mut app = with_installations(3);
    app.selected_install = 1;
    let ctx = egui::Context::default();
    let pos = frame(&mut app, &ctx, vec![Action::Next], vec![]).unwrap();
    ctx.memory_mut(|m| m.stop_text_input());
    let right = frame(&mut app, &ctx, vec![Action::Right], vec![]).unwrap();
    assert!(right.x > pos.x && (right.y - pos.y).abs() < 15.);
    ctx.memory_mut(|m| m.stop_text_input());
    let below = frame(&mut app, &ctx, vec![Action::Down], vec![]).unwrap();
    assert!(below.y > pos.y && below.x == pos.x);
}

#[test]
fn controller_hints_fit_the_minimum_window_and_collapse_on_mouse_input() {
    let mut app = with_installations(14);
    let ctx = egui::Context::default();
    app.page = Page::Library;
    let draw = |app: &mut Launcher, events| {
        sidebar_frame(app, &ctx, events)
            .shapes
            .into_iter()
            .filter_map(|s| {
                let egui::Shape::Text(text) = s.shape else {
                    return None;
                };
                // Only the header and sidebar. The library also has an Installations heading.
                if text.pos.x >= 200. && text.pos.y >= 60. {
                    return None;
                }
                Some((
                    text.galley.text().to_owned(),
                    text.pos + text.galley.size() / 2.,
                ))
            })
            .collect::<std::collections::HashMap<_, _>>()
    };
    let plain = draw(&mut app, vec![]);
    assert!(!plain.contains_key("LB") && !plain.contains_key("RB"));
    app.shell_focus = ShellFocus::Controller;
    let hints = draw(&mut app, vec![]);
    assert!(hints["LB"].x < hints["Play"].x && hints["RB"].x > hints["Patch Notes"].x);
    for tab in ["Play", "Installations", "Patch Notes"] {
        assert_eq!(hints[tab] - plain[tab], egui::vec2(48., 0.), "{tab}");
    }
    assert!(!hints.contains_key("Back"));
    for label in ["LT", "RT", "Move", "Scroll", "Select"] {
        let p = hints[label];
        assert!(
            p.x < 200. && p.y > 310. && p.y < hints["WHAT'S NEW"].y,
            "{label} {p:?}"
        );
    }
    // The old Play center is over Installations once LB disappears.
    // Each click must stay with the tab that was under the pointer on press.
    for (tab, page) in [
        ("Play", Page::Play),
        ("Installations", Page::Library),
        ("Patch Notes", Page::PatchNotes),
    ] {
        assert_ne!(app.page, page);
        app.shell_focus = ShellFocus::Controller;
        let pos = draw(&mut app, vec![])[tab];
        for pressed in [true, false] {
            let mouse = draw(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
            assert!(!mouse.contains_key("LB") && !mouse.contains_key("RB"));
            assert_eq!(mouse[tab], plain[tab]);
        }
        assert_eq!(app.page, page);
    }
}

#[test]
fn edit_play_is_the_visible_shortcut_at_fractional_scale() {
    let mut app = with_installations(1);
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(1.25);
    app.editing = Some(app.installations[0].clone());
    app.shell_focus = ShellFocus::Controller;
    for _ in 0..6 {
        app.play_shortcut.begin_input(false);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000., 600.),
            )),
            ..Default::default()
        };
        test_frame(&ctx, input, |root| {
            app.shell(root);
            assert!(app.play_shortcut.visible.is_none());
            app.edit_dialog(root.ctx());
        });
    }
    assert!(app.play_shortcut.visible.is_some());
}

#[test]
fn start_rechecks_overlays_that_open_after_the_input_poll() {
    let mut app = with_installations(1);
    app.smoke_output = None;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![], vec![]);
    app.controller_input(&ctx, &mut Default::default(), vec![Action::Start]);
    assert!(app.play_shortcut.requested.is_some());
    app.updates.show_offer = true;
    test_frame(&ctx, Default::default(), |root| app.shell(root));
    assert!(!app.busy && app.play_shortcut.requested.is_none());
}

#[test]
fn start_is_one_shot_and_cannot_leak_through_a_popup_or_a_change_of_page() {
    let mut app = with_installations(2);
    app.smoke_output = None;
    let ctx = egui::Context::default();
    let mut presses = 0;
    for (actions, enabled, is_play, focused) in [
        (vec![], true, true, true),
        (vec![Action::Start], true, true, true),
        (vec![], true, true, true),
        (vec![Action::Start], false, true, true),
        (vec![Action::Start], true, true, true),
        (vec![Action::Start], true, false, true),
        (vec![], true, true, true),
        (vec![Action::Start], true, true, false),
        (vec![Action::Start, Action::Next], true, true, true),
    ] {
        let mut input = egui::RawInput {
            focused,
            ..Default::default()
        };
        app.controller_input(&ctx, &mut input, actions);
        test_frame(&ctx, input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.button("Unrelated").request_focus();
                let button = ui.add_enabled(enabled, egui::Button::new("Primary"));
                if app.play_shortcut.clicked(ui, button, is_play) {
                    presses += 1;
                }
            });
        });
    }
    assert_eq!(presses, 1);
    app.shell_focus = ShellFocus::Controller;
    egui::Popup::open_id(&ctx, egui::Id::unique("picker"));
    app.controller_input(&ctx, &mut Default::default(), vec![Action::Start]);
    assert!(app.play_shortcut.requested.is_none());
}

#[test]
fn right_stick_scroll_moves_the_page_without_moving_focus() {
    let ctx = egui::Context::default();
    let draw = |axis: f32, height: f32| {
        let mut y = 0.;
        let mut overflow = false;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800., 600.),
            )),
            ..Default::default()
        };
        test_frame(&ctx, input, |root| {
            egui::CentralPanel::default().show(root, |ui| {
                overflow = scroll_page(ui, egui::ScrollArea::vertical(), axis, |ui| {
                    let button = ui.button("Keep focus");
                    if ctx.memory(|m| m.focused()).is_none() {
                        button.request_focus();
                    }
                    assert!(button.has_focus());
                    y = button.rect.top();
                    ui.add_space(height);
                });
            });
        });
        (y, overflow)
    };
    assert!(!draw(0., 50.).1);
    let (top, overflow) = draw(0., 1600.);
    assert!(overflow);
    for _ in 0..5 {
        draw(1., 1600.);
    }
    let lower = draw(0., 1600.).0;
    assert!(lower < top);
    for _ in 0..5 {
        draw(-1., 1600.);
    }
    assert!(draw(0., 1600.).0 > lower);
}

#[test]
fn card_directions_follow_the_visible_rows_and_columns() {
    let mut app = with_installations(12);
    app.selected_install = 1;
    let ctx = egui::Context::default();
    let mut draw = |action| frame(&mut app, &ctx, vec![action], vec![]).unwrap();
    let current = draw(Action::Next);
    let above = draw(Action::Up);
    assert!(
        above.y < current.y && above.x == current.x,
        "{current:?} {above:?}"
    );
    assert_eq!(draw(Action::Up), above);
    assert_eq!(draw(Action::Left), above);
    assert_eq!(draw(Action::Down), current);
    assert_eq!(draw(Action::Left), current);
    let folder = draw(Action::Right);
    let more = draw(Action::Right);
    assert!(current.x < folder.x && folder.x < more.x);
    assert_eq!(draw(Action::Right), more);
    assert_eq!(draw(Action::Left), folder);
    let below = draw(Action::Down);
    assert!(below.y > folder.y && below.x == current.x);
    assert_eq!(draw(Action::Left), below);
    assert_eq!(app.selected_install, 2);
    frame(&mut app, &ctx, vec![Action::Previous], vec![]);
    assert_eq!(app.page, Page::Play);
    assert_eq!(app.selected_install, 2);
}

fn click_library_label(app: &mut Launcher, ctx: &egui::Context, label: &str) {
    let output = sidebar_frame(app, ctx, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.)
            }
            _ => None,
        })
        .unwrap();
    for pressed in [true, false] {
        sidebar_frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
}

#[test]
fn first_stick_move_after_a_mouse_selection_uses_the_clicked_installation() {
    let mut app = with_installations(3);
    app.page = Page::Library;
    let ctx = egui::Context::default();
    click_library_label(&mut app, &ctx, "Slot 1");
    assert_eq!(app.selected_install, 1);
    frame(&mut app, &ctx, vec![Action::Down], vec![]);
    assert_eq!(app.selected_install, 2);
    // Play grows to fit the Start glyph when switching input modes.
    let play = app.library_nav.focused_action(&ctx).unwrap();
    frame(&mut app, &ctx, vec![Action::Left], vec![]);
    assert_eq!(app.library_nav.focused_action(&ctx), Some(play));
}

#[test]
fn mouse_can_click_new_after_controller_scrolls_to_the_last_row() {
    let mut app = with_installations(12);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    for _ in 1..12 {
        frame(&mut app, &ctx, vec![Action::Down], vec![]);
    }
    for _ in 0..24 {
        sidebar_frame(&mut app, &ctx, vec![]);
    }
    click_library_label(&mut app, &ctx, "New Installation");
    assert_eq!(app.page, Page::Install);
}

#[test]
fn a_direction_and_accept_in_one_poll_selects_without_launching() {
    let mut app = with_installations(2);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    for (actions, selected) in [
        (vec![Action::Accept, Action::Right], 0),
        (vec![Action::Left, Action::Accept], 0),
        (vec![Action::Down, Action::Accept], 1),
    ] {
        frame(&mut app, &ctx, actions, vec![]);
        assert!(app.error.is_none() && !app.game_running && !app.busy);
        assert_eq!(app.selected_install, selected);
    }
    app.operation = "download".into();
    let mut input = egui::RawInput::default();
    app.controller_input(&ctx, &mut input, vec![Action::Down]);
    assert_eq!(input.events, [navigation_event(Action::Down).unwrap()]);
}

#[test]
fn a_and_start_cannot_activate_a_hidden_card() {
    let mut app = with_installations(14);
    let ctx = egui::Context::default();
    app.smoke_output = None;
    frame(
        &mut app,
        &ctx,
        vec![Action::Next, Action::AcceptReleased],
        vec![],
    );
    let first = ctx.memory(|m| m.focused()).unwrap();
    for _ in 1..14 {
        frame(&mut app, &ctx, vec![Action::Down], vec![]);
    }
    for _ in 0..24 {
        frame(&mut app, &ctx, vec![], vec![]);
    }
    ctx.memory_mut(|m| m.request_focus(first));
    frame(&mut app, &ctx, vec![], vec![]);
    assert!(app.play_shortcut.visible.is_none());
    let mut input = egui::RawInput::default();
    app.controller_input(&ctx, &mut input, vec![Action::Accept]);
    assert!(!input.events.iter().any(|e| matches!(
        e,
        egui::Event::Key {
            key: egui::Key::Enter,
            ..
        }
    )));
}

#[test]
fn long_libraries_scroll_the_focused_card_into_view() {
    let mut app = with_installations(14);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    for _ in 1..14 {
        frame(&mut app, &ctx, vec![Action::Down], vec![]);
    }
    // Advance the egui scroll animation after repeated Down presses.
    for _ in 0..24 {
        frame(&mut app, &ctx, vec![], vec![]);
    }
    let last = frame(&mut app, &ctx, vec![], vec![]).unwrap();
    assert!((60.0..630.0).contains(&last.y), "{last:?}");
    assert_eq!(app.selected_install, 13);
    let output = sidebar_frame(&mut app, &ctx, vec![]);
    for glyph in ["X", "Y"] {
        assert!(output.shapes.iter().any(|s| matches!(
            &s.shape, egui::Shape::Text(t) if t.galley.text() == glyph && t.pos.y > 60.
        )));
    }
    frame(&mut app, &ctx, vec![Action::West], vec![]);
    assert_eq!(app.page, Page::Install);
}

#[test]
fn redux_skips_unavailable_folders_and_persists_controller_selection() {
    use crate::{redux_install::Installer, redux_package::ReleaseTarget};
    let mut app = offline();
    app.open_entry(Entry::Port(Port::CmzRedux));
    app.smoke_output = None;
    let installer = Installer::new(&app.store).unwrap();
    installer
        .create_with_icon("Other", ReleaseTarget::Preview, "Grass.png")
        .unwrap();
    installer.select(&installer.slot().id).unwrap();
    app.refresh_redux();
    let second = app.redux.slots[1].id.clone();
    assert!(!app.redux.slots[0].has_folder);
    let ctx = egui::Context::default();
    let mut draw = |action| frame(&mut app, &ctx, vec![action], vec![]).unwrap();
    let primary = draw(Action::Next);
    assert_eq!(draw(Action::Up), primary);
    assert_eq!(draw(Action::Left), primary);
    let more = draw(Action::Right);
    assert!(primary.x < more.x);
    assert_eq!(draw(Action::Right), more);
    let next = draw(Action::Down);
    assert!(next.x == primary.x && next.y > more.y);
    assert_eq!(draw(Action::Down), next);
    assert_eq!(app.redux.slot.as_ref().unwrap().id, second);
    assert_eq!(Installer::new(&app.store).unwrap().slot().id, second);
    assert!(app.error.is_none() && !app.busy);
}

#[test]
fn west_opens_new_for_both_libraries_and_directions_stay_out_of_the_header() {
    let ctx = egui::Context::default();
    let mut app = with_installations(0);
    frame(&mut app, &ctx, vec![Action::Next, Action::Down], vec![]);
    assert_eq!(frame(&mut app, &ctx, vec![], vec![]), None);
    for direction in [Action::Up, Action::Down, Action::Left, Action::Right] {
        assert_eq!(frame(&mut app, &ctx, vec![direction], vec![]), None);
    }
    frame(&mut app, &ctx, vec![Action::Accept], vec![]);
    assert_eq!(app.page, Page::Library);
    frame(&mut app, &ctx, vec![Action::West], vec![]);
    assert_eq!(app.page, Page::Install);

    let ctx = egui::Context::default();
    let mut app = offline();
    app.open_entry(Entry::Port(Port::CmzRedux));
    app.smoke_output = None;
    frame(&mut app, &ctx, vec![Action::West], vec![]);
    assert!(!app.installation_dialog_open());
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    frame(&mut app, &ctx, vec![Action::West, Action::Right], vec![]);
    assert!(!app.installation_dialog_open());
    frame(&mut app, &ctx, vec![Action::West], vec![]);
    assert!(app.redux.dialog.is_some());
    assert_eq!(app.page, Page::ReduxLibrary);
}

#[test]
fn switching_from_keyboard_to_controller_clears_header_focus_in_an_empty_library() {
    let mut app = with_installations(0);
    app.page = Page::Library;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![], vec![]);
    let mut reached_header = false;
    for _ in 0..24 {
        let tab = navigation_event(Action::Down).unwrap();
        let pos = frame(&mut app, &ctx, vec![], vec![tab]);
        if pos.is_some_and(|p| p.x > 700. && (70.0..140.0).contains(&p.y)) {
            reached_header = true;
            break;
        }
    }
    assert!(reached_header);
    frame(&mut app, &ctx, vec![Action::Down], vec![]);
    assert_eq!(ctx.memory(|m| m.focused()), None);
    frame(&mut app, &ctx, vec![Action::Accept], vec![]);
    assert_eq!(app.page, Page::Library);
}

#[test]
fn steam_and_managed_rows_select_without_accept() {
    let mut app = with_installations(1);
    let root = app.store.root().to_owned();
    app.steam_installs.push(SteamInstall {
        game: app.game,
        game_path: root.join("game"),
        steam_root: root.join("steam"),
        library_root: root.join("library"),
    });
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    assert!(!app.steam_selected);
    let steam = frame(&mut app, &ctx, vec![Action::Up], vec![]).unwrap();
    assert!(app.steam_selected);
    assert_eq!(frame(&mut app, &ctx, vec![Action::Up], vec![]), Some(steam));
    frame(&mut app, &ctx, vec![Action::Right], vec![]);
    let copy = frame(&mut app, &ctx, vec![Action::Right], vec![]).unwrap();
    assert!(copy.x > steam.x && app.steam_selected);
    frame(&mut app, &ctx, vec![Action::Down], vec![]);
    assert!(!app.steam_selected);
    assert_eq!(app.selected_install, 0);

    // Steam's Folder and Copy actions stay enabled during a download. Neither
    // may take focus from the progress window's Cancel button.
    frame(&mut app, &ctx, vec![Action::Up], vec![]);
    app.operation = "download".into();
    let cancel = egui::Id::unique("progress-cancel");
    test_frame(&ctx, Default::default(), |root| {
        root.memory_mut(|m| m.request_focus(cancel));
        app.shell(root);
        assert_eq!(root.memory(|m| m.focused()), Some(cancel));
    });
}

#[test]
fn directions_stay_in_empty_pickers_and_card_menus() {
    let mut app = with_installations(0);
    let ctx = egui::Context::default();
    app.shell_focus = ShellFocus::EnterPage;
    let mut draw = |actions| frame(&mut app, &ctx, actions, vec![]);
    draw(vec![]);
    draw(vec![Action::Accept]);
    assert!(egui::Popup::is_any_open(&ctx));
    let before = ctx.memory(|m| m.focused());
    draw(vec![Action::Down]);
    assert_eq!(ctx.memory(|m| m.focused()), before);
    draw(vec![Action::Back]);

    let mut app = with_installations(1);
    let mut draw = |action| frame(&mut app, &ctx, vec![action], vec![]);
    draw(Action::Next);
    draw(Action::Right);
    let more = draw(Action::Right);
    draw(Action::Accept);
    assert!(egui::Popup::is_any_open(&ctx));
    draw(Action::West);
    assert!(egui::Popup::is_any_open(&ctx));
    draw(Action::Down);
    draw(Action::Down);
    let last = ctx.memory(|m| m.focused()).unwrap();
    draw(Action::Down);
    assert_eq!(ctx.memory(|m| m.focused()), Some(last));
    assert_eq!(draw(Action::Back), more);
    assert_eq!(app.page, Page::Library);
}

#[test]
fn picker_moves_from_the_current_installation_and_returns_focus() {
    let mut app = with_installations(4);
    app.selected_install = 2;
    let ctx = egui::Context::default();
    app.shell_focus = ShellFocus::EnterPage;
    let picker = frame(&mut app, &ctx, vec![], vec![]).unwrap();
    for (direction, expected) in [
        (Action::Up, 1),
        (Action::Down, 2),
        (Action::Down, 3),
        (Action::Down, 3),
    ] {
        frame(&mut app, &ctx, vec![Action::Accept], vec![]);
        assert!(egui::Popup::is_any_open(&ctx));
        frame(&mut app, &ctx, vec![direction], vec![]);
        let back = frame(&mut app, &ctx, vec![Action::Accept], vec![]);
        assert_eq!(app.selected_install, expected);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert_eq!(back, Some(picker));
    }
}

#[test]
fn controller_restores_the_primary_action_after_closing_new_installation() {
    let mut app = with_installations(3);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![Action::Next], vec![]);
    let second = frame(&mut app, &ctx, vec![Action::Down], vec![]).unwrap();
    frame(&mut app, &ctx, vec![Action::West], vec![]);
    assert_eq!(app.page, Page::Install);
    frame(&mut app, &ctx, vec![], vec![]);
    frame(&mut app, &ctx, vec![Action::Back], vec![]);
    assert_eq!(app.page, Page::Library);
    assert_eq!(frame(&mut app, &ctx, vec![], vec![]), Some(second));
    assert_eq!(app.selected_install, 1);
}

#[test]
fn controller_focus_stays_in_content_but_keyboard_tab_can_reach_the_sidebar() {
    let mut app = with_installations(2);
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
