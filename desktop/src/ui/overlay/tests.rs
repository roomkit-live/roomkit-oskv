use super::*;
use crate::ui::{run_frame, theme::setup};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
struct Frames {
    pointer: Option<Rect>,
    reply: Option<Rect>,
}

struct TestHost {
    mouse: Rc<Cell<Option<Pos2>>>,
    frames: Rc<Cell<Option<Frames>>>,
    available: bool,
}

impl Host for TestHost {
    fn mouse(&self) -> Option<Pos2> {
        self.mouse.get()
    }
    fn area(&self, _: Pos2) -> Option<Rect> {
        Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.)))
    }
    fn present(&mut self, _: &Context, pointer: Option<Scene>, reply: Option<Scene>) -> bool {
        self.frames.set(Some(Frames {
            pointer: pointer.map(|scene| scene.frame),
            reply: reply.map(|scene| scene.frame),
        }));
        self.available
    }
    fn hide(&mut self) {
        self.frames.set(None);
    }
}

fn app_with_host(host: TestHost) -> App {
    let mut app = App::initialize(None, Page::Bar, None, None);
    app.cursor = Some(Cursor {
        host: Box::new(host),
        pointer: Pointer::default(),
        reply_anchor: None,
    });
    app.caption.append("Hello");
    app.caption.advance(Instant::now(), false);
    app
}

#[test]
fn a_floating_reply_stays_put_without_growing_the_bar_or_following_the_mouse() {
    let ctx = Context::default();
    let mouse = Rc::new(Cell::new(Some(pos2(490., 340.))));
    let overlay = Rc::new(Cell::new(None));
    let mut app = app_with_host(TestHost {
        mouse: mouse.clone(),
        frames: overlay.clone(),
        available: true,
    });
    assert_eq!(app.caption.visible(), "H");
    assert!(app.update_overlay(&ctx, false).is_none());
    let frame = overlay.get().unwrap().reply.unwrap();
    assert!(frame.contains(mouse.get().unwrap()));
    assert_eq!(
        overlay.get().unwrap().pointer.unwrap().center(),
        mouse.get().unwrap()
    );
    mouse.set(Some(pos2(1310., 670.)));
    app.caption.finish("Hello, world!".into(), false);
    app.caption.advance(Instant::now(), true);
    assert!(app.update_overlay(&ctx, true).is_none());
    assert_eq!(app.dimensions(), crate::ui::size(Page::Bar));
    let frames = overlay.get().unwrap();
    assert_eq!(frames.reply, Some(frame));
    assert_eq!(frames.pointer.unwrap().center(), mouse.get().unwrap());
    app.caption.clear();
    assert!(app.update_overlay(&ctx, true).is_none());
    assert!(overlay.get().is_none());
    assert!(app.cursor.as_ref().unwrap().pointer.position.is_none());
}

#[test]
fn losing_the_mouse_does_not_leave_a_stale_halo_or_close_the_reply() {
    let ctx = Context::default();
    let mouse = Rc::new(Cell::new(None));
    let frames = Rc::new(Cell::new(None));
    let mut app = app_with_host(TestHost {
        mouse: mouse.clone(),
        frames: frames.clone(),
        available: true,
    });
    for sample in [None, Some(pos2(890., 78.)), None, Some(pos2(44., 310.))] {
        mouse.set(sample);
        assert!(app.update_overlay(&ctx, false).is_none());
        let current = frames.get().unwrap();
        assert_eq!(current.pointer.map(|r| r.center()), sample);
        assert_eq!(current.reply.unwrap().center(), pos2(720., 450.));
    }
}

#[test]
fn only_a_gesture_can_take_the_pointer_away_from_the_mouse() {
    let target = pos2(500., 200.);
    let mouse = pos2(102., 95.);
    let mut pointer = Pointer {
        motion: Some(Motion {
            start: mouse,
            end: target,
            since: Instant::now(),
            label: "Target",
            clicked: false,
        }),
        ..Pointer::default()
    };
    assert_eq!(
        pointer.advance(None, Phase::Reviewing, true),
        Some((target, "", 1.))
    );
    for phase in [Phase::Listening, Phase::Working, Phase::Replying] {
        assert_eq!(pointer.advance(Some(mouse), phase, true).unwrap().0, mouse);
        assert!(pointer.shared);
        assert!(pointer.advance(None, phase, true).is_none());
    }
}

#[test]
fn a_failed_window_falls_back_in_the_same_frame() {
    let ctx = Context::default();
    setup(&ctx);
    let overlay = Rc::new(Cell::new(None));
    let mut app = app_with_host(TestHost {
        mouse: Rc::default(),
        frames: overlay.clone(),
        available: false,
    });
    let _ = run_frame(&ctx, RawInput::default(), |ui| {
        assert!(app.update_overlay(ui, false).is_some());
        assert!(overlay.get().is_none());
        assert!(app.cursor.is_none());
        assert_eq!(app.caption.visible(), "H");
    });
}

