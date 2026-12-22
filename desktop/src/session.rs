//! One command, one reply channel. Only the UI thread owns the input driver.
//! Dropping a job disconnects every pending approval and dispatch.
use crate::intent::GestureTurn;
use crate::{
    action::{Action, ActionExt, Change, Control, Screen},
    config::Result,
    confirmation::{Observed, SheetResult, SheetWatch, review_label},
    delivery::{InputReceipt, Origin, Request},
    dictation::Prepared,
    frames::{Frame, Reader},
    planner::{Command, Decision, Planner},
    platform,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

pub const EXPIRED: &str = "Timed out. Gesture cancelled.";
const STOP: &str = "Command cancelled.";
mod post_input;
pub(crate) use post_input::PostInput;
mod progress;
pub(crate) use progress::{Progress, Step};
pub const TIMEOUT: Duration = Duration::from_secs(30);
pub struct Approval {
    pub label: String,
    pub pid: Option<i32>,
    pub point: Option<(u32, u32)>,
    pub expires: Instant,
    pub reply: Sender<()>,
}
pub enum Outcome {
    Reply(String),
    HangUp,
}
pub enum Event {
    Planning(i32),
    Incorporated(String),
    Text(String),
    ClearText,
    Aim((u32, u32)),
    Approval(Approval),
    Dispatch(Request),
    Finished(Result<Outcome>),
}

pub struct Job {
    // A spoken task ends with its microphone. A typed one does not.
    pub spoken: bool,
    pub trace: crate::telemetry::Trace,
    pub events: Receiver<Event>,
    updates: Sender<String>,
    commit: Option<Sender<()>>,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release)
    }
}
impl Job {
    fn spawn(run: impl FnOnce(&Worker) -> Result<Outcome> + Send + 'static) -> Self {
        let (tx, events) = mpsc::channel();
        let (updates, incoming) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            tx,
            incoming,
            cancelled: cancelled.clone(),
        };
        thread::spawn(move || {
            let result = run(&worker);
            let _ = worker.tx.send(Event::Finished(result));
        });
        Self {
            spoken: false,
            trace: Default::default(),
            events,
            updates,
            cancelled,
            commit: None,
        }
    }
    pub fn follow_up(&self, text: &str) {
        // The UI retains the follow-up until this writer acknowledges it.
        // If it already finished, the ordinary next-turn path owns it.
        let _ = self.updates.send(text.to_owned());
    }
    pub fn check_hang_up(
        &self,
        command: Command,
        session: Arc<crate::providers::Session>,
    ) -> Receiver<()> {
        let (tx, rx) = mpsc::channel();
        let cancelled = self.cancelled.clone();
        thread::spawn(move || {
            if let Ok(provider) = session.planner()
                && !cancelled.load(Ordering::Acquire)
                && Planner::new(provider, command).asks_to_hang_up()
            {
                let _ = tx.send(());
            }
        });
        rx
    }
    pub fn demo(label: String) -> Self {
        Self::spawn(move |worker| {
            worker.review(label, None, None)?;
            Ok(Outcome::Reply(
                crate::i18n::tr("**Approved.** No input sent.").into(),
            ))
        })
    }
    // Conversation jobs own no frame reader and have no dispatch or approval path.
    pub fn conversation(build: impl FnOnce() -> Result<Planner> + Send + 'static) -> Self {
        Self::spawn(move |worker| {
            let model = build()?;
            worker.check()?;
            let reply = model.converse(|text| {
                worker.check()?;
                worker
                    .tx
                    .send(Event::Text(text.to_owned()))
                    .map_err(|_| STOP)
            })?;
            match reply {
                Decision::Done(text) => Ok(Outcome::Reply(text)),
                Decision::HangUp => Ok(Outcome::HangUp),
                _ => Err("Unexpected response. Command stopped."),
            }
        })
    }

    // A speculative voice turn may compute its first decision, but it cannot
    // present it or send input until the same utterance reaches the endpoint.
    pub fn prepare(
        command: Command,
        review: bool,
        initial: Option<Prepared>,
        session: Arc<crate::providers::Session>,
        video: Reader,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let spoken = command.spoken();
        let trace = command.trace();
        let task = trace.clone();
        trace.mark(if review { "job.review" } else { "job.auto" });
        let mut job = Self::spawn(move |worker| {
            let mut model = {
                let _span = task.stage("provider");
                Planner::configured(command, &session)?
            };
            worker.run(&mut model, review, rx, initial, video)
        });
        job.spoken = spoken;
        job.trace = trace;
        job.commit = Some(tx);
        job
    }
    pub fn commit(mut self) -> Self {
        if let Some(tx) = self.commit.take() {
            self.trace.mark("job.commit");
            let _ = tx.send(());
        }
        self
    }
}

