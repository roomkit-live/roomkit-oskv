//! The steps of one plan. Each one goes through the same checks, approval and
//! delivery as a gesture proposed alone. The model did not see the images in
//! between, so anything it could not foresee ends the plan and it plans again.
use super::{
    FOCUS, foreground,
    task::{Proposal, Task},
};
use crate::{
    action::{Action, REVIEW_TOLERANCE, Screen},
    config::Result,
    frames::Frame,
    planner::PlanStep,
};
use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

// A dialog can open some frames after the click that asks for it.
const SETTLE: Duration = Duration::from_millis(100);
const SETTLE_LIMIT: Duration = Duration::from_millis(700);
// The most of the screen that a field or a button changes.
const LAYOUT_PERCENT: usize = 2;
// Half the height of the row around a target.
const ROW: u32 = 20;
// The most columns of a row that focus borders can change.
const SIDES: usize = 16;
// Two clicks this close, in pixels, are on the same control.
const SAME_POINT: u32 = 8;
// Enough for a caret, as in a review.
pub(super) const TOLERANCE: usize = REVIEW_TOLERANCE as usize;

/// Why the later steps of a plan are not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// The step needed an approval, or could not be sent as planned.
    Step,
    Unchanged,
    /// Another application, window, menu or panel.
    Window,
    /// Too much changed for a field or a button: a dialog or another page.
    Layout,
    Moving,
    /// A later target is no longer where the model saw it.
    Target,
    /// What the person says can change the later steps.
    Speech,
}

impl Stop {
    fn event(self) -> &'static str {
        match self {
            Self::Step => "plan.stop.step",
            Self::Unchanged => "plan.stop.unchanged",
            Self::Window => "plan.stop.window",
            Self::Layout => "plan.stop.layout",
            Self::Moving => "plan.stop.moving",
            Self::Target => "plan.stop.target",
            Self::Speech => "plan.stop.speech",
        }
    }
    fn reason(self) -> &'static str {
        match self {
            Self::Step => "that step needed an approval or a new check.",
            Self::Unchanged => "the screen did not change after it.",
            Self::Window => "another window or menu appeared.",
            Self::Layout => "a dialog or another page appeared.",
            Self::Moving => "the screen kept changing.",
            Self::Target => "the next target moved or changed.",
            Self::Speech => "the user started speaking.",
        }
    }
}

// Pixels in this area that differ outside OSKV's own windows. Both images have
// the same size. Most lines are identical, so compare their bytes first.
pub(super) fn changes<'a>(
    before: &'a Screen,
    now: &'a Screen,
    columns: Range<u32>,
    lines: Range<u32>,
) -> impl Iterator<Item = (u32, u32)> + 'a {
    let line = move |screen: &'a Screen, y: u32| {
        let at = |x: u32| 3 * (y * screen.pixels.width() + x) as usize;
        &screen.pixels.as_raw()[at(columns.start)..at(columns.end)]
    };
    let (left, right) = (columns.start, columns.end);
    lines
        .filter(move |&y| line(before, y) != line(now, y))
        .flat_map(move |y| (left..right).map(move |x| (x, y)))
        .filter(move |&(x, y)| before.differs_outside_oskv(now, x, y))
}

fn everywhere<'a>(before: &'a Screen, now: &'a Screen) -> impl Iterator<Item = (u32, u32)> + 'a {
    let (width, height) = before.pixels.dimensions();
    changes(before, now, 0..width, 0..height)
}

fn same(before: &Screen, now: &Screen) -> bool {
    before.pixels.dimensions() == now.pixels.dimensions()
        && everywhere(before, now).nth(TOLERANCE).is_none()
}

// Whether the step did what a step can do without a new plan: change a small
// part of the same window.
fn after_step(before: &Frame, after: &Frame) -> Option<Stop> {
    let (old, new) = (&before.screen, &after.screen);
    if before.pid != after.pid
        || old.keyboard_owner != new.keyboard_owner
        || old.windows != new.windows
        || old.panels != new.panels
        || old.pixels.dimensions() != new.pixels.dimensions()
    {
        return Some(Stop::Window);
    }
    if same(old, new) {
        return Some(Stop::Unchanged);
    }
    // On a composited image, a dialog of the same application may only show
    // in the pixels.
    let (width, height) = old.pixels.dimensions();
    let most = (width * height) as usize * LAYOUT_PERCENT / 100;
    everywhere(old, new).nth(most).map(|_| Stop::Layout)
}

