//! One gesture of a task: check it, ask for its approval, send it, and say what
//! to expect on the screen.
use super::{
    Event, FOCUS, PostInput, STOP,
    effects::QuitState,
    foreground,
    pending::{PendingInput, moves_by_itself},
    plan::clicks_again,
    progress::Still,
    reaction::{self, Reaction},
    require_front,
    task::{Proposal, Task},
};
use crate::{
    action::{Action, ActionExt, Change, Control, Screen, Window},
    config::Result,
    confirmation::{Observed, Place, Review, SheetWatch, review},
    delivery::{InputReceipt, Origin, Request},
    drawing,
    frames::Frame,
    platform,
};
use roomkit_tools_secrets::SecretValue;
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub(super) struct Gesture<'a> {
    // The image that the model planned on.
    frame: &'a Arc<Frame>,
    action: &'a Action,
    id: &'a str,
    index: usize,
    // It belongs to a sequence.
    multi: bool,
    // The strokes of the same drawing that were already sent.
    drawn: &'a [Action],
    observed: Option<Observed>,
    // The control under a click.
    name: Option<String>,
    // For a gesture that needs an approval.
    review: Option<Review>,
    sensitive: bool,
    consequential: bool,
    // The model chose it twice while its window kept moving.
    chosen_again: bool,
    // Read from the desktop once the application has the keyboard.
    control: Option<Control>,
    // Read after the approval.
    secret: Option<SecretValue>,
}

impl Gesture<'_> {
    /// It shows an approval prompt before its input.
    pub(super) fn asks(&self) -> bool {
        self.review.is_some()
    }
    fn change(&self, current: &Screen) -> Option<Change> {
        let planned = &drawing::with_ink(&self.frame.screen, current, self.drawn);
        if self.sensitive {
            return self.action.review_change(planned, current, self.control);
        }
        let why = self.action.change(planned, current, self.control)?;
        let expected = self.chosen_again && moves_by_itself(planned, current, self.action, why);
        (!expected).then_some(why)
    }

    // The window whose close button is the target.
    fn button(&self) -> Option<Window> {
        self.control.and_then(Control::window)
    }

    fn closes(&self) -> bool {
        self.button().is_some() || self.action.closes_by_key()
    }

    fn settle_time(&self) -> Duration {
        let animated = self.closes()
            || matches!(self.control, Some(Control::Panel { .. }))
            || matches!(
                self.action,
                Action::RightClick { .. }
                    | Action::LongPress { .. }
                    | Action::Move { .. }
                    | Action::Scroll { .. }
            );
        Duration::from_millis(match (animated, self.multi) {
            (true, _) => 310,
            (false, true) => 65,
            (false, false) => 110,
        })
    }
}