// A focus change alone cannot confirm Quit. Bind the transition to the
// first successor and reject a second switch, even if the old app exits.
struct ExitWatch {
    previous: i32,
    successor: Option<i32>,
}
#[derive(Debug, PartialEq, Eq)]
enum QuitState {
    Exited(i32),
    Dialog,
}
impl ExitWatch {
    fn observe(
        &mut self,
        front: Option<i32>,
        exited: bool,
        modal: bool,
    ) -> Result<Option<QuitState>> {
        let Some(pid) = front else { return Ok(None) };
        if self.successor.is_some_and(|seen| seen != pid) {
            return Err(FOCUS);
        }
        if pid == self.previous {
            return Ok(modal.then_some(QuitState::Dialog));
        }
        self.successor = Some(pid);
        Ok(exited.then_some(QuitState::Exited(pid)))
    }
}

// A new plan can replace a stale proposal, but cannot drop a requirement
// for confirmation. Waiting for a new frame does not reset either limit.
#[derive(Default)]
struct PendingInput {
    refreshes: u8,
    needs_confirmation: bool,
}
impl PendingInput {
    // One fresh proposal before delivery, sharing the stale-frame budget.
    // Never retry a delivery failure or replace a sensitive action.
    fn replan_invalid(&mut self, actions: &[Action], sensitive: bool) -> Result<()> {
        if sensitive || self.needs_confirmation {
            return Err(crate::action::INVALID);
        }
        match actions {
            [Action::Scroll { .. } | Action::Press { .. }] if self.refreshes == 0 => {
                self.refreshes += 1;
                Ok(())
            }
            [Action::Scroll { .. }] => {
                Err("Invalid scroll position or distance. Scroll cancelled.")
            }
            _ => Err(crate::action::INVALID),
        }
    }

    fn check(&self, action: &Action, sensitive: bool) -> Result<()> {
        if self.needs_confirmation && !sensitive && action != &Action::Observe {
            return Err(crate::action::STALE);
        }
        Ok(())
    }
    fn refresh(&mut self, why: Change, sensitive: bool) -> Result<()> {
        if self.refreshes >= 2 {
            return Err(why.message());
        }
        self.refreshes += 1;
        self.needs_confirmation |= sensitive;
        Ok(())
    }
}

