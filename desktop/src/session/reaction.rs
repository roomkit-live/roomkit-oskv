//! Whether the screen reacted to a gesture or during a wait. It only tells the
//! model: from the same image and the same history, it would give the same
//! answer again. This never authorizes an input.
use super::plan::{TOLERANCE, changes};
use crate::{
    action::{Action, ActionExt, Screen},
    frames::Frame,
};
use std::{ops::Range, sync::Arc};

// The widest caret. It blinks while nothing else changes.
const CARET: u32 = 3;

/// A gesture that was sent, and the image that it was planned on.
pub(super) struct Reaction {
    pub before: Arc<Frame>,
    pub action: Action,
}

impl Reaction {
    pub fn missing(&self, after: &Frame) -> bool {
        unchanged(&self.before, after, &self.action)
    }
}

/// Only what is certain: the same windows and panels, and the same pixels where
/// the gesture acts, except a caret.
pub(super) fn unchanged(before: &Frame, after: &Frame, action: &Action) -> bool {
    let (old, new) = (&before.screen, &after.screen);
    if before.pid != after.pid || !old.same_surfaces(new) {
        return false;
    }
    // The console in front can go on while its launcher has yet to open.
    if action.leaves_window() {
        return true;
    }
    let (mut left, mut right, mut count) = (u32::MAX, 0, 0);
    for (columns, lines) in place(before, action) {
        for (x, _) in changes(old, new, columns, lines) {
            (left, right, count) = (left.min(x), right.max(x + 1), count + 1);
            // One typed character can be as thin as a caret.
            if matches!(action, Action::Type { .. }) || right - left > CARET || count > TOLERANCE {
                return false;
            }
        }
    }
    true
}

// Another application can keep moving behind, such as a terminal. Keys go to an
// open launcher or to the application in front, and a click to the window under
// it. Compare the whole screen when that is not known.
fn place(frame: &Frame, action: &Action) -> Vec<(Range<u32>, Range<u32>)> {
    let Screen {
        windows, pixels, ..
    } = &frame.screen;
    let front = || windows.iter().collect::<Vec<_>>();
    let areas = match action.point() {
        Some(point) if frame.screen.target(Some(point)).is_some() => front(),
        Some(_) => vec![],
        None => match frame.screen.keyboard_panel() {
            Some(panel) => vec![panel],
            None if frame.screen.keyboard_owner == Some(frame.pid) => front(),
            None => vec![],
        },
    };
    let (width, height) = pixels.dimensions();
    if areas.is_empty() {
        return vec![(0..width, 0..height)];
    }
    let inside = |from: u32, to: u32, end: u32| from.min(end)..to.min(end);
    areas
        .into_iter()
        .map(|w| {
            (
                inside(w.left, w.right, width),
                inside(w.top, w.bottom, height),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Surfaces, Window};
    use image::{Rgb, RgbImage};
    use std::time::Instant;

    const LAUNCHER: i32 = 7;

    fn window(owner: i32, id: u32, (left, top, right, bottom): (u32, u32, u32, u32)) -> Window {
        Window {
            owner,
            id,
            left,
            top,
            right,
            bottom,
        }
    }

    // A window over a terminal of another application.
    fn frame() -> Frame {
        Frame {
            number: 1,
            pid: 15,
            started: Instant::now(),
            screen: Screen {
                display: None,
                keyboard_owner: Some(15),
                pixels: RgbImage::from_pixel(400, 300, Rgb([240; 3])),
                surfaces: Surfaces::Listed,
                windows: vec![window(15, 1, (100, 50, 300, 250))],
                background: vec![window(16, 2, (0, 0, 400, 300))],
                panels: vec![],
            },
        }
    }

    // A search field that owns the keyboard above them.
    fn launcher() -> Frame {
        let mut frame = frame();
        frame.screen.keyboard_owner = Some(LAUNCHER);
        frame.screen.panels = vec![window(LAUNCHER, 3, (150, 80, 350, 110))];
        frame
    }

    fn painted(mut frame: Frame, (left, top, width, height): (u32, u32, u32, u32)) -> Frame {
        for (x, y) in (left..left + width).flat_map(|x| (top..top + height).map(move |y| (x, y))) {
            frame.screen.pixels.put_pixel(x, y, Rgb([90; 3]));
        }
        frame
    }

    fn press() -> Action {
        Action::Press {
            key: "return".into(),
        }
    }

    #[test]
    fn a_key_without_effect_in_a_launcher_is_noticed_while_a_terminal_moves_behind() {
        let behind = (10, 10, 200, 20);
        assert!(unchanged(
            &launcher(),
            &painted(launcher(), behind),
            &press()
        ));
        let result = (160, 90, 80, 15);
        assert!(!unchanged(
            &launcher(),
            &painted(launcher(), result),
            &press()
        ));
        // The launcher closed, or showed more lines.
        assert!(!unchanged(&launcher(), &frame(), &press()));
        let mut longer = launcher();
        longer.screen.panels[0].bottom += 90;
        assert!(!unchanged(&launcher(), &longer, &press()));
    }

    #[test]
    fn a_console_that_moves_does_not_hide_that_no_launcher_opened_yet() {
        let open = Action::Press {
            key: "cmd+space".into(),
        };
        let line = painted(frame(), (110, 60, 150, 20));
        assert!(!unchanged(&frame(), &line, &press()));
        // On Linux and Windows, this key goes to the console.
        let own = cfg!(target_os = "macos");
        assert_eq!(unchanged(&frame(), &line, &open), own);
        assert!(!unchanged(&frame(), &launcher(), &open));
    }

    #[test]
    fn only_a_caret_may_change_in_the_window_of_a_gesture() {
        let click = Action::Click { x: 200, y: 100 };
        let outside = Action::Click { x: 20, y: 280 };
        let caret = (180, 90, 2, 24);
        for action in [&click, &press()] {
            assert!(unchanged(&frame(), &frame(), action));
            assert!(unchanged(&frame(), &painted(frame(), caret), action));
            // A digit has fewer pixels than a caret, but it is wider.
            let digit = painted(frame(), (180, 90, 6, 3));
            assert!(!unchanged(&frame(), &digit, action));
            let behind = painted(frame(), (10, 10, 60, 20));
            assert!(unchanged(&frame(), &behind, action));
        }
        // A click elsewhere can change anything.
        let behind = painted(frame(), (10, 10, 60, 20));
        assert!(unchanged(&frame(), &frame(), &outside));
        assert!(!unchanged(&frame(), &behind, &outside));
    }

    #[test]
    fn a_thin_character_or_another_application_is_a_change() {
        let point = painted(frame(), (180, 112, 2, 2));
        let text = Action::Type { text: ".".into() };
        assert!(!unchanged(&frame(), &point, &text));
        assert!(unchanged(&frame(), &frame(), &text));
        let mut other = frame();
        other.pid = 16;
        assert!(!unchanged(&frame(), &other, &press()));
    }
}