impl Task<'_> {
    pub fn classify<'a>(
        &self,
        frame: &'a Arc<Frame>,
        proposal: &'a Proposal,
        index: usize,
    ) -> Result<Gesture<'a>> {
        let request = proposal.request.as_ref();
        let action = &proposal.actions[index];
        let multi = proposal.actions.len() > 1;
        let (observed, name) = Observed::settle_named(action);
        // A secret needs the same care, in a field with nothing to report.
        let fills = matches!(action, Action::Fill { .. });
        let sensitive = fills || request.is_some() || observed.is_some();
        // An unread control needs an approval for the exact screen it
        // was read on. It is otherwise an ordinary gesture that the
        // model may repeat or plan again.
        let consequential =
            fills || request.is_some() || observed.is_some_and(|o| o != Observed::Unread);
        self.pending.check(action, sensitive)?;
        if consequential
            && (multi
                || matches!(
                    action,
                    Action::DoubleClick { .. } | Action::LongPress { .. } | Action::Draw { .. }
                ))
        {
            self.log.trace(format_args!(
                "review_blocked kind={} index={} observed={observed:?}",
                action.kind(),
                index + 1
            ));
            return Err("A sensitive action must be proposed separately.");
        }
        let place = || Place {
            control: name.clone(),
            application: platform::application_name(frame.pid),
        };
        let drawn = drawing::strokes_before(&proposal.actions, index);
        // The approval of the first stroke is for the whole drawing.
        let all = self.review && drawn.is_empty();
        let review = match action {
            Action::Fill { secret } => {
                Some(Review::of(self.secret_label(frame.pid, secret, observed)?))
            }
            Action::Draw { .. } if index == 0 => review(action, all, request, observed, place)?
                .map(|review| review.for_strokes(proposal.actions.len())),
            _ => review(action, all, request, observed, place)?,
        };
        timing!(
            "OSKV +{} ms · gesture · job={} round={} index={} kind={} point={:?} review={} sensitive={sensitive} observed={observed:?}",
            self.log.start.elapsed().as_millis(),
            self.log.job,
            self.log.round,
            index + 1,
            action.kind(),
            action.point(),
            review.is_some()
        );
        Ok(Gesture {
            frame,
            action,
            id: &proposal.id,
            index,
            multi,
            drawn,
            observed,
            name,
            review,
            sensitive,
            consequential,
            chosen_again: self.pending.chosen_again(frame, action),
            control: None,
            secret: None,
        })
    }

    /// False if the model must plan again before the next gesture.
    pub fn perform(&mut self, mut gesture: Gesture) -> Result<bool> {
        if *gesture.action == Action::Observe {
            self.watch(&gesture)?;
            return Ok(true);
        }
        self.guarded |= gesture.consequential;
        let pid = gesture.frame.pid;
        require_front(pid)?;
        let screen = &gesture.frame.screen;
        gesture.control = gesture.action.review_control(screen, gesture.observed);
        let started = Instant::now();
        if let Some(review) = &gesture.review
            && !self.approve(&gesture, review, started)?
        {
            return Ok(false);
        }
        if let Action::Fill { secret } = gesture.action {
            gesture.secret = Some(self.read_secret(pid, secret)?);
        }
        let validate = self.telemetry.stage("validate");
        if !gesture.asks()
            && let Some(point) = gesture.action.point()
        {
            let aimed = self.worker.tx.send(Event::Aim(point));
            aimed.map_err(|_| STOP)?;
        }
        if !self.still_there(&gesture, started)? {
            return Ok(false);
        }
        self.worker.check()?;
        require_front(pid)?;
        let key = format!("{}/{}", gesture.id, gesture.index);
        if !self.guard.claim(1, &key, self.sent + 1, self.sent + 1) {
            return Err("Gesture already handled. No further input sent.");
        }
        drop(validate);
        let receipt = self.dispatch(&mut gesture)?;
        if receipt == InputReceipt::QuitRequested {
            self.wait_for_exit(&gesture)?;
            return Ok(false);
        }
        self.expect_result(gesture);
        Ok(true)
    }

    // Let live video wake the planner once a change is over: a page that loads
    // changes many times, and a request on the way only waits again. Revisit a
    // quiet or restless screen periodically without polling the model for every
    // frame. Audio and capture keep running.
    fn watch(&mut self, gesture: &Gesture) -> Result<()> {
        let Gesture { frame, action, .. } = gesture;
        let _observe = self.telemetry.stage("observe");
        self.progress.observe(frame)?;
        let until = Instant::now() + Duration::from_millis(1500);
        let mut after = frame.started;
        let (mut changed, mut still) = (false, Still::default());
        let shown = loop {
            self.worker.check()?;
            require_front(frame.pid)?;
            let fence = after + Duration::from_millis(1);
            let next = self.video.latest(frame.pid, Some(fence))?;
            after = next.started;
            changed |= self.progress.observe(&next)?;
            if (changed && still.reached(&next)) || Instant::now() >= until {
                break next;
            }
        };
        self.telemetry.mark("observed");
        let sent = self.sent;
        self.log.trace(format_args!("observed sent={sent}"));
        self.replan(frame.pid, after);
        if reaction::unchanged(frame, &shown, action) {
            self.waits += 1;
            self.model.record_wait(self.waits);
        } else {
            self.waits = 0;
            self.model.record(action);
        }
        Ok(())
    }

    // False if the screen changed before the prompt could be shown.
    fn approve(&mut self, gesture: &Gesture, review: &Review, started: Instant) -> Result<bool> {
        let pid = gesture.frame.pid;
        let validate = self.telemetry.stage("validate");
        let fresh = self.video.after_input(started)?;
        require_front(pid)?;
        drop(validate);
        let changed = self.worker.review_if_current(
            review.text(),
            pid,
            gesture.action.point(),
            &fresh,
            |current| gesture.change(current),
            self.telemetry,
        )?;
        let Some(why) = changed else {
            // The approval itself is a key or a click.
            self.since = Instant::now();
            return Ok(true);
        };
        self.log.trace(format_args!(
            "approval_stale reason={why:?} planned={} current={}",
            gesture.frame.number, fresh.number
        ));
        self.telemetry.mark("replan");
        self.pending.refresh(why, gesture.consequential)?;
        self.hold(gesture, &fresh.screen, why);
        self.replan(pid, fresh.started);
        Ok(false)
    }

    // Recheck the original target before EVERY gesture. A stale sequence is
    // abandoned, never resumed at a different target.
    fn still_there(&mut self, gesture: &Gesture, started: Instant) -> Result<bool> {
        let pid = gesture.frame.pid;
        self.worker.check()?;
        if foreground()? != pid {
            return Err(FOCUS);
        }
        let check_after = if gesture.asks() || gesture.action.point().is_none() {
            Instant::now()
        } else {
            // Capture in parallel with the visible approach. Do not
            // authorize against pixels from before the previous click.
            started
        };
        let now = self.video.latest(pid, Some(check_after))?;
        let control = gesture.control;
        self.log.trace(format_args!(
            "checking frame={} windows={} keyboard={:?} keyboard_panel={} sheet={} panel={} system_item={} close={}",
            now.number,
            now.screen.windows.len(),
            now.screen.keyboard_owner,
            matches!(control, Some(Control::Keyboard { .. }))
                && now.screen.keyboard_panel().is_some(),
            matches!(control, Some(Control::Sheet { .. })),
            matches!(control, Some(Control::Panel { .. })),
            matches!(control, Some(Control::SystemItem { .. })),
            gesture.button().is_some()
        ));
        let Some(why) = gesture.change(&now.screen) else {
            return Ok(true);
        };
        self.log.trace(format_args!("retry reason={why:?}"));
        self.comes_back(gesture, check_after)
    }

    // Returning focus from the approval prompt can temporarily change selection
    // colors. Only wait for the original image to return. Never accept a new
    // baseline. A Linux image also shows the prompt fade and buttons light up.
    fn comes_back(&mut self, gesture: &Gesture, check_after: Instant) -> Result<bool> {
        let pid = gesture.frame.pid;
        let sheet = matches!(gesture.control, Some(Control::Sheet { .. }));
        let prompted = gesture.asks() && gesture.frame.screen.composited();
        let deadline = check_after + Duration::from_millis(650);
        loop {
            self.worker.check()?;
            let next = self.video.latest(pid, Some(Instant::now()))?;
            let Some(why) = gesture.change(&next.screen) else {
                return Ok(true);
            };
            if (prompted || sheet && why == Change::Content)
                && Instant::now() < deadline
                && platform::front() == Some(pid)
            {
                continue;
            }
            let cancelled = |_: &_| self.log.trace(format_args!("cancel reason={why:?}"));
            if platform::front() != Some(pid) {
                return Err(FOCUS).inspect_err(cancelled);
            }
            if gesture.consequential {
                return Err(why.message()).inspect_err(cancelled);
            }
            self.pending
                .refresh(why, gesture.consequential)
                .inspect_err(cancelled)?;
            self.telemetry.mark("replan");
            self.log.trace(format_args!("replan reason={why:?}"));
            self.hold(gesture, &next.screen, why);
            self.replan(pid, next.started);
            return Ok(false);
        }
    }

    // A window that never stops, such as a log, would hold back every gesture.
    // The model says on a new image whether this one is still right.
    fn hold(&mut self, gesture: &Gesture, now: &Screen, why: Change) {
        let Gesture { frame, action, .. } = gesture;
        if !gesture.sensitive && moves_by_itself(&frame.screen, now, action, why) {
            self.pending.hold(frame, action);
            self.model.record_held();
        }
    }

    fn dispatch(&mut self, gesture: &mut Gesture) -> Result<InputReceipt> {
        let span = self.telemetry.stage("dispatch");
        self.log.trace(format_args!("dispatch"));
        let (reply, rx) = mpsc::channel();
        let request = Request {
            action: gesture.action.clone(),
            control: gesture.control,
            observed: gesture.observed,
            secret: gesture.secret.take(),
            name: gesture.name.clone(),
            pid: gesture.frame.pid,
            display: gesture.frame.screen.display,
            first_in_call: gesture.index == 0,
            created: Instant::now(),
            trace: self.telemetry.clone(),
            origin: Origin::Task(reply),
        };
        self.delivering = true;
        let asked = self.worker.tx.send(Event::Dispatch(request));
        asked.map_err(|_| STOP)?;
        // A long text takes seconds. The UI thread always answers, or
        // drops the request when the task stops.
        let receipt = rx.recv().map_err(|_| STOP)??;
        self.delivering = false;
        self.since = Instant::now();
        drop(span);
        self.log.trace(format_args!("sent"));
        if let Some(step) = self.step.take() {
            self.progress.commit(step);
        }
        self.sent += 1;
        // Retry budgets belong to a proposed input. A later, different
        // target must not inherit stale observations from this one.
        self.pending = PendingInput::default();
        self.waits = 0;
        Ok(receipt)
    }

    fn wait_for_exit(&mut self, gesture: &Gesture) -> Result<()> {
        let pid = gesture.frame.pid;
        let _exit = self.telemetry.stage("exit.wait");
        self.log.trace(format_args!("waiting_for_exit"));
        self.model.record(gesture.action);
        let next = match self.worker.await_exit(pid)? {
            QuitState::Exited(next) => {
                self.after_quit = true;
                self.model.record_quit();
                self.log.trace(format_args!("quit_observed"));
                next
            }
            QuitState::Dialog => {
                self.model.record_quit_dialog();
                self.log.trace(format_args!("quit_dialog"));
                pid
            }
        };
        // Neither a new app nor a modal can inherit pending inputs.
        self.replan(next, Instant::now());
        Ok(())
    }

    fn expect_result(&mut self, gesture: Gesture) {
        let Gesture { action, frame, .. } = gesture;
        let screen = &frame.screen;
        if gesture.closes() {
            let window = gesture.button().or_else(|| screen.target(action.point()));
            self.closing = Some((frame.pid, window.map(|w| w.id)));
        }
        self.model.record(action);
        // A text leaves the keyboard in its field.
        if !matches!(action, Action::Type { .. }) && !clicks_again(self.active, frame.pid, action) {
            self.active = None;
        }
        // After an approval, never suggest another way to the same effect.
        self.reaction = (!gesture.sensitive).then(|| Reaction {
            before: frame.clone(),
            action: action.clone(),
        });
        if let Some(review) = gesture.review.as_ref().filter(|_| gesture.sensitive) {
            self.model.record_confirmation(action, review.approved());
            if let Some(Control::Sheet { window, .. }) = gesture.control {
                self.sheet_watch = Some(SheetWatch::new(screen, window));
            }
        }
        self.dispatched = Some(PostInput::new(
            Instant::now() + gesture.settle_time(),
            frame.pid,
            !gesture.multi && !gesture.sensitive && matches!(action, Action::Click { .. }),
            gesture.control,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        action::{Surfaces, Window},
        session::task::tests::with_task,
    };
    use image::{Rgb, RgbImage};

    const CONSOLE: Window = Window {
        owner: 15,
        id: 1,
        left: 0,
        top: 0,
        right: 400,
        bottom: 300,
    };

    // A console in front that writes a line between two images.
    fn console(number: u64) -> Arc<Frame> {
        let shade = |y: u32| [((u64::from(y / 10) + number) % 3 * 90) as u8; 3];
        Arc::new(Frame {
            number,
            pid: 15,
            started: Instant::now(),
            screen: Screen {
                display: None,
                keyboard_owner: Some(15),
                // Its toolbar does not move.
                pixels: RgbImage::from_fn(400, 300, |_, y| {
                    Rgb(if y < 60 { [240; 3] } else { shade(y) })
                }),
                surfaces: Surfaces::Listed,
                windows: vec![CONSOLE],
                background: vec![],
                panels: vec![],
            },
        })
    }

    fn gesture<'a>(task: &Task, frame: &'a Arc<Frame>, action: &'a Action) -> Gesture<'a> {
        let keyboard = action.point().is_none();
        Gesture {
            frame,
            action,
            id: "1",
            index: 0,
            multi: false,
            drawn: &[],
            observed: None,
            name: None,
            review: None,
            sensitive: false,
            consequential: false,
            chosen_again: task.pending.chosen_again(frame, action),
            control: keyboard.then_some(Control::Keyboard { owner: Some(15) }),
            secret: None,
        }
    }

    #[test]
    fn a_gesture_chosen_twice_goes_through_a_console_that_never_stops() {
        let press = |key: &str| Action::Press { key: key.into() };
        let scroll = Action::Scroll {
            x: 200,
            y: 200,
            lines: -6,
        };
        let toolbar = Action::Click { x: 200, y: 25 };
        for (action, why) in [
            (press("cmd+n"), Change::Content),
            (toolbar, Change::Content),
            (scroll, Change::Target),
        ] {
            with_task("Open a window", |task, _outside| {
                let (first, second) = (console(1), console(2));
                let once = gesture(task, &first, &action);
                assert_eq!(once.change(&second.screen), Some(why));
                task.hold(&once, &second.screen, why);

                let mut twice = gesture(task, &second, &action);
                let now = console(3);
                assert_eq!(twice.change(&now.screen), None);
                // Another window, a menu or a shared screen still holds it back.
                let mut moved = now.screen.clone();
                moved.windows[0].left += 1;
                assert_eq!(twice.change(&moved), Some(Change::Window));
                let mut menu = now.screen.clone();
                menu.panels.push(Window { id: 2, ..CONSOLE });
                assert!(twice.change(&menu).is_some());
                let mut shared = now.screen.clone();
                shared.surfaces = Surfaces::Composited { own: vec![] };
                assert_eq!(twice.change(&shared), Some(why));
                // An approval is for the exact content.
                twice.sensitive = true;
                assert!(twice.change(&now.screen).is_some());
            });
        }
    }

    #[test]
    fn a_click_on_moving_content_and_a_sensitive_gesture_are_never_held_for_later() {
        with_task("Open the file", |task, _outside| {
            let (first, second) = (console(1), console(2));
            let line = Action::Click { x: 200, y: 200 };
            let click = gesture(task, &first, &line);
            assert_eq!(click.change(&second.screen), Some(Change::Target));
            task.hold(&click, &second.screen, Change::Target);
            assert!(!task.pending.chosen_again(&second, &line));

            let key = Action::Press {
                key: "return".into(),
            };
            let mut send = gesture(task, &first, &key);
            send.sensitive = true;
            task.hold(&send, &second.screen, Change::Content);
            assert!(!task.pending.chosen_again(&second, &key));
        });
    }

    #[test]
    fn a_shortcut_of_the_system_leaves_a_moving_window_at_once_on_a_mac() {
        with_task("Open Mail", |task, _outside| {
            let (first, second) = (console(1), console(2));
            for key in ["cmd+tab", "cmd+space"] {
                let press = Action::Press { key: key.into() };
                let press = gesture(task, &first, &press);
                let free = cfg!(target_os = "macos");
                assert_eq!(press.change(&second.screen).is_none(), free);
                let mut other = second.screen.clone();
                other.keyboard_owner = Some(16);
                assert_eq!(press.change(&other), Some(Change::Target));
            }
        });
    }
}