struct Worker {
    tx: Sender<Event>,
    incoming: Receiver<String>,
    cancelled: Arc<AtomicBool>,
}
impl Worker {
    fn incorporate(&self, model: &mut Planner) -> Result<bool> {
        let mut updated = false;
        for text in self.incoming.try_iter() {
            self.check()?;
            if model.follow_up(&text) {
                self.tx.send(Event::Incorporated(text)).map_err(|_| STOP)?;
                updated = true;
            }
        }
        Ok(updated)
    }
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(STOP)
        } else {
            Ok(())
        }
    }
    fn review(&self, label: String, pid: Option<i32>, point: Option<(u32, u32)>) -> Result<()> {
        let (reply, rx) = mpsc::channel();
        let expires = Instant::now() + TIMEOUT;
        self.tx
            .send(Event::Approval(Approval {
                label,
                pid,
                point,
                expires,
                reply,
            }))
            .map_err(|_| STOP)?;
        timing!("OSKV approval · waiting · timeout_s={}", TIMEOUT.as_secs());
        rx.recv_timeout(expires.saturating_duration_since(Instant::now()))
            .map_err(|err| match err {
                mpsc::RecvTimeoutError::Timeout => EXPIRED,
                mpsc::RecvTimeoutError::Disconnected => STOP,
            })?;
        if Instant::now() >= expires {
            return Err(EXPIRED);
        }
        self.check()?;
        timing!("OSKV approval · accepted");
        Ok(())
    }
    // A window or panel can finish opening while the planner is working.
    // Discard a stale proposal before showing it. Never swap in a new
    // reference image for an action the user is about to approve.
    fn review_if_current(
        &self,
        label: String,
        pid: i32,
        point: Option<(u32, u32)>,
        fresh: &Frame,
        change: impl FnOnce(&Screen) -> Option<Change>,
        telemetry: &crate::telemetry::Trace,
    ) -> Result<Option<Change>> {
        self.check()?;
        if fresh.pid != pid {
            return Err(FOCUS);
        }
        if let Some(why) = change(&fresh.screen) {
            return Ok(Some(why));
        }
        let _approval = telemetry.stage("approval");
        self.review(label, Some(pid), point)?;
        Ok(None)
    }
    fn await_exit(&self, previous: i32) -> Result<QuitState> {
        let deadline = Instant::now() + Duration::from_millis(2500);
        let mut probe = Instant::now() + Duration::from_millis(200);
        let mut watch = ExitWatch {
            previous,
            successor: None,
        };
        while Instant::now() < deadline {
            self.check()?;
            let front = platform::front();
            let exited =
                front.is_some_and(|pid| pid != previous) && platform::application_exited(previous);
            let modal = front == Some(previous) && Instant::now() >= probe && {
                probe = Instant::now() + Duration::from_millis(200);
                platform::has_modal_dialog(previous)
            };
            if let Some(state) = watch.observe(front, exited, modal)? {
                return Ok(state);
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err("Could not confirm that the app quit. Check the screen.")
    }
    fn post_input(&self, video: &Reader, mut wait: PostInput) -> Result<Arc<Frame>> {
        let mut after = wait.after;
        loop {
            self.check()?;
            let frame = video.after_input(after)?;
            if wait.ready(&frame)? {
                return Ok(frame);
            }
            after = frame.started + Duration::from_millis(1);
        }
    }
    // The approved click was already delivered. Observe through the sheet
    // animation and any focus gap without ever issuing another input.
    fn verify_sheet(
        &self,
        video: &Reader,
        mut watch: SheetWatch,
        after: Instant,
    ) -> Result<(Arc<Frame>, SheetResult)> {
        let next = |after| {
            self.check()?;
            video.after_input(after).map_err(|reason| {
                timing!("OSKV approval · result=unverified reason={reason}");
                "Approved click sent once. I couldn't check the result on screen."
            })
        };
        let mut frame = next(after)?;
        let deadline = frame.started + Duration::from_millis(900);
        loop {
            self.check()?;
            if let Some(result) = watch.observe(&frame.screen, frame.started >= deadline) {
                return Ok((frame, result));
            }
            frame = next(frame.started + Duration::from_millis(1))?;
        }
    }
    // The first frame after a Dock click can show a window mid-animation.
    // Closing the last window can also shift every Dock icon. Consume a
    // bounded number of local frames before sending one to the model.
    fn settle(
        &self,
        video: &Reader,
        mut frame: Arc<Frame>,
        after_close: bool,
    ) -> Result<Arc<Frame>> {
        let start = frame.started;
        for _ in 0..4 {
            self.check()?;
            let next = video.after_input(frame.started + Duration::from_millis(1))?;
            if next.pid != frame.pid {
                return Err(FOCUS);
            }
            let ready = if after_close {
                frame.screen.edges_stable(&next.screen)
            } else {
                !next.screen.windows.is_empty() && frame.screen.windows == next.screen.windows
            };
            frame = next;
            if ready || start.elapsed() >= Duration::from_millis(500) {
                break;
            }
        }
        Ok(frame)
    }
    fn run(
        &self,
        model: &mut Planner,
        review: bool,
        ready: Receiver<()>,
        initial: Option<Prepared>,
        video: Reader,
    ) -> Result<Outcome> {
        static JOB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let job = JOB.fetch_add(1, Ordering::Relaxed);
        let start = Instant::now();
        let trace = |stage: &str, round: u64| {
            timing!(
                "OSKV +{} ms · {stage} · job={job} round={round} front={:?}",
                start.elapsed().as_millis(),
                platform::front()
            );
        };
        let telemetry = model.trace.clone();
        let mut guard = GestureTurn::new(1);
        let mut sent = 0u64;
        let mut progress = Progress::default();
        let mut pending = PendingInput::default();
        let mut closing: Option<(i32, Option<u32>)> = None;
        let mut sheet_watch: Option<SheetWatch> = None;
        let mut expected = None;
        let mut fence = None;
        let mut dispatched: Option<PostInput> = None;
        let mut after_quit = false;
        let mut prepared = initial.filter(|_| !review);
        let mut round = 0;
        'plan: loop {
            round += 1;
            self.check()?;
            // A Dock click or window close may switch apps asynchronously.
            // Resolve the next foreground from the post-input frame itself.
            let frame_wait = telemetry.stage("frame.wait");
            let post = if let Some(wait) = dispatched.take().filter(|_| expected.is_none()) {
                Some(if let Some(watch) = sheet_watch.take() {
                    let (frame, result) = self.verify_sheet(&video, watch, wait.after)?;
                    model.record_sheet_result(result);
                    trace(
                        &format!("approval_result state={result:?} frame={}", frame.number),
                        round,
                    );
                    frame
                } else {
                    self.post_input(&video, wait)?
                })
            } else {
                None
            };
            let pid = match foreground() {
                Ok(pid) => pid,
                Err(e) if round == 1 => {
                    // The target may have closed during the utterance. Only
                    // a committed request can end listening without a target.
                    ready.recv().map_err(|_| STOP)?;
                    self.check()?;
                    return if model.asks_to_hang_up() {
                        Ok(Outcome::HangUp)
                    } else {
                        Err(e)
                    };
                }
                Err(e) => return Err(e),
            };
            if expected.take().is_some_and(|required| required != pid) {
                return Err(FOCUS);
            }
            let frame = match post {
                Some(frame) if frame.pid == pid => frame,
                _ => video.latest(pid, fence.take())?,
            };
            let changed_app =
                std::mem::take(&mut after_quit) || closing.is_some_and(|(old, _)| old != pid);
            let frame = if changed_app {
                let first = frame.number;
                let stable = self.settle(&video, frame, changed_app)?;
                trace(
                    &format!(
                        "settle frame={} advanced={}",
                        stable.number,
                        stable.number.saturating_sub(first)
                    ),
                    round,
                );
                stable
            } else {
                frame
            };
            drop(frame_wait);
            let screen = &frame.screen;
            if let Some((previous, window)) = closing.take() {
                if window.map_or(previous != pid, |id| !screen.contains(id)) {
                    model.record_close();
                    trace("close_observed", round);
                } else if round == 1 {
                    // Do not retry a provisional close against a document or
                    // a save sheet that is still visible.
                    return Err("Could not confirm closure. Check the open window.");
                }
            }
            self.check()?;
            if platform::front() != Some(pid) {
                return Err(FOCUS);
            }
            // Keep the original goal, observed effects and progress guard.
            // A speculative first decision still belongs to its own turn.
            if round > 1 && self.incorporate(model)? {
                progress.new_instruction();
            }
            // A follow-up can plan against this desktop while we check the
            // result. Any further input invalidates that plan in the UI.
            if (round > 1 && sent > 0 && pending.refreshes == 0) || (round == 1 && !review) {
                self.tx.send(Event::Planning(pid)).map_err(|_| STOP)?;
            }
            let mut streaming = false;
            let on_text = |text: &str| {
                self.check()?;
                if !streaming {
                    trace("first_text", round);
                    streaming = true;
                }
                // A prepared job's receiver is only polled after commit.
                self.tx.send(Event::Text(text.to_owned())).map_err(|_| STOP)
            };
            trace(&format!("planning frame={}", frame.number), round);
            let decision_wait = telemetry.stage("decision");
            let (frame, decision) = if let Some(plan) = prepared.take() {
                plan.decide(model, frame, on_text)?
            } else {
                let d = model.decide(&screen.pixels, on_text)?;
                (frame, d)
            };
            drop(decision_wait);
            let screen = &frame.screen;
            // An in-flight response can outlive a voice interruption.
            self.check()?;
            let latest = video.number();
            trace(
                &format!(
                    "decision frame={latest} advanced={}",
                    latest.saturating_sub(frame.number)
                ),
                round,
            );
            if round == 1 {
                let _commit = telemetry.stage("commit.wait");
                ready.recv().map_err(|_| STOP)?;
            }
            self.check()?;
            let (id, actions, request) = match decision {
                Decision::Done(text) => return Ok(Outcome::Reply(text)),
                Decision::HangUp => return Ok(Outcome::HangUp),
                Decision::Act(id, actions) => (id, actions, None),
                Decision::Confirm(id, action, request) => (id, vec![action], Some(request)),
            };
            if streaming {
                self.tx.send(Event::ClearText).map_err(|_| STOP)?;
            }
            if platform::front() != Some(pid) {
                return Err(FOCUS);
            }
            // A spoken correction may have arrived during inference. Discard
            // the old scroll before moving the pointer or requesting approval.
            if matches!(actions.as_slice(), [Action::Scroll { .. }]) && self.incorporate(model)? {
                progress.new_instruction();
                trace("replan reason=ScrollFollowUp", round);
                expected = Some(pid);
                fence = Some(Instant::now());
                continue 'plan;
            }
            let size = screen.pixels.dimensions();
            for action in &actions {
                if let Action::Scroll { x, y, lines } = action {
                    trace(
                        &format!("scroll point=({x}, {y}) lines={lines} display={size:?}"),
                        round,
                    );
                }
                if action.validate(size).is_err() {
                    trace(
                        &format!("invalid kind={} sent={sent}", action.kind()),
                        round,
                    );
                    pending.replan_invalid(&actions, request.is_some())?;
                    if matches!(action, Action::Press { .. }) {
                        trace("replan reason=InvalidPress", round);
                        model.record_rejected_press();
                    } else {
                        trace("replan reason=InvalidScroll", round);
                        model.record_rejected_scroll();
                    }
                    expected = Some(pid);
                    fence = Some(Instant::now());
                    continue 'plan;
                }
            }
            let mut step = if actions == [Action::Observe] {
                None
            } else {
                match progress.propose(&frame, &actions) {
                    Ok(step) => Some(step),
                    Err(progress::SCROLL_LOOP) if pending.refreshes == 0 => {
                        pending.refreshes += 1;
                        trace("replan reason=ScrollReversal", round);
                        model.record_scroll_reversal();
                        expected = Some(pid);
                        fence = Some(Instant::now());
                        continue 'plan;
                    }
                    Err(reason) => {
                        trace(&format!("pause sent={sent} reason={reason}"), round);
                        return Err(reason);
                    }
                }
            };
            let multi = actions.len() > 1;
            for (index, action) in actions.into_iter().enumerate() {
                self.check()?;
                let observed = Observed::settle(&action);
                let sensitive = request.is_some() || observed.is_some();
                // An unread control needs an approval for the exact screen it
                // was read on. It is otherwise an ordinary gesture that the
                // model may repeat or plan again.
                let consequential =
                    request.is_some() || observed.is_some_and(|o| o != Observed::Unread);
                pending.check(&action, sensitive)?;
                if consequential
                    && (multi
                        || matches!(
                            action,
                            Action::DoubleClick { .. } | Action::LongPress { .. }
                        ))
                {
                    trace(
                        &format!(
                            "review_blocked kind={} index={} observed={observed:?}",
                            action.kind(),
                            index + 1
                        ),
                        round,
                    );
                    return Err("A sensitive action must be proposed separately.");
                }
                let label = review_label(&action, review, request.as_ref(), observed)?;
                let review = label.is_some();
                timing!(
                    "OSKV +{} ms · gesture · job={job} round={round} index={} kind={} point={:?} review={review} sensitive={sensitive} observed={observed:?}",
                    start.elapsed().as_millis(),
                    index + 1,
                    action.kind(),
                    action.point()
                );
                if action == Action::Observe {
                    let _observe = telemetry.stage("observe");
                    // Let live video wake the planner immediately on a change.
                    // Revisit a quiet screen periodically without polling the
                    // model for every frame. Audio and capture keep running.
                    progress.observe(&frame)?;
                    let until = Instant::now() + Duration::from_millis(1500);
                    let mut after = frame.started;
                    loop {
                        self.check()?;
                        if platform::front() != Some(pid) {
                            return Err(FOCUS);
                        }
                        let next = video.latest(pid, Some(after + Duration::from_millis(1)))?;
                        after = next.started;
                        if progress.observe(&next)? || Instant::now() >= until {
                            break;
                        }
                    }
                    telemetry.mark("observed");
                    trace(&format!("observed sent={sent}"), round);
                    fence = Some(after);
                    expected = Some(pid);
                    model.record(&action);
                    continue;
                }
                if platform::front() != Some(pid) {
                    return Err(FOCUS);
                }
                let control = action.review_control(screen, observed);
                let change = |current: &Screen| {
                    if sensitive {
                        action.review_change(screen, current, control)
                    } else {
                        action.change(screen, current, control)
                    }
                };
                let button = control.and_then(Control::window);
                let close = button.is_some() || action.closes_by_key();
                let aim_started = Instant::now();
                let mut validate = telemetry.stage("validate");
                if let Some(label) = &label {
                    let fresh = video.after_input(aim_started)?;
                    if platform::front() != Some(pid) {
                        return Err(FOCUS);
                    }
                    drop(validate.take());
                    if let Some(why) = self.review_if_current(
                        label.clone(),
                        pid,
                        action.point(),
                        &fresh,
                        change,
                        &telemetry,
                    )? {
                        trace(
                            &format!(
                                "approval_stale reason={why:?} planned={} current={}",
                                frame.number, fresh.number
                            ),
                            round,
                        );
                        telemetry.mark("replan");
                        pending.refresh(why, consequential)?;
                        expected = Some(pid);
                        fence = Some(fresh.started);
                        continue 'plan;
                    }
                    validate = telemetry.stage("validate");
                } else if let Some(point) = action.point() {
                    self.tx.send(Event::Aim(point)).map_err(|_| STOP)?;
                }
                self.check()?;
                if foreground()? != pid {
                    return Err(FOCUS);
                }
                // Recheck the original target before EVERY gesture. A stale
                // sequence is abandoned, never resumed at a different target.
                let check_after = if review || action.point().is_none() {
                    Instant::now()
                } else {
                    // Capture in parallel with the visible approach. Do not
                    // authorize against pixels from before the previous click.
                    aim_started
                };
                let now = video.latest(pid, Some(check_after))?;
                trace(
                    &format!(
                        "checking frame={} windows={} keyboard={:?} keyboard_panel={} sheet={} panel={} system_item={} close={}",
                        now.number,
                        now.screen.windows.len(),
                        now.screen.keyboard_owner,
                        matches!(control, Some(Control::Keyboard { .. }))
                            && now.screen.keyboard_panel().is_some(),
                        matches!(control, Some(Control::Sheet { .. })),
                        matches!(control, Some(Control::Panel { .. })),
                        matches!(control, Some(Control::SystemItem { .. })),
                        button.is_some()
                    ),
                    round,
                );
                if let Some(why) = change(&now.screen) {
                    trace(&format!("retry reason={why:?}"), round);
                    // Returning focus from the approval prompt can temporarily
                    // change selection colors. Only wait for the original
                    // image to return. Never accept a new baseline. A Linux
                    // image also shows the prompt fade and buttons light up.
                    let sheet = matches!(control, Some(Control::Sheet { .. }));
                    let prompted = review && screen.composited();
                    let deadline = check_after + Duration::from_millis(650);
                    loop {
                        self.check()?;
                        let next = video.latest(pid, Some(Instant::now()))?;
                        let Some(why) = change(&next.screen) else {
                            break;
                        };
                        if (prompted || sheet && why == Change::Content)
                            && Instant::now() < deadline
                            && platform::front() == Some(pid)
                        {
                            continue;
                        }
                        if consequential || platform::front() != Some(pid) {
                            trace(&format!("cancel reason={why:?}"), round);
                            return Err(why.message());
                        }
                        pending.refresh(why, consequential).inspect_err(|_| {
                            trace(&format!("cancel reason={why:?}"), round);
                        })?;
                        telemetry.mark("replan");
                        trace(&format!("replan reason={why:?}"), round);
                        expected = Some(pid);
                        fence = Some(next.started);
                        continue 'plan;
                    }
                }
                self.check()?;
                if platform::front() != Some(pid) {
                    return Err(FOCUS);
                }
                let key = format!("{id}/{index}");
                if !guard.claim(1, &key, sent + 1, sent + 1) {
                    return Err("Gesture already handled. No further input sent.");
                }
                drop(validate);
                let dispatch = telemetry.stage("dispatch");
                trace("dispatch", round);
                let (reply, rx) = mpsc::channel();
                self.tx
                    .send(Event::Dispatch(Request {
                        action: action.clone(),
                        control,
                        observed,
                        pid,
                        first_in_call: index == 0,
                        created: Instant::now(),
                        trace: telemetry.clone(),
                        origin: Origin::Task(reply),
                    }))
                    .map_err(|_| STOP)?;
                // A long text takes seconds. The UI thread always answers, or
                // drops the request when the task stops.
                let receipt = rx.recv().map_err(|_| STOP)??;
                drop(dispatch);
                trace("sent", round);
                if let Some(step) = step.take() {
                    progress.commit(step);
                }
                sent += 1;
                // Retry budgets belong to a proposed input. A later, different
                // target must not inherit stale observations from this one.
                pending = PendingInput::default();
                if receipt == InputReceipt::QuitRequested {
                    let _exit = telemetry.stage("exit.wait");
                    trace("waiting_for_exit", round);
                    model.record(&action);
                    expected = Some(match self.await_exit(pid)? {
                        QuitState::Exited(next) => {
                            after_quit = true;
                            model.record_quit();
                            trace("quit_observed", round);
                            next
                        }
                        QuitState::Dialog => {
                            model.record_quit_dialog();
                            trace("quit_dialog", round);
                            pid
                        }
                    });
                    // Neither a new app nor a modal can inherit pending inputs.
                    fence = Some(Instant::now());
                    continue 'plan;
                }
                if close {
                    closing = Some((
                        pid,
                        button
                            .or_else(|| screen.target(action.point()))
                            .map(|w| w.id),
                    ));
                }
                model.record(&action);
                if let Some(label) = label.filter(|_| sensitive) {
                    model.record_confirmation(&label);
                    if let Some(Control::Sheet { window, .. }) = control {
                        sheet_watch = Some(SheetWatch::new(screen, window));
                    }
                }
                let settle_ms = if close
                    || matches!(control, Some(Control::Panel { .. }))
                    || matches!(
                        action,
                        Action::RightClick { .. }
                            | Action::LongPress { .. }
                            | Action::Move { .. }
                            | Action::Scroll { .. }
                    ) {
                    310
                } else if multi {
                    65
                } else {
                    110
                };
                dispatched = Some(PostInput::new(
                    Instant::now() + Duration::from_millis(settle_ms),
                    pid,
                    !multi && !sensitive && matches!(action, Action::Click { .. }),
                    control,
                ));
            }
        }
    }
}

