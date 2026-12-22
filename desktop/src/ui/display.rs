//! Keep OSKV's window on the display it controls, out of a gesture's way.
use super::*;

// Room for the menu bar or the GNOME top bar.
const TOP: f32 = 28.;

/// The controlled display, in the coordinates of OSKV's window. Its origin is
/// not (0, 0) when another monitor sits on the left or above.
#[derive(Clone, Copy)]
pub(super) struct Display {
    pub area: Rect,
    /// Size of one screenshot pixel.
    scale: f32,
}

impl Display {
    /// The shared monitor, or the main one before access is granted.
    pub fn controlled(ctx: &Context) -> Self {
        let points = ctx.pixels_per_point();
        platform::shared_display().map_or_else(
            || Self {
                area: Rect::from_min_size(
                    Pos2::ZERO,
                    ctx.input(|i| i.viewport().monitor_size.unwrap_or(vec2(1024., 768.))),
                ),
                scale: 1.,
            },
            |(area, scale)| Self {
                area: area / points,
                scale: scale / points,
            },
        )
    }

    #[cfg(test)]
    pub fn test(area: Rect, scale: f32) -> Self {
        Self { area, scale }
    }

    pub fn point(&self, (x, y): (u32, u32)) -> Pos2 {
        self.area.min + vec2(x as f32, y as f32) * self.scale
    }

    /// Whether a gesture at this point misses OSKV's window.
    pub fn panel_clear(&self, ctx: &Context, point: (u32, u32)) -> bool {
        ctx.input(|i| i.viewport().outer_rect)
            .is_some_and(|r| !r.expand(4.).contains(self.point(point)))
    }

    /// Top center of the bar until the user moves it.
    pub fn anchor(&self) -> Pos2 {
        pos2(self.area.center().x, self.area.top() + 32.)
    }

    /// Every top-left corner that keeps a window of this size visible.
    pub fn origins(&self, size: Vec2) -> Rect {
        let last = (self.area.max - size).max(self.area.min);
        let top = (self.area.top() + TOP).min(last.y);
        Rect::from_min_max(pos2(self.area.left(), top), last)
    }

    pub fn clamp(&self, origin: Pos2, size: Vec2) -> Pos2 {
        self.origins(size).clamp(origin)
    }

    // Only a gesture target can displace the bar. Replies avoid the input instead.
    pub fn place(&self, size: Vec2, anchor: Pos2, target: Option<Pos2>) -> Pos2 {
        let base = self.clamp(pos2(anchor.x - size.x / 2., anchor.y), size);
        let Some(obstacle) = target else { return base };
        let room = self.origins(size);
        let candidates = [
            base,
            pos2(room.left(), base.y),
            pos2(room.right(), base.y),
            pos2(base.x, room.bottom()),
            pos2(base.x, room.top()),
        ];
        candidates
            .into_iter()
            .find(|&origin| {
                !Rect::from_min_size(origin, size)
                    .expand(38.)
                    .contains(obstacle)
            })
            .unwrap_or(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 1512 × 982 display alone, then on the right of and above another one.
    fn displays() -> [Display; 3] {
        [pos2(0., 0.), pos2(1920., 0.), pos2(-300., -982.)]
            .map(|origin| Display::test(Rect::from_min_size(origin, vec2(1512., 982.)), 1.))
    }

    #[test]
    fn panels_dodge_the_target_without_changing_the_anchor() {
        for display in displays() {
            let anchor = display.anchor();
            for size in [size(Page::Bar), size(Page::Confirm)] {
                let usual = display.place(size, anchor, None);
                assert_eq!(usual.y, display.area.top() + 32.);
                for point in [(756, 60), (850, 100), (345, 840)] {
                    let point = display.point(point);
                    let origin = display.place(size, anchor, Some(point));
                    let panel = Rect::from_min_size(origin, size);
                    assert!(!panel.expand(4.).contains(point));
                    assert!(display.area.contains_rect(panel));
                }
                assert_eq!(display.place(size, anchor, None), usual);
            }
        }
    }

    #[test]
    fn a_bar_left_on_another_monitor_returns_to_the_controlled_display() {
        let [_, right, _] = displays();
        let size = size(Page::Bar);
        let origin = right.place(size, pos2(400., 32.), None);
        assert_eq!(origin, pos2(1920., 32.));
    }

    #[test]
    fn screenshot_points_follow_the_origin_and_scale_of_the_display() {
        // XWayland at 200% with egui at 100%.
        let display = Display::test(Rect::from_min_size(pos2(2880., 0.), vec2(3840., 2160.)), 2.);
        assert_eq!(display.point((100, 50)), pos2(3080., 100.));
    }
}