#[test]
fn only_an_upcoming_move_prepares_the_halo_before_dispatch() {
    assert!(!glide(0.04, true, false).1);
    assert_eq!(glide(0.10, true, false), (1., true));
    assert!(!glide(0.09, true, false).1);
    assert_eq!(glide(1., false, false), (1., false));
    assert_eq!(glide(0., true, true), (1., true));
    assert_eq!(glide(0., false, true), (1., false));
}

#[test]
fn native_pointer_can_leave_and_rejoin_a_gesture_target() {
    let tip = Pos2::new(756., 491.);
    let near = Pos2::new(756.5, 490.5);
    let edge = Pos2::new(756., 503.);
    let away = Pos2::new(602., 540.);
    assert!(share_pointer(tip, tip, false));
    assert!(share_pointer(tip, edge, true));
    assert!(!share_pointer(tip, away, true));
    assert!(!share_pointer(tip, edge, false));
    assert!(share_pointer(tip, near, false));
}

#[test]
fn replying_over_the_input_does_not_move_the_bar() {
    let ctx = Context::default();
    let screen = vec2(1440., 900.);
    let bar = Rect::from_min_size(pos2(552., 32.), crate::ui::size(Page::Bar));
    let overlay = Rc::new(Cell::new(None));
    let mut app = app_with_host(TestHost {
        mouse: Rc::new(Cell::new(Some(bar.center()))),
        frames: overlay.clone(),
        available: true,
    });
    app.previous_size = bar.size();
    app.bar_pos = Some(bar.min);
    let mut input = RawInput::default();
    let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
    viewport.monitor_size = Some(screen);
    viewport.outer_rect = Some(bar);
    let frame = run_frame(&ctx, input, |ui| {
        assert!(app.update_overlay(ui, false).is_none());
        app.layout(ui, 0.);
    });
    assert_eq!(
        overlay.get().unwrap().reply.unwrap().center(),
        (screen * 0.5).to_pos2()
    );
    assert!(
        !frame.viewport_output[&ViewportId::ROOT]
            .commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::OuterPosition(pos) if *pos != bar.min))
    );
}

#[test]
fn listening_follows_the_mouse_including_over_the_bar() {
    let ctx = Context::default();
    let frame = Rc::new(Cell::new(None));
    let mouse = Rc::new(Cell::new(Some(pos2(472., 110.))));
    let mut app = app_with_host(TestHost {
        mouse: mouse.clone(),
        frames: frame.clone(),
        available: true,
    });
    app.voice();
    assert!(app.call.simulated);
    for position in [pos2(472., 110.), pos2(470., 64.), pos2(1100., 620.)] {
        mouse.set(Some(position));
        assert!(app.update_overlay(&ctx, false).is_none());
        assert_eq!(frame.get().unwrap().pointer.unwrap().center(), position);
    }
    app.caption.append("Reply");
    app.caption.advance(Instant::now(), true);
    app.update_overlay(&ctx, false);
    mouse.set(Some(pos2(270., 270.)));
    app.update_overlay(&ctx, false);
    let reading = frame.get().unwrap();
    assert!(reading.reply.is_some());
    assert_eq!(reading.pointer.unwrap().center(), mouse.get().unwrap());
    app.caption.clear();
    app.update_overlay(&ctx, false);
    assert!(frame.get().unwrap().reply.is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn a_captured_pointer_does_not_cover_the_next_scroll_target() {
    let ctx = Context::default();
    let shown = Rc::new(Cell::new(None));
    let mut app = app_with_host(TestHost {
        mouse: Rc::new(Cell::new(Some(pos2(1050., 700.)))),
        frames: shown.clone(),
        available: true,
    });
    app.voice();
    app.update_overlay(&ctx, false);
    assert!(shown.get().is_some());
    app.video = Some(crate::frames::LiveScreen::produce(|| Ok(None)));
    app.update_overlay(&ctx, false);
    assert!(shown.get().is_none());
    app.video = None;
    app.update_overlay(&ctx, false);
    assert!(shown.get().is_some());
}

#[test]
fn the_pointer_leaves_its_target_to_follow_a_stroke() {
    let (start, along) = (pos2(20., 20.), pos2(60., 40.));
    let motion = |clicked| Motion {
        start,
        end: start,
        since: Instant::now(),
        label: "Target",
        clicked,
    };
    let mut pointer = Pointer {
        motion: Some(motion(false)),
        ..Pointer::default()
    };
    let shown = |pointer: &mut Pointer| {
        let shown = pointer.advance(Some(along), Phase::Approaching, true);
        shown.unwrap().0
    };
    assert_eq!(shown(&mut pointer), start);
    pointer.follow_mouse();
    assert_eq!(shown(&mut pointer), along);
}
