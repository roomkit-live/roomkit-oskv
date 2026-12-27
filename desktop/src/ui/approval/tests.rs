use super::*;
use eframe::egui::Event as Input;
use std::sync::mpsc;

fn prompt(label: &str, call: bool) -> (App, Context, mpsc::Receiver<crate::config::Result<()>>) {
    let ctx = Context::default();
    setup(&ctx);
    let mut app = App::initialize(None, Page::Bar, None, None);
    app.call.simulated = call;
    let (reply, rx) = mpsc::channel();
    let _ = run_frame(&ctx, RawInput::default(), |ui| {
        app.show_approval(
            ui,
            Approval {
                label: label.into(),
                pid: None,
                point: Some((540, 486)),
                expires: Instant::now() + crate::session::TIMEOUT,
                reply: reply.clone(),
            },
        );
    });
    (app, ctx, rx)
}

fn frame(app: &mut App, ctx: &Context, events: Vec<Input>) -> FullOutput {
    let window = Rect::from_min_size(Pos2::ZERO, app.dimensions());
    run_frame(
        ctx,
        RawInput {
            screen_rect: Some(window),
            events,
            ..Default::default()
        },
        |ui| {
            app.poll_approval(ctx, None);
            if app.page == Page::Confirm {
                CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                    app.confirm(ui, window.shrink(PAD));
                });
            }
        },
    )
}

// The prompt appears, and the person has the time to read it.
fn read(app: &mut App, ctx: &Context) {
    frame(app, ctx, vec![]);
    read_on(app, ctx);
}

fn read_on(app: &mut App, ctx: &Context) {
    frame(app, ctx, vec![]);
    assert!(app.turn.approval.as_ref().unwrap().tab == Tab::TooSoon);
    wait(app);
    frame(app, ctx, vec![]);
    assert!(app.turn.approval.as_ref().unwrap().tab == Tab::Ready);
}

fn wait(app: &mut App) {
    let prompt = app.turn.approval.as_mut().unwrap();
    for since in [&mut prompt.shown, &mut prompt.tab_up_since] {
        *since = since.map(|at| at.checked_sub(READING).unwrap());
    }
}

fn key(key: Key, pressed: bool, repeat: bool, modifiers: Modifiers) -> Input {
    Input::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat,
        modifiers,
    }
}

#[test]
fn approval_needs_one_new_unmodified_tab_stroke() {
    let (mut app, ctx, rx) = prompt("Delete · draft", true);
    let down = key(Key::Tab, true, false, Modifiers::NONE);
    let up = key(Key::Tab, false, false, Modifiers::NONE);
    // A held Tab, auto-repeat, Shift-Tab and Enter cannot release input.
    frame(&mut app, &ctx, vec![down.clone()]);
    frame(
        &mut app,
        &ctx,
        vec![key(Key::Tab, true, true, Modifiers::NONE), up.clone()],
    );
    read_on(&mut app, &ctx);
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::Tab, true, false, Modifiers::SHIFT),
            up.clone(),
            key(Key::Enter, true, false, Modifiers::NONE),
        ],
    );
    frame(&mut app, &ctx, vec![down]);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    frame(&mut app, &ctx, vec![up.clone()]);
    frame(&mut app, &ctx, vec![up]);
    assert_eq!(rx.try_recv(), Ok(Ok(())));
    assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(app.page, Page::Bar);
    assert!(app.turn.approval.is_none() && app.in_call());
}

#[test]
fn queued_shortcuts_are_scoped_to_the_visible_request() {
    let mut tab = Tab::Ready;
    let press = |id, state| GlobalHotKeyEvent { id, state };
    for (id, state) in [
        (1, HotKeyState::Pressed),
        (1, HotKeyState::Released),
        (2, HotKeyState::Released),
    ] {
        tab.shortcut(press(id, state), Some(2), Some(3));
    }
    assert!(tab == Tab::Ready);
    tab.shortcut(press(2, HotKeyState::Pressed), Some(2), Some(3));
    tab.shortcut(press(2, HotKeyState::Released), Some(2), Some(3));
    assert!(tab == Tab::Accepted);
    tab.shortcut(press(3, HotKeyState::Pressed), Some(2), Some(3));
    assert!(tab == Tab::Cancelled);
}

#[test]
fn a_tab_held_in_the_application_cannot_approve_the_prompt_that_follows() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let (mut tab, mut up) = (Tab::TooSoon, None);
    // The key repeats, goes up at 300 ms, and the shortcut thread reports it
    // late.
    tab.settle(true, false, &mut up, at(290));
    tab.settle(false, false, &mut up, at(305));
    tab.update(true);
    tab.settle(false, false, &mut up, at(340));
    tab.update(false);
    assert!(tab == Tab::TooSoon);
    tab.settle(false, false, &mut up, at(804));
    assert!(tab == Tab::TooSoon);
    tab.settle(false, false, &mut up, at(805));
    assert!(tab == Tab::Ready);
    // It never undoes a stroke in progress.
    tab.update(true);
    tab.settle(true, true, &mut up, at(900));
    assert!(tab == Tab::Pressed);
}

