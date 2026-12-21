//! All geometry is in logical points, with the origin at the top left.
//! A canvas supplies native glyph metrics and draws the resulting primitives.
use crate::caption::StyledText;
use eframe::egui::*;

pub(super) const FONT: f32 = 19.;
pub(super) const CODE_FONT: f32 = 16.;
pub(super) const BADGE_FONT: f32 = 11.5;
pub(super) const KERN: f32 = -0.15;
pub(super) const LINE: f32 = 23.;
pub(super) const INK: Color32 = Color32::from_rgb(23, 28, 46);
pub(super) const CODE: Color32 = Color32::from_rgb(59, 48, 173);
pub(super) const TINT: Color32 = Color32::from_rgb(237, 240, 255);
pub(super) const CYAN: Color32 = Color32::from_rgb(18, 214, 235);
pub(super) const SHADOW: Shadow = Shadow {
    offset: [0, 2],
    blur: 7,
    spread: 0,
    color: Color32::from_black_alpha(56),
};

pub(super) struct Badge {
    pub bounds: Rect,
    pub dot: Pos2,
    pub text: Rect,
}

impl Badge {
    pub const HEIGHT: f32 = 25.;
    pub const RADIUS: u8 = 12;
    pub const DOT_RADIUS: f32 = 3.;

    pub fn label(label: &str) -> String {
        format!("RoomKit  ·  {label}")
    }

    pub fn size(width: f32) -> Vec2 {
        vec2(width.ceil() + 26., Self::HEIGHT)
    }

    pub fn new(bounds: Rect, text: Vec2) -> Self {
        let center = bounds.left_center();
        Self {
            bounds,
            dot: center + vec2(10., 0.),
            text: Rect::from_min_size(center + vec2(17., -text.y * 0.5), text),
        }
    }

    pub fn fill() -> Color32 {
        Color32::from_rgba_unmultiplied(14, 23, 43, 247)
    }
    pub fn stroke() -> Stroke {
        Stroke::new(1_f32, Color32::from_rgba_unmultiplied(107, 128, 204, 166))
    }
}

const PAD: Vec2 = vec2(17., 10.);
const WIDTH: f32 = 430.;
const LINES: f32 = 4.;

pub(super) struct Bubble {
    pub bounds: Rect,
    pub clip: Rect,
    pub text: Rect,
}

impl Bubble {
    pub fn wrap_width(available: f32) -> f32 {
        (available - 2. * PAD.x).clamp(1., WIDTH)
    }

    pub fn size(measured: Vec2, width: f32) -> Vec2 {
        vec2(
            (measured.x.ceil() + 2.).min(width),
            measured.y.ceil().clamp(LINE, LINES * LINE),
        ) + 2. * PAD
    }

    pub fn new(origin: Pos2, measured: Vec2, width: f32) -> Self {
        let bounds = Rect::from_min_size(origin, Self::size(measured, width));
        let clip = bounds.shrink2(PAD);
        // Keep wrapping at the original width and scroll from the bottom.
        let height = measured.y.ceil().max(LINE);
        let text = Rect::from_min_size(clip.left_bottom() - vec2(0., height), vec2(width, height));
        Self { bounds, clip, text }
    }

    pub fn radius(&self) -> f32 {
        (self.bounds.height() / 2.).min(22.)
    }
}

pub(super) trait Canvas {
    fn caption(&self, scene: &Scene);
    fn circle(&self, center: Pos2, radius: f32, fill: Color32, stroke: Stroke);
    fn arrow(&self, points: [Pos2; 4], fill: Color32, outline: Stroke, edge: Stroke);
    fn badge(&self, scene: &Scene, text: &str);
}

#[derive(PartialEq)]
pub(super) struct Scene {
    pub frame: Rect,
    pub area: Rect,
    pub caption: StyledText,
    tip: Pos2,
    label: &'static str,
    shared: bool,
    pulse: f32,
}

