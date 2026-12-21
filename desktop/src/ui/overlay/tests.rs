use super::*;
use crate::ui::theme::setup;
use std::{cell::Cell, rc::Rc};

struct TestHost {
    mouse: Rc<Cell<Pos2>>,
    visible: Rc<Cell<bool>>,
    available: bool,
}

impl Host for TestHost {
    fn mouse(&self) -> Option<Pos2> {
        Some(self.mouse.get())
    }
    fn area(&self, _: Pos2) -> Option<Rect> {
        Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.)))
    }
    fn present(&mut self, _: &Context, _: Scene) -> bool {
        self.visible.set(true);
        self.available
    }
    fn hide(&mut self) {
        self.visible.set(false);
    }
}

fn app_with_host(host: TestHost) -> App {
    let mut app = App::initialize(None, Page::Bar, None, None);
    app.cursor = Some(Cursor {
        host: Box::new(host),
        pointer: Pointer::default(),
        bounds: None,
    });
    app.caption.append("Hello");
    app.caption.advance(Instant::now(), false);
    app
}

#[test]
fn a_floating_reply_stays_put_without_growing_the_bar_or_following_the_mouse() {
    let ctx = Context::default();
    let mouse = Rc::new(Cell::new(pos2(490., 340.)));
    let visible = Rc::new(Cell::new(false));
    let mut app = app_with_host(TestHost {
        mouse: mouse.clone(),
        visible: visible.clone(),
        available: true,
    });
    assert_eq!(app.caption.visible(), "H");
    assert!(app.update_overlay(&ctx, false).is_none());
    assert!(visible.get());
    let frame = app.cursor.as_ref().unwrap().caption_bounds().unwrap();
    assert!(frame.contains(mouse.get()));
    mouse.set(pos2(1310., 670.));
    app.caption.finish("Hello, world!".into(), false);
    app.caption.advance(Instant::now(), true);
    assert!(app.update_overlay(&ctx, true).is_none());
    assert_eq!(app.dimensions(), crate::ui::size(Page::Bar));
    let cursor = app.cursor.as_ref().unwrap();
    assert_eq!(cursor.caption_bounds(), Some(frame));
    assert!(!cursor.pointer.shared);
    app.caption.clear();
    assert!(app.update_overlay(&ctx, true).is_none());
    assert!(!visible.get());
    assert!(app.cursor.as_ref().unwrap().caption_bounds().is_none());
}

#[test]
fn a_failed_window_falls_back_in_the_same_frame() {
    let ctx = Context::default();
    setup(&ctx);
    let visible = Rc::new(Cell::new(false));
    let mut app = app_with_host(TestHost {
        mouse: Rc::default(),
        visible: visible.clone(),
        available: false,
    });
    let _ = ctx.run(RawInput::default(), |ctx| {
        assert!(app.update_overlay(ctx, false).is_some());
        assert!(!visible.get());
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
fn native_pointer_can_leave_and_rejoin_a_stationary_caption() {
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
