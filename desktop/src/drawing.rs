//! A freehand drawing: strokes that the model planned on one image, and that are
//! sent one after the other. Each one is checked like any other gesture. Only the
//! ink of the strokes before it is expected.
use crate::action::{Action, Screen};
use roomkit_tools_foreground::stroke::line;
use std::borrow::Cow;

// How far from its line a stroke can change the image, for a broad brush and
// for an application that smooths the line.
const INK: u32 = 24;

/// The strokes to send before this gesture. None unless all are strokes.
pub fn strokes_before(actions: &[Action], index: usize) -> &[Action] {
    if actions.iter().all(|a| matches!(a, Action::Draw { .. })) {
        &actions[..index]
    } else {
        &[]
    }
}

/// Whether one window of the application in front holds the whole stroke. It
/// could otherwise drop something on the trash or on another application. Two
/// windows of the same application can overlap. A composited image does not tell
/// its windows.
pub fn stays_inside(screen: &Screen, action: &Action) -> bool {
    let Action::Draw { points, .. } = action else {
        return true;
    };
    if screen.composited() {
        return true;
    }
    screen.windows.iter().any(|w| {
        points
            .iter()
            .all(|(x, y)| (w.left..w.right).contains(x) && (w.top..w.bottom).contains(y))
    })
}

/// The image that the model saw, with what the last one shows along these
/// strokes. Anything that differs elsewhere is a change.
pub fn with_ink<'a>(planned: &'a Screen, now: &Screen, strokes: &[Action]) -> Cow<'a, Screen> {
    if strokes.is_empty() || !planned.same_display(now) {
        return Cow::Borrowed(planned);
    }
    let (width, height) = planned.pixels.dimensions();
    let mut expected = planned.clone();
    let mut copy = |(x, y): (f64, f64)| {
        // A curve can leave the image between two points.
        let around = |at: f64, end: u32| {
            let at = at.max(0.) as u32;
            at.saturating_sub(INK)..end.min(at.saturating_add(INK + 1))
        };
        for y in around(y, height) {
            for x in around(x, width) {
                expected.pixels.put_pixel(x, y, *now.pixels.get_pixel(x, y));
            }
        }
    };
    for stroke in strokes {
        let Action::Draw { points, curved } = stroke else {
            continue;
        };
        let line = line(points, *curved);
        line.first().copied().map(&mut copy);
        for pair in line.windows(2) {
            let [(ax, ay), (bx, by)] = [pair[0], pair[1]];
            let steps = ((bx - ax).hypot(by - ay) / f64::from(INK)).ceil().max(1.);
            let mut step = 1.;
            while step <= steps {
                let part = step / steps;
                copy((ax + (bx - ax) * part, ay + (by - ay) * part));
                step += 1.;
            }
        }
    }
    Cow::Owned(expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{ActionExt, Change, Surfaces, Window};
    use image::{Rgb, RgbImage};

    fn canvas() -> Screen {
        let window = |id, left, right| Window {
            owner: 7,
            id,
            left,
            top: 50,
            right,
            bottom: 550,
        };
        Screen {
            display: None,
            keyboard_owner: Some(7),
            pixels: RgbImage::from_pixel(1000, 600, Rgb([255, 255, 255])),
            surfaces: Surfaces::Listed,
            windows: vec![window(1, 100, 700), window(2, 700, 900)],
            background: vec![],
            panels: vec![],
        }
    }

    fn stroke(points: &[(u32, u32)]) -> Action {
        Action::Draw {
            points: points.to_vec(),
            curved: false,
        }
    }

    fn paint(screen: &mut Screen, (left, top): (u32, u32), (width, height): (u32, u32)) {
        for y in top..top + height {
            for x in left..left + width {
                screen.pixels.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
    }

    #[test]
    fn a_stroke_stays_in_one_window() {
        let mut screen = canvas();
        assert!(stays_inside(&screen, &stroke(&[(110, 60), (690, 540)])));
        assert!(stays_inside(&screen, &stroke(&[(710, 60)])));
        // Another window, the desktop, and a start outside every window.
        assert!(!stays_inside(&screen, &stroke(&[(110, 60), (710, 60)])));
        assert!(!stays_inside(&screen, &stroke(&[(110, 60), (110, 590)])));
        assert!(!stays_inside(&screen, &stroke(&[(20, 60), (30, 60)])));
        assert!(stays_inside(&screen, &Action::Click { x: 20, y: 60 }));
        // Another board of the same application is behind the first one.
        screen.windows.push(Window {
            id: 3,
            ..screen.windows[0]
        });
        assert!(stays_inside(&screen, &stroke(&[(110, 60), (690, 540)])));
        let mut shared = canvas();
        shared.surfaces = Surfaces::Composited { own: vec![] };
        shared.windows.clear();
        assert!(stays_inside(&shared, &stroke(&[(110, 60), (710, 60)])));
    }

    // Lines of a figure often meet. The ink of the first one covers the start
    // of the second one.
    #[test]
    fn the_ink_of_the_strokes_before_is_no_change_of_the_target() {
        let figure = [
            stroke(&[(200, 200), (400, 200)]),
            stroke(&[(400, 200), (300, 400)]),
        ];
        let planned = canvas();
        let mut now = canvas();
        paint(&mut now, (195, 195), (210, 10));
        let change = |now: &Screen, before: &[Action]| {
            let expected = with_ink(&planned, now, before);
            figure[1].change(&expected, now, None)
        };
        assert_eq!(change(&now, &[]), Some(Change::Target));
        assert_eq!(change(&now, strokes_before(&figure, 1)), None);
        // Something else opened where the second line starts, away from the
        // first one.
        let away = stroke(&[(400, 300), (300, 400)]);
        paint(&mut now, (390, 290), (30, 30));
        let expected = with_ink(&planned, &now, strokes_before(&figure, 1));
        assert_eq!(away.change(&expected, &now, None), Some(Change::Target));
        now.windows[0].left += 10;
        assert_eq!(
            change(&now, strokes_before(&figure, 1)),
            Some(Change::Window)
        );
    }

    #[test]
    fn a_stroke_at_the_edge_and_a_new_display_size_are_handled() {
        let edge = [Action::Draw {
            points: vec![(0, 0), (500, 0), (999, 599)],
            curved: true,
        }];
        let planned = canvas();
        let mut now = canvas();
        paint(&mut now, (0, 0), (500, 3));
        let expected = with_ink(&planned, &now, &edge);
        assert_eq!(expected.pixels.get_pixel(250, 1), &Rgb([0, 0, 0]));
        now.pixels = RgbImage::new(10, 10);
        assert!(matches!(with_ink(&planned, &now, &edge), Cow::Borrowed(_)));
    }

    #[test]
    fn only_a_drawing_has_strokes_before() {
        let clicks = [Action::Click { x: 1, y: 1 }, Action::Click { x: 2, y: 2 }];
        assert!(strokes_before(&clicks, 1).is_empty());
        let mixed = [stroke(&[(1, 1)]), Action::Click { x: 2, y: 2 }];
        assert!(strokes_before(&mixed, 1).is_empty());
        let drawing = [stroke(&[(1, 1)]), stroke(&[(2, 2)])];
        assert_eq!(strokes_before(&drawing, 0), []);
        assert_eq!(strokes_before(&drawing, 1), &drawing[..1]);
    }
}
