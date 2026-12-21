use super::*;
use eframe::egui::Event as Input;
use std::sync::mpsc;

fn prompt(label: &str, call: bool) -> (App, Context, mpsc::Receiver<()>) {
    let ctx = Context::default();
    setup(&ctx);
    let mut app = App::initialize(None, Page::Bar, None, None);
    app.simulated = call;
    let (reply, rx) = mpsc::channel();
    let _ = ctx.run(RawInput::default(), |ctx| {
        app.show_approval(
            ctx,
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
    ctx.run(
        RawInput {
            screen_rect: Some(window),
            events,
            ..Default::default()
        },
        |ctx| {
            app.poll_approval(ctx, None);
            if app.page == Page::Confirm {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    app.confirm(ui, window.shrink(PAD));
                });
            }
        },
    )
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
    assert_eq!(rx.try_recv(), Ok(()));
    assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(app.page, Page::Bar);
    assert!(app.approval.is_none() && app.in_call());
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
fn escape_expiry_and_an_app_switch_revoke_even_a_pending_tab() {
    for reason in ["escape", "expired", "switched"] {
        let (mut app, ctx, rx) = prompt("Send an email to Alex", false);
        frame(&mut app, &ctx, vec![]);
        let prompt = app.approval.as_mut().unwrap();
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
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected), "{reason}");
        assert_eq!(app.page, Page::Bar);
    }
}

#[test]
fn clicking_the_keycap_or_close_control_still_works() {
    for accept in [false, true] {
        let (mut app, ctx, rx) = prompt("Discard changes", true);
        let size = app.dimensions();
        let pos = pos2(
            if accept {
                PAD + 51.
            } else {
                size.x - PAD - 19.
            },
            size.y * 0.5,
        );
        frame(&mut app, &ctx, vec![Input::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                &mut app,
                &ctx,
                vec![Input::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert_eq!(rx.try_recv().is_ok(), accept);
        assert_eq!(app.page, Page::Bar);
    }
}

#[test]
fn compact_prompt_flips_at_screen_edges_and_preserves_the_target() {
    let screen = vec2(1440., 900.);
    for call in [false, true] {
        for label in ["Delete · draft", &"W".repeat(120), &"x".repeat(1024)] {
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
            let p = app.approval.as_mut().unwrap();
            assert_eq!(p.tip, tip);
            let position = p.position(screen, size);
            assert!(position.x > tip.x && position.y + size.y < tip.y);
            if label.len() < 20 {
                assert!(size.x < 300. && size.y <= 60.);
            } else {
                assert!(size.y < 130. && p.text.rows.len() > 1);
            }
            for x in [0., screen.x - 1.] {
                for y in [0., screen.y - 1.] {
                    p.tip = pos2(x, y);
                    let rect = Rect::from_min_size(p.position(screen, size), size);
                    assert!(Rect::from_min_size(Pos2::ZERO, screen).contains_rect(rect));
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
    app.submit(Command::Text("Delete · draft".into(), Default::default()));
    let job = app.job.as_ref().unwrap();
    let Event::Approval(request) = job.events.recv_timeout(Duration::from_secs(1)).unwrap() else {
        panic!();
    };
    let mut request = Some(request);
    let _ = ctx.run(RawInput::default(), |ctx| {
        app.show_approval(ctx, request.take().unwrap());
    });
    frame(&mut app, &ctx, vec![]);
    let prompt = app.approval.as_ref().unwrap();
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
        .job
        .as_ref()
        .unwrap()
        .events
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
    assert!(matches!(done, Event::Finished(Ok(Outcome::Reply(_)))));
}
