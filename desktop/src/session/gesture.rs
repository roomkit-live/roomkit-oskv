//! One gesture of a task: check it, ask for its approval, send it, and say what
//! to expect on the screen.
use super::{
    Event, FOCUS, PostInput, STOP,
    effects::QuitState,
    foreground,
    pending::PendingInput,
    plan::clicks_again,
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
            self.action.review_change(planned, current, self.control)
        } else {
            self.action.change(planned, current, self.control)
        }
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

    // Let live video wake the planner immediately on a change. Revisit a quiet
    // screen periodically without polling the model for every frame. Audio and
    // capture keep running.
    fn watch(&mut self, gesture: &Gesture) -> Result<()> {
        let Gesture { frame, action, .. } = gesture;
        let _observe = self.telemetry.stage("observe");
        self.progress.observe(frame)?;
        let until = Instant::now() + Duration::from_millis(1500);
        let mut after = frame.started;
        let shown = loop {
            self.worker.check()?;
            require_front(frame.pid)?;
            let fence = after + Duration::from_millis(1);
            let next = self.video.latest(frame.pid, Some(fence))?;
            after = next.started;
            if self.progress.observe(&next)? || Instant::now() >= until {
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
        let Some(why) = changed else { return Ok(true) };
        self.log.trace(format_args!(
            "approval_stale reason={why:?} planned={} current={}",
            gesture.frame.number, fresh.number
        ));
        self.telemetry.mark("replan");
        self.pending.refresh(why, gesture.consequential)?;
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
            if gesture.consequential || platform::front() != Some(pid) {
                return Err(why.message()).inspect_err(cancelled);
            }
            self.pending
                .refresh(why, gesture.consequential)
                .inspect_err(cancelled)?;
            self.telemetry.mark("replan");
            self.log.trace(format_args!("replan reason={why:?}"));
            self.replan(pid, next.started);
            return Ok(false);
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
            first_in_call: gesture.index == 0,
            created: Instant::now(),
            trace: self.telemetry.clone(),
            origin: Origin::Task(reply),
        };
        let asked = self.worker.tx.send(Event::Dispatch(request));
        asked.map_err(|_| STOP)?;
        // A long text takes seconds. The UI thread always answers, or
        // drops the request when the task stops.
        let receipt = rx.recv().map_err(|_| STOP)??;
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
