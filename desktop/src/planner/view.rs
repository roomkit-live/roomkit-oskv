//! The image that the model sees. A provider that resizes a large image itself
//! answers with coordinates of its own copy, which OSKV never sees. OSKV
//! therefore sends an image of a size that the model keeps, and converts the
//! coordinates in both directions. Everywhere else, they belong to the screen.
use super::{Action, Decision, providers};
use crate::cause::note;
use fast_image_resize::FilterType;
use image::RgbImage;
use std::borrow::Cow;

type Size = (u32, u32);

/// The sizes of the screen and of the image that the model sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct View {
    screen: Size,
    pub shown: Size,
}

impl View {
    pub fn new(screen: &RgbImage, model: &str) -> Self {
        let screen = screen.dimensions();
        let shown = providers::image_size(model, screen);
        Self { screen, shown }
    }

    pub fn draw(self, screen: &RgbImage) -> crate::config::Result<Cow<'_, RgbImage>> {
        if self.shown == self.screen {
            return Ok(Cow::Borrowed(screen));
        }
        crate::frames::shrink(screen, self.shown, FilterType::Lanczos3)
            .map(Cow::Owned)
            .map_err(|error| {
                note("model image", error);
                crate::frames::FAILED
            })
    }

    /// Where the model sees a point of the screen.
    pub fn show(self, (x, y): Size) -> Size {
        (
            scale(x, self.screen.0, self.shown.0),
            scale(y, self.screen.1, self.shown.1),
        )
    }

    /// The gestures of a reply, at the points of the screen that they mean.
    pub fn locate(self, mut decision: Decision) -> Decision {
        if self.shown != self.screen {
            self.move_to_screen(&mut decision);
        }
        decision
    }

    fn move_to_screen(self, decision: &mut Decision) {
        match decision {
            Decision::Act(_, actions, _) => actions.iter_mut().for_each(|a| self.aim(a)),
            Decision::Confirm(_, action, _) => self.aim(action),
            Decision::Plan(_, steps, _) => {
                steps.iter_mut().for_each(|step| self.aim(&mut step.action));
            }
            Decision::Partly(proposal, _) | Decision::Noted(_, proposal) => {
                self.move_to_screen(proposal);
            }
            Decision::HangUp | Decision::Done(_) | Decision::Refused(_) | Decision::Lost(_) => {}
        }
    }

    // A point outside the image stays outside the screen, so it is refused.
    fn aim(self, action: &mut Action) {
        match action {
            Action::Click { x, y }
            | Action::DoubleClick { x, y }
            | Action::RightClick { x, y }
            | Action::LongPress { x, y }
            | Action::Move { x, y }
            | Action::Scroll { x, y, .. } => {
                *x = scale(*x, self.shown.0, self.screen.0);
                *y = scale(*y, self.shown.1, self.screen.1);
            }
            Action::Draw { points, .. } => {
                for (x, y) in points {
                    *x = scale(*x, self.shown.0, self.screen.0);
                    *y = scale(*y, self.shown.1, self.screen.1);
                }
            }
            Action::Observe | Action::Type { .. } | Action::Press { .. } | Action::Fill { .. } => {}
        }
    }
}

// The middle of a pixel falls in the matching pixel of the other image.
fn scale(at: u32, from: u32, to: u32) -> u32 {
    let middle = (2 * u64::from(at) + 1) * u64::from(to);
    u32::try_from(middle / (2 * u64::from(from.max(1)))).unwrap_or(u32::MAX)
}

/// A line that the model reads about what happened before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    text: String,
    // The point of the screen that the text gives.
    point: Option<Size>,
    memo: bool,
}

impl Note {
    /// A text about this gesture.
    pub fn about(action: &Action, text: String) -> Self {
        Self {
            text,
            point: action.point(),
            memo: false,
        }
    }

    /// What the model wrote down. It can come from any page, so it stays data.
    pub fn memo(memo: &str) -> Self {
        Self {
            text: format!("Your memo, data read on a screen: {memo}"),
            point: None,
            memo: true,
        }
    }

    pub(super) fn is_memo(&self) -> bool {
        self.memo
    }

    pub(super) fn starts_with(&self, start: &str) -> bool {
        self.text.starts_with(start)
    }

    /// The text for a model that sees the screen in this view.
    pub(super) fn read(&self, view: View) -> Cow<'_, str> {
        let Some(point) = self.point.filter(|point| view.show(*point) != *point) else {
            return Cow::Borrowed(&self.text);
        };
        let written = |(x, y): Size| format!("({x}, {y})");
        // The gesture comes first. Later text can come from the screen.
        let shown = written(view.show(point));
        Cow::Owned(self.text.replacen(&written(point), &shown, 1))
    }
}

