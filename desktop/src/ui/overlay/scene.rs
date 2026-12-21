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
const MAX_HEIGHT: f32 = LINES * LINE + 2. * PAD.y;
const BADGE_GAP: f32 = 10.;
const BADGE_OFFSET: f32 = 19.;
const MAX_BADGE_WIDTH: f32 = 183.;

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
    centered_bottom: Option<Pos2>,
    pulse: f32,
}

impl Scene {
    pub fn pointer(tip: Pos2, area: Rect, label: &'static str, shared: bool, pulse: f32) -> Self {
        // A gesture may target the menu bar or Dock outside the work area.
        let frame = Rect::from_center_size(tip, vec2(420., 140.));
        Self {
            frame,
            area: area.translate(-frame.min.to_vec2()),
            caption: StyledText::default(),
            tip: tip - frame.min.to_vec2(),
            label,
            shared,
            pulse,
            centered_bottom: None,
        }
    }

    pub fn reply(
        tip: Pos2,
        area: Rect,
        caption: StyledText,
        label: &'static str,
        bar: Rect,
    ) -> Self {
        let mut scene = Self {
            frame: Rect::NOTHING,
            area,
            caption,
            tip,
            label,
            shared: false,
            pulse: 1.,
            centered_bottom: None,
        };
        scene.frame = scene.place_reply(bar);
        let offset = -scene.frame.min.to_vec2();
        scene.area = area.translate(offset);
        scene.tip += offset;
        scene
    }

    fn place_reply(&mut self, bar: Rect) -> Rect {
        let viewport = vec2(520., 400.);
        // Reserve the maximum visible text and badge from the first letter.
        // Transparent margins of the viewport may safely overlap the bar.
        let bubble = self.bubble(vec2(WIDTH, MAX_HEIGHT)).bounds;
        let badge = self.badge_bounds(vec2(MAX_BADGE_WIDTH, Badge::HEIGHT));
        let halo = Rect::from_center_size(self.tip, Vec2::splat(36.));
        let overlaps = [bubble, badge, halo]
            .iter()
            .any(|rect| rect.intersects(bar.expand(12.)));
        if !self.area.contains(self.tip) || overlaps {
            // Center the stack without drawing a second pointer there.
            let center = self.reply_center(bar, bubble.width());
            let offset = (MAX_HEIGHT - BADGE_GAP - Badge::HEIGHT) * 0.5;
            self.centered_bottom = Some((viewport * 0.5).to_pos2() + vec2(0., offset));
            return Rect::from_center_size(center, viewport);
        }
        let left = (self.tip.x - 40.).clamp(
            self.area.left(),
            (self.area.right() - viewport.x).max(self.area.left()),
        );
        Rect::from_min_size(pos2(left, self.tip.y - viewport.y * 0.5), viewport)
    }

    fn reply_center(&self, bar: Rect, width: f32) -> Pos2 {
        let center = self.area.center();
        let height = MAX_HEIGHT + BADGE_GAP + Badge::HEIGHT;
        let reply = Rect::from_center_size(center, vec2(width, height));
        let avoid = bar.expand(18.);
        if !reply.intersects(avoid) {
            return center;
        }
        // The user may have dragged the input to the middle of the screen.
        let y = if avoid.center().y <= center.y {
            avoid.bottom() + height * 0.5
        } else {
            avoid.top() - height * 0.5
        };
        let inset = (height * 0.5 + 12.).min(self.area.height() * 0.5);
        pos2(
            center.x,
            y.clamp(self.area.top() + inset, self.area.bottom() - inset),
        )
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
        if let Some(bottom) = self.centered_bottom {
            return Bubble::new(bottom - vec2(size.x * 0.5, size.y), measured, width);
        }
        let x = (self.tip.x - PAD.x).clamp(area.left(), (area.right() - size.x).max(area.left()));
        let bottom = self.tip.y - if self.badge_above() { 48. } else { 18. };
        let y = if bottom - MAX_HEIGHT >= area.top() {
            bottom - size.y
        } else {
            self.tip.y + 51.
        };
        let y = y.clamp(area.top(), (area.bottom() - size.y).max(area.top()));
        Bubble::new(pos2(x, y), measured, width)
    }

    pub fn badge(&self, text: Vec2) -> Badge {
        Badge::new(self.badge_bounds(Badge::size(text.x)), text)
    }

    fn badge_bounds(&self, size: Vec2) -> Rect {
        if let Some(bottom) = self.centered_bottom {
            let origin = bottom + vec2(-size.x * 0.5, BADGE_GAP);
            return Rect::from_min_size(origin, size);
        }
        let x = if self.tip.x > self.area.right() - MAX_BADGE_WIDTH - BADGE_OFFSET {
            self.tip.x - size.x - 7.
        } else {
            self.tip.x + BADGE_OFFSET
        };
        let y = self.tip.y + if self.badge_above() { -37. } else { 17. };
        Rect::from_min_size(pos2(x, y), size)
    }

    pub fn paint(&self, canvas: &impl Canvas) {
        if !self.caption.text.is_empty() {
            canvas.caption(self);
        } else {
            self.paint_pointer(canvas);
        }
        if !self.label.is_empty() {
            canvas.badge(self, &Badge::label(self.label));
        }
    }

    fn paint_pointer(&self, canvas: &impl Canvas) {
        let outline = Color32::from_rgba_unmultiplied(10, 20, 38, 138);
        let center = self.tip;
        let radius = if self.shared { 14. } else { 6. };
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
    }
}

#[cfg(test)]
mod tests;