impl Scene {
    pub fn new(
        tip: Pos2,
        area: Rect,
        caption: StyledText,
        label: &'static str,
        shared: bool,
        pulse: f32,
    ) -> Self {
        // Reserve the whole reply from the first letter. The bar should
        // only move out of its way once, even when the reply keeps growing.
        // Gesture targets may be in the menu bar or Dock, outside the work area.
        let tip = if caption.text.is_empty() {
            tip
        } else {
            area.clamp(tip)
        };
        let frame = if caption.text.is_empty() {
            Rect::from_center_size(tip, vec2(420., 140.))
        } else {
            let left = (tip.x - 40.).clamp(area.left(), (area.right() - 520.).max(area.left()));
            Rect::from_min_size(pos2(left, tip.y - 200.), vec2(520., 400.))
        };
        let offset = -frame.min.to_vec2();
        Self {
            frame,
            area: area.translate(offset),
            tip: tip + offset,
            caption,
            label,
            shared,
            pulse,
        }
    }

    pub fn wrap_width(&self) -> f32 {
        Bubble::wrap_width(self.area.width() - 24.)
    }

    fn badge_above(&self) -> bool {
        self.tip.y > self.area.bottom() - 49.
    }

    pub fn bubble(&self, measured: Vec2) -> Bubble {
        let area = self.area.shrink(12.);
        let width = self.wrap_width();
        let size = Bubble::size(measured, width);
        let x = (self.tip.x - PAD.x).clamp(area.left(), (area.right() - size.x).max(area.left()));
        let above = self.tip.y - if self.badge_above() { 48. } else { 18. } - size.y;
        let y = if above >= area.top() {
            above
        } else {
            self.tip.y + 51.
        };
        let y = y.clamp(area.top(), (area.bottom() - size.y).max(area.top()));
        Bubble::new(pos2(x, y), measured, width)
    }

    pub fn badge(&self, text: Vec2) -> Badge {
        let size = Badge::size(text.x);
        let x = if self.tip.x > self.area.right() - 202. {
            self.tip.x - size.x - 7.
        } else {
            self.tip.x + 19.
        };
        let y = self.tip.y + if self.badge_above() { -37. } else { 17. };
        Badge::new(Rect::from_min_size(pos2(x, y), size), text)
    }

    pub fn paint(&self, canvas: &impl Canvas) {
        if !self.caption.text.is_empty() {
            canvas.caption(self);
        }
        let outline = Color32::from_rgba_unmultiplied(10, 20, 38, 138);
        let (center, radius) = if self.shared {
            (self.tip + vec2(3., 5.), 14.)
        } else {
            (self.tip, 6.)
        };
        if self.shared {
            canvas.circle(
                center,
                radius,
                CYAN.gamma_multiply(0.16),
                Stroke::new(5_f32, outline),
            );
            canvas.circle(
                center,
                radius,
                Color32::TRANSPARENT,
                Stroke::new(2.5_f32, CYAN),
            );
        }
        if self.pulse < 1. {
            canvas.circle(
                center,
                radius + self.pulse * (32. - radius),
                Color32::TRANSPARENT,
                Stroke::new(3_f32, CYAN.gamma_multiply(1. - self.pulse)),
            );
        }
        if !self.shared {
            let offsets = [Vec2::ZERO, vec2(7., 26.), vec2(12., 15.), vec2(24., 12.5)];
            canvas.arrow(
                offsets.map(|d| self.tip + d),
                CYAN,
                Stroke::new(6_f32, outline),
                Stroke::new(3.5_f32, Color32::WHITE),
            );
        }
        if !self.label.is_empty() {
            canvas.badge(self, &Badge::label(self.label));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(tip: Pos2, area: Rect) -> Scene {
        let caption = StyledText {
            text: "Response".into(),
            ..StyledText::default()
        };
        Scene::new(tip, area, caption, "Reply", true, 1.)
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
            let scene = reply(corner, area);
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
        let scene = Scene::new(tip, area, StyledText::default(), "Target", true, 1.);
        assert_eq!(scene.frame.min + scene.tip.to_vec2(), tip);
    }
}