// The model often clicks again on the field that its last click activated, even
// when it was told that nothing changed. The keyboard is where the plan expects
// it.
pub(super) fn clicks_again(active: Option<(i32, (u32, u32))>, pid: i32, action: &Action) -> bool {
    matches!((active, action), (Some((app, (left, top))), Action::Click { x, y })
        if app == pid && x.abs_diff(left) <= SAME_POINT && y.abs_diff(top) <= SAME_POINT)
}

// Rows of a list look alike: after one is removed, the same button is under
// the point but belongs to the next row. So compare the whole row, except the
// sides of a field that gained or lost the focus.
fn target_moved(planned: &Screen, now: &Screen, action: &Action) -> bool {
    let Some((_, y)) = action.point() else {
        return false;
    };
    let (width, height) = planned.pixels.dimensions();
    if (width, height) != now.pixels.dimensions() {
        return true;
    }
    let window = planned.target(action.point());
    let (left, right) = window.map_or((0, width), |w| (w.left, w.right.min(width)));
    let lines = y.saturating_sub(ROW)..height.min(y + ROW + 1);
    let mut columns = vec![0; (right - left) as usize];
    for (x, _) in changes(planned, now, left..right, lines.clone()) {
        columns[(x - left) as usize] += 1;
    }
    let (sides, rest): (Vec<_>, Vec<_>) = columns.into_iter().partition(|n| *n == lines.len());
    sides.len() > SIDES || rest.iter().sum::<usize>() > TOLERANCE
}