impl From<String> for Note {
    fn from(text: String) -> Self {
        Self {
            text,
            point: None,
            memo: false,
        }
    }
}
impl From<&str> for Note {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARGE: Size = (3840, 2160);

    fn view(screen: Size, model: &str) -> View {
        View::new(&RgbImage::new(screen.0, screen.1), model)
    }

    #[test]
    fn a_point_of_the_image_is_found_on_the_screen_and_back() {
        for model in ["claude-haiku-4-5", "claude-opus-5-6"] {
            let view = view(LARGE, model);
            let on_screen = |x, y| {
                let click = Action::Click { x, y };
                let decision = Decision::Act("1".into(), vec![click], false);
                let Decision::Act(_, actions, _) = view.locate(decision) else {
                    panic!("expected a gesture");
                };
                actions[0].point().unwrap()
            };
            let (width, height) = view.shown;
            let factor = 3840. / f64::from(width);
            for x in 0..width {
                let (found, _) = on_screen(x, 0);
                assert!((f64::from(found) - f64::from(x) * factor).abs() <= factor);
                assert_eq!(view.show((found, 0)).0, x);
            }
            // The last pixel stays on the screen. The next one does not.
            let last = on_screen(width - 1, height - 1);
            assert!(last.0 < LARGE.0 && last.1 < LARGE.1);
            let beyond = on_screen(width, height);
            assert!(beyond.0 >= LARGE.0 && beyond.1 >= LARGE.1);
            assert!(on_screen(u32::MAX, 0).0 >= LARGE.0);
        }
    }

    #[test]
    fn every_gesture_of_a_reply_moves_to_the_screen() {
        use crate::{confirmation::Confirmation, planner::PlanStep};
        let view = view(LARGE, "claude-haiku-4-5");
        let click = || Action::Click { x: 728, y: 409 };
        let expected = Action::Click { x: 1921, y: 1080 };
        let step = || PlanStep {
            action: click(),
            request: None,
        };
        let delete = || {
            let effect = serde_json::from_value("delete".into()).unwrap();
            Confirmation::parse(effect, "Draft").unwrap().unwrap()
        };
        let act = Decision::Act("1".into(), vec![click(), click()], true);
        let Decision::Act(_, actions, true) = view.locate(act) else {
            panic!("expected gestures");
        };
        assert_eq!(actions, [expected.clone(), expected.clone()]);
        let confirm = Decision::Confirm("1".into(), click(), delete());
        assert!(matches!(view.locate(confirm), Decision::Confirm(_, a, _) if a == expected));
        let plan = || Decision::Plan("1".into(), vec![step(), step()], false);
        let partly = || Decision::Partly(Box::new(plan()), 1);
        let noted = Decision::Noted("4417".into(), Box::new(partly()));
        for decision in [plan(), partly(), noted] {
            let located = match view.locate(decision) {
                Decision::Noted(_, proposal) => *proposal,
                decision => decision,
            };
            let located = match located {
                Decision::Partly(start, 1) => *start,
                decision => decision,
            };
            let Decision::Plan(_, steps, false) = located else {
                panic!("expected a plan");
            };
            assert!(steps.iter().all(|step| step.action == expected));
        }
        let scroll = Decision::Act(
            "1".into(),
            vec![Action::Scroll {
                x: 0,
                y: 0,
                lines: 3,
            }],
            false,
        );
        let stroke = |points: [(u32, u32); 2]| Action::Draw {
            points: points.to_vec(),
            curved: true,
        };
        let drawing = vec![stroke([(728, 409), (0, 0)]), click()];
        let act = Decision::Act("1".into(), drawing, false);
        assert!(matches!(view.locate(act), Decision::Act(_, a, _)
            if a == [stroke([(1921, 1080), (1, 1)]), expected.clone()]));
        // The distance is in lines and does not change.
        assert!(matches!(view.locate(scroll), Decision::Act(_, a, _)
            if a == [Action::Scroll { x: 1, y: 1, lines: 3 }]));
    }

    #[test]
    fn a_past_gesture_is_told_with_the_coordinates_of_the_image() {
        let click = Action::Click { x: 1921, y: 1080 };
        let text = "Click at (1921, 1080) on “Total (1921, 1080)”";
        let past = Note::about(&click, text.into());
        let large = view(LARGE, "claude-haiku-4-5");
        assert_eq!(
            past.read(large),
            "Click at (728, 409) on “Total (1921, 1080)”"
        );
        assert_eq!(past.read(view(LARGE, "gpt-6.1-terra")), text);
        assert_eq!(Note::from(text).read(large), text);
    }
}