#[test]
fn a_tab_that_belongs_to_what_the_person_was_typing_cannot_approve() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let (mut tab, mut up) = (Tab::TooSoon, None);
    // A whole stroke, before anyone could read the prompt.
    tab.settle(false, false, &mut up, at(0));
    tab.update(true);
    tab.settle(true, false, &mut up, at(180));
    tab.update(false);
    // Other keys follow for longer than the prompt takes to read.
    for ms in (200..1000).step_by(100) {
        tab.settle(false, true, &mut up, at(ms));
        assert!(tab == Tab::TooSoon, "{ms} ms");
        tab.update(true);
        tab.update(false);
    }
    tab.settle(false, false, &mut up, at(1000));
    assert!(tab == Tab::Ready);
}

#[test]
fn keys_typed_in_the_prompt_put_the_answer_off() {
    let (mut app, ctx, rx) = prompt("Delete · draft", false);
    frame(&mut app, &ctx, vec![]);
    wait(&mut app);
    let letter = key(Key::A, true, false, Modifiers::NONE);
    let down = key(Key::Tab, true, false, Modifiers::NONE);
    let up = key(Key::Tab, false, false, Modifiers::NONE);
    frame(&mut app, &ctx, vec![letter]);
    frame(&mut app, &ctx, vec![down.clone()]);
    frame(&mut app, &ctx, vec![up.clone()]);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    read_on(&mut app, &ctx);
    frame(&mut app, &ctx, vec![down]);
    frame(&mut app, &ctx, vec![up]);
    assert_eq!(rx.try_recv(), Ok(Ok(())));
}

#[test]
fn a_prompt_that_takes_the_focus_ignores_the_repeats_of_a_held_tab() {
    let (mut app, ctx, rx) = prompt("Send an email to Alex", false);
    frame(&mut app, &ctx, vec![]);
    let window = Rect::from_min_size(Pos2::ZERO, app.dimensions());
    let mut run = |focused, events| {
        let input = RawInput {
            screen_rect: Some(window),
            focused,
            events,
            ..Default::default()
        };
        let _ = run_frame(&ctx, input, |ui| {
            app.poll_approval(&ctx, None);
            if app.page == Page::Confirm {
                CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                    app.confirm(ui, window.shrink(PAD));
                });
            }
        });
    };
    // egui never saw this key go down. Its first repeat looks like a stroke.
    run(false, vec![]);
    run(true, vec![]);
    run(true, vec![key(Key::Tab, true, false, Modifiers::NONE)]);
    run(true, vec![key(Key::Tab, false, false, Modifiers::NONE)]);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    // The next stroke is the user's answer.
    read_on(&mut app, &ctx);
    frame(
        &mut app,
        &ctx,
        vec![key(Key::Tab, true, false, Modifiers::NONE)],
    );
    frame(
        &mut app,
        &ctx,
        vec![key(Key::Tab, false, false, Modifiers::NONE)],
    );
    assert_eq!(rx.try_recv(), Ok(Ok(())));
}

#[test]
fn a_prompt_without_the_keyboard_is_never_ready_even_if_egui_reports_focus() {
    let (mut app, ctx, _rx) = prompt("Send an email to Alex", false);
    read(&mut app, &ctx);
    let prompt = app.turn.approval.as_mut().unwrap();
    ctx.input(|input| {
        assert!(input.focused);
        prompt.local_keys(input, false);
        assert!(prompt.tab == Tab::TooSoon);
        prompt.tab = Tab::Pressed;
        prompt.local_keys(input, false);
        assert!(prompt.tab == Tab::TooSoon);
        prompt.local_keys(input, true);
        assert!(prompt.tab == Tab::TooSoon, "it needs a quiet key");
    });
}

#[test]
fn escape_expiry_and_an_app_switch_revoke_even_a_pending_tab() {
    for reason in ["escape", "expired", "switched"] {
        let (mut app, ctx, rx) = prompt("Send an email to Alex", false);
        frame(&mut app, &ctx, vec![]);
        let prompt = app.turn.approval.as_mut().unwrap();
        prompt.tab = Tab::Accepted;
        match reason {
            "expired" => {
                prompt.request.expires = Instant::now();
                app.poll_approval(&ctx, None);
            }
            "switched" => {
                prompt.request.pid = Some(10);
                app.poll_approval(&ctx, Some(11));
            }
            _ => {
                frame(
                    &mut app,
                    &ctx,
                    vec![key(Key::Escape, true, false, Modifiers::NONE)],
                );
            }
        }
        // The task learns why, and decides whether it goes on.
        if reason == "switched" {
            assert_eq!(rx.try_recv(), Ok(Err(crate::session::FOCUS)));
        }
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected), "{reason}");
        assert_eq!(app.page, Page::Bar);
    }
}

