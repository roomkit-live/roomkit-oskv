use super::*;

fn reply(tip: Pos2, area: Rect, bar: Rect) -> Scene {
    let caption = StyledText {
        text: "Response".into(),
        ..StyledText::default()
    };
    Scene::reply(tip, area, caption, "Reply", bar)
}

#[test]
fn the_bubble_and_badge_fit_at_each_corner_of_an_offset_monitor() {
    let area = Rect::from_min_size(pos2(1920., 28.), vec2(1280., 720.));
    for corner in [
        area.left_top(),
        area.right_top(),
        area.left_bottom(),
        area.right_bottom(),
    ] {
        let scene = reply(corner, area, Rect::NOTHING);
        let bubble = scene.bubble(vec2(430., 8. * LINE));
        let badge = scene.badge(vec2(130., 14.)).bounds;
        let viewport = Rect::from_min_size(Pos2::ZERO, scene.frame.size());
        assert!(viewport.contains_rect(bubble.bounds));
        assert!(viewport.contains_rect(badge));
        assert!(scene.area.shrink(12.).contains_rect(bubble.bounds));
        assert!(scene.area.contains_rect(badge));
        assert!(!bubble.bounds.intersects(badge));
    }
}

#[test]
fn short_text_hugs_its_contents_and_growth_keeps_the_same_anchor() {
    let scene = reply(
        pos2(300., 350.),
        Rect::from_min_size(Pos2::ZERO, vec2(1024., 768.)),
        Rect::NOTHING,
    );
    let short = scene.bubble(vec2(86., LINE));
    let long = scene.bubble(vec2(430., 7. * LINE));
    assert_eq!(short.bounds.size(), vec2(122., 43.));
    assert_eq!(short.bounds.left_bottom(), long.bounds.left_bottom());
    assert_eq!(long.clip.top() - long.text.top(), 3. * LINE);
    assert_eq!(long.clip.bottom(), long.text.bottom());
}

#[test]
fn a_menu_target_is_not_shifted_into_the_work_area() {
    let area = Rect::from_min_size(pos2(0., 30.), vec2(1024., 720.));
    let tip = pos2(90., 12.);
    let scene = Scene::pointer(tip, area, "Target", true, 1.);
    assert_eq!(scene.frame.min + scene.tip.to_vec2(), tip);
}

#[test]
fn only_the_pointer_draws_a_halo_and_centers_it_on_the_mouse() {
    #[derive(Default)]
    struct Probe(std::cell::Cell<Option<Pos2>>);
    impl Canvas for Probe {
        fn caption(&self, _: &Scene) {}
        fn badge(&self, _: &Scene, _: &str) {}
        fn arrow(&self, _: [Pos2; 4], _: Color32, _: Stroke, _: Stroke) {
            panic!("the native cursor already provides the arrow");
        }
        fn circle(&self, center: Pos2, _: f32, _: Color32, _: Stroke) {
            self.0.set(Some(center));
        }
    }

    let area = Rect::from_min_size(pos2(-1440., 28.), vec2(1440., 900.));
    let mouse = pos2(-372.5, 312.5);
    let canvas = Probe::default();
    let pointer = Scene::pointer(mouse, area, "", true, 1.);
    pointer.paint(&canvas);
    assert_eq!(
        canvas.0.take().unwrap() + pointer.frame.min.to_vec2(),
        mouse
    );
    reply(mouse, area, Rect::NOTHING).paint(&canvas);
    assert!(canvas.0.get().is_none());
}

#[test]
fn the_centered_reply_stays_clear_of_a_manually_moved_input() {
    let area = Rect::from_min_size(pos2(0., 28.), vec2(1366., 740.));
    for y in [65., 375., 420.] {
        let bar = Rect::from_center_size(
            pos2(area.center().x, y),
            crate::ui::size(crate::ui::Page::Bar),
        );
        let scene = reply(bar.center(), area, bar);
        let offset = scene.frame.min.to_vec2();
        let badge = scene.badge(vec2(130., 14.)).bounds.translate(offset);
        assert!(!badge.intersects(bar));
        assert_eq!(badge.center().x, area.center().x);
        for measured in [vec2(36., LINE), vec2(WIDTH, 7. * LINE)] {
            let bubble = scene.bubble(measured).bounds.translate(offset);
            assert!(area.contains_rect(bubble));
            assert_eq!(bubble.center().x, area.center().x);
            assert_eq!(bubble.bottom() + BADGE_GAP, badge.top());
            assert!(!bubble.intersects(bar));
        }
    }
}

#[test]
fn transparent_margins_do_not_push_the_reply_away_from_the_mouse() {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.));
    let bar = Rect::from_min_size(pos2(552., 32.), vec2(337., 70.));
    let tip = pos2(720., 280.);
    let scene = reply(tip, area, bar);
    assert!(scene.frame.intersects(bar));
    assert!(scene.centered_bottom.is_none());
    assert_eq!(scene.tip + scene.frame.min.to_vec2(), tip);
}

#[test]
fn growing_text_near_the_top_stays_below_the_pointer() {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.));
    let scene = reply(pos2(100., 120.), area, Rect::NOTHING);
    let first = scene.bubble(vec2(10., LINE)).bounds;
    let last = scene.bubble(vec2(WIDTH, 6. * LINE)).bounds;
    assert!(first.top() > scene.tip.y);
    assert_eq!(first.top(), last.top());
}