impl Task<'_> {
    /// The image before the last step if every step was sent as planned. None
    /// when the model must plan again.
    pub fn follow_plan(
        &mut self,
        planned: &Arc<Frame>,
        id: &str,
        steps: Vec<PlanStep>,
    ) -> Result<Option<Arc<Frame>>> {
        let actions: Vec<_> = steps.iter().map(|step| step.action.clone()).collect();
        let total = steps.len();
        let proposals: Vec<_> = steps
            .into_iter()
            .enumerate()
            .map(|(index, step)| Proposal {
                id: format!("{id}/{index}"),
                actions: vec![step.action],
                request: step.request,
            })
            .collect();
        self.telemetry.count("plan.steps", total);
        for proposal in &proposals {
            if !self.check_arguments(planned, proposal)? {
                self.replan(planned.pid, Instant::now());
                return Ok(None);
            }
        }
        // The plan as a whole is one attempt, like a sequence of clicks.
        let sensitive = proposals.iter().any(|p| p.request.is_some());
        if !self.check_progress(planned, &actions, sensitive)? {
            self.replan(planned.pid, Instant::now());
            return Ok(None);
        }
        let mut current = planned.clone();
        let mut again = false;
        for (index, proposal) in proposals.iter().enumerate() {
            self.worker.check()?;
            // A second click on the active field belongs with the text that
            // follows. Alone, it would be all that each new plan sends while
            // the person speaks.
            if index > 0 && !again && self.interrupted()? {
                return self.stop_plan(index, total, Stop::Speech);
            }
            if index > 0 && target_moved(&planned.screen, &current.screen, &actions[index]) {
                return self.stop_plan(index, total, Stop::Target);
            }
            let gesture = self.classify(&current, proposal, 0)?;
            let asked = gesture.asks();
            again = clicks_again(self.active, current.pid, &actions[index]);
            if !self.perform(gesture)? {
                return self.stop_plan(index, total, Stop::Step);
            }
            let sent = index + 1;
            if sent == total && !asked {
                self.telemetry.count("plan.sent", sent);
                return Ok(Some(current));
            }
            // The main loop checks what an approved or closing gesture did.
            if asked || self.closing.is_some() {
                return self.stop_plan(sent, total, Stop::Step);
            }
            if again {
                self.log.trace(format_args!("clicked_again"));
                // Do not wait for a change.
                self.reaction = None;
            }
            current = match self.settled(&current)? {
                Ok(after) => {
                    if let Action::Click { x, y } = actions[index] {
                        self.active = Some((after.pid, (x, y)));
                    }
                    after
                }
                Err(Stop::Unchanged) if again => current,
                Err(stop) => return self.stop_plan(sent, total, stop),
            };
        }
        Ok(None)
    }

    pub fn stop_plan(
        &mut self,
        sent: usize,
        total: usize,
        why: Stop,
    ) -> Result<Option<Arc<Frame>>> {
        self.telemetry.count("plan.sent", sent);
        self.telemetry.mark(why.event());
        self.log
            .trace(format_args!("plan_stop sent={sent} of={total} why={why:?}"));
        // Nothing to say about a plan that was sent in full.
        if sent < total {
            // The next image also tells the model not to send this step again.
            self.reaction = self.reaction.take().filter(|_| why == Stop::Unchanged);
            self.model.record_plan_stop(sent, total, why.reason());
            self.progress.cut(sent);
        }
        Ok(None)
    }

    // The image after a step, once two in a row agree.
    fn settled(&mut self, before: &Frame) -> Result<std::result::Result<Arc<Frame>, Stop>> {
        let Some(mut after) = self.after_last_input()? else {
            return Err(FOCUS);
        };
        let until = Instant::now() + SETTLE_LIMIT;
        let stop = loop {
            self.worker.check()?;
            let next = self.video.after_input(after.started + SETTLE)?;
            let quiet = next.pid == after.pid && same(&after.screen, &next.screen);
            after = next;
            if quiet {
                break after_step(before, &after);
            }
            if Instant::now() >= until {
                break Some(Stop::Moving);
            }
        };
        // The next plan needs an image at least as recent as this one.
        self.fence = Some(after.started);
        if stop.is_none() && foreground()? != after.pid {
            return Ok(Err(Stop::Window));
        }
        Ok(stop.map_or(Ok(after), Err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        action::{Surfaces, Window},
        session::{reaction::Reaction, task::tests::with_task},
    };
    use image::{Rgb, RgbImage};

    const GREY: Rgb<u8> = Rgb([90, 90, 90]);

    fn frame() -> Frame {
        Frame {
            number: 1,
            pid: 15,
            started: Instant::now(),
            screen: Screen {
                keyboard_owner: Some(15),
                pixels: RgbImage::from_pixel(1000, 600, Rgb([240, 240, 240])),
                surfaces: Surfaces::Composited { own: vec![] },
                windows: vec![],
                background: vec![],
                panels: vec![],
            },
        }
    }
    fn paint(frame: &mut Frame, left: u32, top: u32, width: u32, height: u32) {
        for (x, y) in (left..left + width).flat_map(|x| (top..top + height).map(move |y| (x, y))) {
            frame.screen.pixels.put_pixel(x, y, GREY);
        }
    }

    #[test]
    fn a_plan_continues_only_after_a_small_change_in_the_same_window() {
        let before = frame();
        assert_eq!(after_step(&before, &frame()), Some(Stop::Unchanged));
        let mut caret = frame();
        paint(&mut caret, 300, 200, 2, 30);
        assert_eq!(after_step(&before, &caret), Some(Stop::Unchanged));
        let mut text = frame();
        paint(&mut text, 300, 200, 120, 20);
        assert_eq!(after_step(&before, &text), None);
        let mut dialog = frame();
        paint(&mut dialog, 350, 220, 260, 130);
        assert_eq!(after_step(&before, &dialog), Some(Stop::Layout));

        let mut other = frame();
        paint(&mut other, 300, 200, 120, 20);
        other.pid = 16;
        assert_eq!(after_step(&before, &other), Some(Stop::Window));
        other.pid = 15;
        other.screen.keyboard_owner = Some(16);
        assert_eq!(after_step(&before, &other), Some(Stop::Window));
        other.screen.keyboard_owner = Some(15);
        other.screen.panels.push(Window {
            owner: 15,
            id: 4,
            left: 300,
            top: 200,
            right: 420,
            bottom: 220,
        });
        assert_eq!(after_step(&before, &other), Some(Stop::Window));
    }

    #[test]
    fn a_second_click_on_the_same_point_is_recognized() {
        let click = |x, y| Action::Click { x, y };
        let last = Some((15, (300, 200)));
        assert!(clicks_again(last, 15, &click(300, 200)));
        assert!(clicks_again(last, 15, &click(306, 195)));
        // The next field, another application, or no click before.
        assert!(!clicks_again(last, 15, &click(300, 240)));
        assert!(!clicks_again(last, 16, &click(300, 200)));
        assert!(!clicks_again(None, 15, &click(300, 200)));
        let twice = Action::DoubleClick { x: 300, y: 200 };
        assert!(!clicks_again(last, 15, &twice));
    }

    // Until the model has the screen after a click, a second one says nothing.
    #[test]
    fn a_field_is_active_once_the_model_has_the_screen_after_the_click() {
        with_task("Fill in the form", |task, _| {
            let before = Arc::new(frame());
            let mut focused = frame();
            paint(&mut focused, 200, 180, 200, 2);
            // The field already had the keyboard, or shows that it gets it.
            for after in [frame(), focused] {
                let click = Action::Click { x: 300, y: 200 };
                task.active = None;
                task.reaction = Some(Reaction {
                    before: before.clone(),
                    action: click.clone(),
                });
                assert!(!clicks_again(task.active, 15, &click));
                task.record_reaction(&after);
                assert!(clicks_again(task.active, 15, &click));
            }
        });
    }

    #[test]
    fn the_model_hears_that_a_step_changed_nothing() {
        with_task("Fill in the form", |task, _| {
            for (why, kept) in [(Stop::Unchanged, true), (Stop::Layout, false)] {
                task.reaction = Some(Reaction {
                    before: Arc::new(frame()),
                    action: Action::Click { x: 300, y: 200 },
                });
                assert!(task.stop_plan(1, 3, why).unwrap().is_none());
                assert_eq!(task.reaction.is_some(), kept);
            }
        });
    }

    #[test]
    fn a_target_in_a_row_that_moved_up_is_not_clicked() {
        // The same button on each row, after a title of another length.
        let list = |titles: &[u32]| {
            let mut frame = frame();
            for (row, width) in titles.iter().enumerate() {
                let top = 100 + 60 * row as u32;
                paint(&mut frame, 50, top, *width, 20);
                paint(&mut frame, 800, top - 10, 120, 40);
            }
            frame
        };
        let planned = list(&[200, 260, 320, 380]);
        let last_removed = list(&[200, 260, 320]);
        let first_removed = list(&[260, 320, 380]);
        let second = Action::Click { x: 860, y: 170 };
        assert!(!target_moved(
            &planned.screen,
            &last_removed.screen,
            &second
        ));
        assert!(target_moved(
            &planned.screen,
            &first_removed.screen,
            &second
        ));
        // The field lost the focus since: only its sides changed on that row.
        let field = |focused: bool| {
            let mut frame = frame();
            if focused {
                paint(&mut frame, 100, 100, 3, 150);
                paint(&mut frame, 897, 100, 3, 150);
            }
            frame
        };
        let click = Action::Click { x: 500, y: 175 };
        assert!(!target_moved(
            &field(true).screen,
            &field(false).screen,
            &click
        ));

        let text = Action::Type { text: "Ada".into() };
        assert!(!target_moved(&planned.screen, &first_removed.screen, &text));
    }

    #[test]
    fn oskv_moving_its_own_windows_is_not_a_change() {
        let before = frame();
        let mut after = frame();
        paint(&mut after, 400, 30, 300, 60);
        after.screen.surfaces = Surfaces::Composited {
            own: vec![Window {
                owner: 1,
                id: 1,
                left: 400,
                top: 30,
                right: 700,
                bottom: 90,
            }],
        };
        assert_eq!(after_step(&before, &after), Some(Stop::Unchanged));
        let click = Action::Click { x: 450, y: 60 };
        assert!(!target_moved(&before.screen, &after.screen, &click));
    }
}