#[test]
fn nobody_approves_a_prompt_that_they_cannot_see() {
    let down = key(Key::Tab, true, false, Modifiers::NONE);
    let up = key(Key::Tab, false, false, Modifiers::NONE);
    let (mut app, ctx, rx) = prompt("Send an email to Alex", false);
    // It opens on another desktop than the one of the person.
    app.hidden = true;
    for events in [vec![], vec![down.clone()], vec![up.clone()]] {
        frame(&mut app, &ctx, events);
        assert!(app.turn.approval.as_ref().unwrap().tab == Tab::Hidden);
    }
    app.hidden = false;
    read(&mut app, &ctx);
    // It goes out of sight in the middle of the answer.
    frame(&mut app, &ctx, vec![down.clone()]);
    app.hidden = true;
    frame(&mut app, &ctx, vec![up.clone()]);
    app.hidden = false;
    frame(&mut app, &ctx, vec![up.clone()]);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    // Back on screen, it takes the time to read it again.
    read_on(&mut app, &ctx);
    frame(&mut app, &ctx, vec![down]);
    frame(&mut app, &ctx, vec![up]);
    assert_eq!(rx.try_recv(), Ok(Ok(())));
}

#[test]
fn a_prompt_that_goes_out_of_sight_stays_cancelled() {
    let (mut app, ctx, rx) = prompt("Delete · draft", false);
    read(&mut app, &ctx);
    app.turn.approval.as_mut().unwrap().tab = Tab::Cancelled;
    app.hidden = true;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(app.page, Page::Bar);
}

#[test]
fn clicking_the_keycap_or_close_control_still_works() {
    let click = |app: &mut App, ctx: &Context, pos: Pos2| {
        frame(app, ctx, vec![Input::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![Input::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
    };
    for accept in [false, true] {
        let (mut app, ctx, rx) = prompt("Discard changes", true);
        let size = app.dimensions();
        let (approve, close) = (PAD + 51., size.x - PAD - 19.);
        frame(&mut app, &ctx, vec![]);
        if accept {
            // The prompt can appear under a click meant for something else.
            click(&mut app, &ctx, pos2(approve, size.y * 0.5));
            assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
            wait(&mut app);
        }
        // Closing never waits.
        let x = if accept { approve } else { close };
        click(&mut app, &ctx, pos2(x, size.y * 0.5));
        assert_eq!(rx.try_recv().is_ok(), accept);
        assert_eq!(app.page, Page::Bar);
    }
}

#[test]
fn compact_prompt_flips_at_screen_edges_and_preserves_the_target() {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.));
    let display = Display::test(screen, 1.);
    for call in [false, true] {
        for label in [
            "Delete · draft",
            "Press cmd+return in Mail\nDelete · spam",
            &"W".repeat(120),
            &"x".repeat(1024),
        ] {
            let (mut app, ctx, _rx) = prompt(label, call);
            let size = app.dimensions();
            let tip = pos2(540., 486.);
            let output = frame(&mut app, &ctx, vec![]);
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|shape| matches!(&shape.shape,Shape::Text(t) if t.galley.text() == label))
            );
            let p = app.turn.approval.as_mut().unwrap();
            assert_eq!(p.tip, tip);
            let position = p.position(&display, size);
            assert!(position.x > tip.x && position.y + size.y < tip.y);
            if label.len() < 20 {
                assert!(size.x < 300. && size.y <= 60.);
            } else {
                assert!(size.y < 130. && p.text.rows.len() > 1);
            }
            for x in [0., screen.right() - 1.] {
                for y in [0., screen.bottom() - 1.] {
                    p.tip = pos2(x, y);
                    let rect = Rect::from_min_size(p.position(&display, size), size);
                    assert!(screen.contains_rect(rect));
                    assert!(!rect.expand(4.).contains(p.tip));
                }
            }
        }
    }
}

#[test]
fn a_demo_request_uses_the_same_keyboard_path_without_global_keys() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let ctx = Context::default();
    setup(&ctx);
    app.submit(Command::typed("Delete · draft"));
    let job = app.turn.job.as_ref().unwrap();
    let Event::Approval(request) = job.events.recv_timeout(Duration::from_secs(1)).unwrap() else {
        panic!();
    };
    let mut request = Some(request);
    let _ = run_frame(&ctx, RawInput::default(), |ui| {
        app.show_approval(ui, request.take().unwrap());
    });
    read(&mut app, &ctx);
    let prompt = app.turn.approval.as_ref().unwrap();
    assert!(prompt.approve.is_none() && prompt.cancel.is_none());
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::Tab, true, false, Modifiers::NONE),
            key(Key::Tab, false, false, Modifiers::NONE),
        ],
    );
    assert_eq!(app.page, Page::Bar);
    let done = app
        .turn
        .job
        .as_ref()
        .unwrap()
        .events
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    assert!(matches!(done, Event::Finished(Ok(Outcome::Reply(_)))));
}