pub const FOCUS: &str = "Active application changed. No further input sent.";
fn foreground() -> Result<i32> {
    let deadline = Instant::now() + Duration::from_millis(450);
    while Instant::now() < deadline {
        if let Some(pid) = platform::front() {
            return Ok(pid);
        }
        thread::sleep(Duration::from_millis(12));
    }
    Err(crate::frames::NO_FOREGROUND)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Screen, Surfaces, Window};
    use crate::frames::LiveScreen;
    use image::RgbImage;

    #[test]
    fn only_one_isolated_invalid_scroll_can_request_a_fresh_plan() {
        let mut pending = PendingInput::default();
        let scroll = Action::Scroll {
            x: 11,
            y: 8,
            lines: 0,
        };
        let click = Action::Click { x: 11, y: 8 };
        assert_eq!(
            pending.replan_invalid(std::slice::from_ref(&click), false),
            Err(crate::action::INVALID)
        );
        assert!(
            pending
                .replan_invalid(&[scroll.clone(), click], false)
                .is_err()
        );
        let single = std::slice::from_ref(&scroll);
        pending.replan_invalid(single, false).unwrap();
        assert!(pending.replan_invalid(single, false).is_err());

        let mut stale = PendingInput::default();
        stale.refresh(Change::Target, true).unwrap();
        assert!(stale.replan_invalid(single, false).is_err());
        assert!(stale.needs_confirmation);
    }

    #[test]
    fn unsupported_page_keys_can_be_replanned_once_without_sending_input() {
        let mut pending = PendingInput::default();
        let key = [Action::Press {
            key: "PageDown".into(),
        }];
        assert!(key[0].validate((1920, 1080)).is_err());
        assert!(pending.replan_invalid(&key, true).is_err());
        pending.replan_invalid(&key, false).unwrap();
        assert!(pending.replan_invalid(&key, false).is_err());
        let mut stale = PendingInput::default();
        stale.refresh(Change::Target, true).unwrap();
        assert!(stale.replan_invalid(&key, false).is_err());
        assert!(stale.needs_confirmation);
    }

    #[test]
    fn stale_sensitive_proposal_cannot_become_automatic_or_retry_forever() {
        let click = Action::Click { x: 70, y: 35 };
        let mut pending = PendingInput::default();
        pending.check(&click, false).unwrap();
        pending.refresh(Change::Window, true).unwrap();
        pending.check(&Action::Observe, false).unwrap();
        assert_eq!(pending.check(&click, false), Err(crate::action::STALE));
        pending.check(&click, true).unwrap();
        pending.refresh(Change::Content, true).unwrap();
        assert_eq!(
            pending.refresh(Change::Window, true),
            Err(Change::Window.message())
        );
    }

    #[test]
    fn only_the_settled_window_or_panel_reaches_approval() {
        for panel in [false, true] {
            let job = Job::spawn(move |worker| {
                let point = (70, 35);
                let click = Action::Click {
                    x: point.0,
                    y: point.1,
                };
                let window = Window {
                    owner: 42,
                    id: 8,
                    left: 10,
                    top: 10,
                    right: 100,
                    bottom: 80,
                };
                let frame = |number, top| {
                    let bounds = Window { top, ..window };
                    Frame {
                        pid: 42,
                        number,
                        started: Instant::now(),
                        screen: Screen {
                            keyboard_owner: Some(42),
                            pixels: RgbImage::new(100, 100),
                            surfaces: Surfaces::Listed,
                            windows: if panel { vec![] } else { vec![bounds] },
                            background: vec![],
                            panels: if panel { vec![bounds] } else { vec![] },
                        },
                    }
                };
                let opening = frame(32, 11);
                let stable = frame(46, 10);
                let review = |planned: &Frame, current: &Frame| {
                    let control = panel.then(|| Control::Panel {
                        point,
                        window: planned.screen.panels[0],
                        item: None,
                    });
                    worker.review_if_current(
                        format!("frame {}", planned.number),
                        planned.pid,
                        click.point(),
                        current,
                        |now| click.review_change(&planned.screen, now, control),
                        &Default::default(),
                    )
                };
                assert_eq!(review(&opening, &stable)?, Some(Change::Window));
                let mut switched = frame(47, 10);
                switched.pid += 1;
                assert_eq!(review(&stable, &switched), Err(FOCUS));
                assert_eq!(review(&stable, &frame(48, 10))?, None);
                Ok(Outcome::Reply(String::new()))
            });
            let Event::Approval(approval) = job.events.recv().unwrap() else {
                panic!("expected exactly one approval for the stable target")
            };
            assert_eq!(approval.label, "frame 46");
            approval.reply.send(()).unwrap();
            assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
        }
    }

    #[test]
    fn approved_sheet_survives_a_focus_gap_without_replaying_the_click() {
        let document = Window {
            owner: 42,
            id: 1,
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        let sheet = Window {
            id: 2,
            left: 10,
            right: 90,
            bottom: 50,
            ..document
        };
        let mut screen = Screen {
            keyboard_owner: Some(42),
            pixels: RgbImage::new(100, 100),
            surfaces: Surfaces::Listed,
            windows: vec![sheet, document],
            background: vec![],
            panels: vec![],
        };
        let watch = SheetWatch::new(&screen, sheet);
        let job = Job::spawn(move |worker| {
            worker.review("Discard changes".into(), Some(42), Some((99, 0)))?;
            let after = Instant::now();
            let mut n = 0;
            let feed = LiveScreen::produce(move || {
                n += 1;
                match n {
                    1 => Ok(Some((42, screen.clone()))),
                    2..=4 => Ok(None),
                    _ => {
                        screen.windows.clear();
                        screen.keyboard_owner = Some(43);
                        Ok(Some((43, screen.clone())))
                    }
                }
            });
            let (frame, result) = worker.verify_sheet(&feed.reader(), watch, after)?;
            assert_eq!(result, SheetResult::WindowGone);
            assert_eq!(frame.pid, 43);
            assert!(frame.number >= 3);
            Ok(Outcome::Reply(String::new()))
        });
        let Event::Approval(approval) = job.events.recv().unwrap() else {
            panic!()
        };
        assert_eq!(approval.pid, Some(42));
        assert_eq!(approval.point, Some((99, 0)));
        approval.reply.send(()).unwrap();
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
    }
    #[test]
    fn failure_after_approval_reports_the_click_and_does_not_retry() {
        let sheet = Window {
            owner: 42,
            id: 2,
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        };
        let screen = Screen {
            keyboard_owner: Some(42),
            pixels: RgbImage::new(10, 10),
            surfaces: Surfaces::Listed,
            windows: vec![sheet],
            background: vec![],
            panels: vec![],
        };
        let job = Job::spawn(move |worker| {
            let feed = LiveScreen::produce(|| Err("Capture failed"));
            worker.verify_sheet(
                &feed.reader(),
                SheetWatch::new(&screen, sheet),
                Instant::now(),
            )?;
            panic!("capture failure should stop the turn")
        });
        assert!(
            matches!(job.events.recv(), Ok(Event::Finished(Err(reason))) if reason.contains("sent once"))
        );
    }

    #[test]
    fn updates_are_consumed_once_by_the_current_writer() {
        let (go, start) = mpsc::channel();
        let job = Job::spawn(move |worker| {
            let mut model = Planner::new(
                crate::providers::Client::new(
                    Arc::new(roomkit_ai::MockAiProvider::new(Default::default())),
                    crate::usage::Access::Api,
                ),
                Command::Transcript {
                    text: "Continue".into(),
                    receipts: vec![],
                    trace: Default::default(),
                    dialogue: String::new(),
                },
            );
            start.recv().unwrap();
            assert!(worker.incorporate(&mut model)?);
            assert!(!worker.incorporate(&mut model)?);
            Ok(Outcome::Reply("OK".into()))
        });
        job.follow_up("One detail");
        job.follow_up("Another detail");
        go.send(()).unwrap();
        for expected in ["One detail", "Another detail"] {
            assert!(matches!(job.events.recv(), Ok(Event::Incorporated(text)) if text == expected));
        }
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
    }
    // The UI keeps every unacknowledged segment for the next turn, in order.
    #[test]
    fn a_followup_that_does_not_fit_is_left_for_the_next_turn_with_later_ones() {
        let (go, start) = mpsc::channel();
        let job = Job::spawn(move |worker| {
            let mut model = Planner::new(
                crate::providers::Client::new(
                    Arc::new(roomkit_ai::MockAiProvider::new(Default::default())),
                    crate::usage::Access::Api,
                ),
                Command::Transcript {
                    text: "Continue".into(),
                    receipts: vec![],
                    trace: Default::default(),
                    dialogue: String::new(),
                },
            );
            start.recv().unwrap();
            assert!(!worker.incorporate(&mut model)?);
            Ok(Outcome::Reply("OK".into()))
        });
        job.follow_up(&"x".repeat(8192));
        job.follow_up("short");
        go.send(()).unwrap();
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
    }
    #[test]
    fn quit_requires_a_new_foreground_and_a_confirmed_exit() {
        let mut watch = ExitWatch {
            previous: 101,
            successor: None,
        };
        assert_eq!(watch.observe(Some(101), false, false), Ok(None));
        assert_eq!(watch.observe(None, true, false), Ok(None));
        assert_eq!(watch.observe(Some(101), true, false), Ok(None));
        assert_eq!(watch.observe(Some(102), false, false), Ok(None));
        assert_eq!(
            watch.observe(Some(102), true, false),
            Ok(Some(QuitState::Exited(102)))
        );
    }
    #[test]
    fn a_quit_dialog_belongs_to_the_original_app_and_is_not_an_exit() {
        let mut watch = ExitWatch {
            previous: 101,
            successor: None,
        };
        assert_eq!(watch.observe(None, false, true), Ok(None));
        assert_eq!(
            watch.observe(Some(101), false, true),
            Ok(Some(QuitState::Dialog))
        );
        assert_eq!(watch.observe(Some(102), false, true), Ok(None));
        assert_eq!(watch.observe(Some(101), false, true), Err(FOCUS));
    }
    #[test]
    fn another_switch_during_quit_stops_the_command() {
        for changed in [101, 103] {
            let mut watch = ExitWatch {
                previous: 101,
                successor: None,
            };
            assert_eq!(watch.observe(Some(102), false, false), Ok(None));
            assert_eq!(watch.observe(Some(changed), true, false), Err(FOCUS));
        }
    }
    #[test]
    fn review_fails_closed() {
        let job = Job::demo("Test".into());
        let Event::Approval(a) = job.events.recv().unwrap() else {
            panic!()
        };
        drop(a);
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Err(_)))));
    }
    #[test]
    fn cancellation_invalidates_pending_approval() {
        let job = Job::demo("Test".into());
        let Event::Approval(a) = job.events.recv().unwrap() else {
            panic!()
        };
        let cancelled = job.cancelled.clone();
        drop(job);
        let _ = a.reply.send(());
        assert!(cancelled.load(Ordering::Acquire));
    }
}
