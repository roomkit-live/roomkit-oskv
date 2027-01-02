//! One command, from its first plan to its reply: look at the desktop, ask the
//! model, send its gestures and look again.
use super::{
    Event, FOCUS, Outcome, PostInput, Progress, STOP, Step, Worker, foreground,
    pending::PendingInput,
    plan::Stop,
    progress::{self, Stuck},
    reaction::Reaction,
    require_front,
};
use crate::{
    action::{Action, DisplayArea},
    config::Result,
    confirmation::{Confirmation, SheetWatch},
    dictation::Prepared,
    drawing,
    frames::{Frame, Reader},
    intent::GestureTurn,
    planner::{Decision, FINISHED, Planner, Refusal, TextFault},
    platform,
    telemetry::Trace,
};
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::Receiver,
    },
    time::{Duration, Instant},
};

// How long an application can take to react. A plan on the image from before its
// reaction would cost a whole request.
const REACTION: Duration = Duration::from_millis(600);

pub(super) struct Task<'a> {
    pub worker: &'a Worker,
    pub model: &'a mut Planner,
    pub video: &'a Reader,
    pub telemetry: &'a Trace,
    // Every gesture needs an approval.
    pub review: bool,
    pub log: Log,
    pub guard: GestureTurn,
    pub sent: u64,
    pub progress: Progress,
    // Recorded with the first gesture that is sent.
    pub step: Option<Step>,
    pub pending: PendingInput,
    // The application, and the window that the last gesture should close.
    pub closing: Option<(i32, Option<u32>)>,
    pub sheet_watch: Option<SheetWatch>,
    // The next plan needs this application, on an image from after the fence.
    pub expected: Option<i32>,
    pub fence: Option<Instant>,
    pub dispatched: Option<PostInput>,
    // The last gesture, until the model hears that nothing changed after it.
    pub reaction: Option<Reaction>,
    // The application and the point of the last click, once the model has the
    // screen that followed it. Only text was sent since.
    pub active: Option<(i32, (u32, u32))>,
    // How many requests in a row had no complete reply.
    pub lost: usize,
    // How often in a row a wait ended on the same screen.
    pub waits: usize,
    pub after_quit: bool,
    // The person finished the command.
    pub committed: bool,
    // The application of this round, and how many gestures were sent before it.
    pub app: Option<i32>,
    // The screen of the last image that the model saw.
    pub shown: Option<DisplayArea>,
    pub sent_before: u64,
    // The last time that a key or a button could be OSKV's own, or an approval.
    pub since: Instant,
    // The gesture of this round needs an approval for its consequence.
    pub guarded: bool,
    // A gesture is on its way, so a part of it may have been sent.
    pub delivering: bool,
    // How often the task went on after something that it did not cause.
    pub setbacks: u8,
    // The image before the gesture that the model marked as the last of the
    // request.
    pub finishing: Option<Arc<Frame>>,
}

pub(super) struct Log {
    pub job: u64,
    pub start: Instant,
    pub round: u64,
}

impl Log {
    fn new() -> Self {
        static JOB: AtomicU64 = AtomicU64::new(1);
        Self {
            job: JOB.fetch_add(1, Ordering::Relaxed),
            start: Instant::now(),
            round: 0,
        }
    }

    pub fn trace(&self, stage: fmt::Arguments) {
        timing!(
            "OSKV +{} ms · {stage} · job={} round={} front={:?}",
            self.start.elapsed().as_millis(),
            self.job,
            self.round,
            platform::front()
        );
    }
}

/// The gestures that the model proposes in one answer.
pub(super) struct Proposal {
    pub id: String,
    pub actions: Vec<Action>,
    pub request: Option<Confirmation>,
}

impl<'a> Task<'a> {
    pub fn new(
        worker: &'a Worker,
        model: &'a mut Planner,
        video: &'a Reader,
        telemetry: &'a Trace,
        review: bool,
    ) -> Self {
        Self {
            worker,
            model,
            video,
            telemetry,
            review,
            log: Log::new(),
            guard: GestureTurn::new(1),
            sent: 0,
            progress: Progress::default(),
            step: None,
            pending: PendingInput::default(),
            closing: None,
            sheet_watch: None,
            expected: None,
            fence: None,
            dispatched: None,
            reaction: None,
            active: None,
            lost: 0,
            waits: 0,
            after_quit: false,
            committed: false,
            app: None,
            shown: None,
            sent_before: 0,
            since: Instant::now(),
            guarded: false,
            delivering: false,
            setbacks: 0,
            finishing: None,
        }
    }

    pub fn run(mut self, ready: &Receiver<()>, mut prepared: Option<Prepared>) -> Result<Outcome> {
        loop {
            match self.rounds(ready, &mut prepared) {
                Err(why) => self.carry_on(ready, why)?,
                outcome => return outcome,
            }
        }
    }

    fn rounds(&mut self, ready: &Receiver<()>, prepared: &mut Option<Prepared>) -> Result<Outcome> {
        loop {
            self.log.round += 1;
            self.guarded = false;
            self.sent_before = self.sent;
            self.worker.check()?;
            let wait = self.telemetry.stage("frame.wait");
            let shown = self.after_last_input()?;
            let pid = match foreground() {
                Ok(pid) => pid,
                Err(error) if self.log.round == 1 => return self.without_target(ready, error),
                Err(error) => return Err(error),
            };
            let frame = self.current_frame(pid, shown)?;
            drop(wait);
            self.app = Some(pid);
            self.since = self.since.max(frame.started);
            self.record_closure(&frame);
            self.worker.check()?;
            require_front(pid)?;
            if self.finished(&frame)? {
                return Ok(Outcome::Reply(crate::i18n::tr(FINISHED).to_owned()));
            }
            self.record_reaction(&frame);
            let frame = if self.accept_follow_up(pid)? {
                self.video.latest(pid, Some(Instant::now()))?
            } else {
                frame
            };
            self.record_screen(&frame);
            let (frame, decision, streamed) = self.decide(frame, prepared.take())?;
            if !self.committed {
                let _commit = self.telemetry.stage("commit.wait");
                ready.recv().map_err(|_| STOP)?;
                self.committed = true;
            }
            self.worker.check()?;
            let decision = match decision {
                Decision::Noted(memo, proposal) => {
                    self.log.trace(format_args!("memo"));
                    self.model.record_memo(&memo);
                    *proposal
                }
                decision => decision,
            };
            let decision = match decision {
                Decision::Partly(start, left) => {
                    self.log.trace(format_args!("calls_left_out count={left}"));
                    self.model.record_left_out(left);
                    *start
                }
                decision => decision,
            };
            let decision = match decision {
                Decision::Done(text) => return Ok(Outcome::Reply(text)),
                Decision::HangUp => return Ok(Outcome::HangUp),
                decision => decision,
            };
            if streamed {
                let cleared = self.worker.tx.send(Event::ClearText);
                cleared.map_err(|_| STOP)?;
            }
            if let Decision::Lost(why) = decision {
                self.ask_again(frame.pid, why)?;
                continue;
            }
            self.lost = 0;
            if self.superseded(&frame, &decision)? {
                continue;
            }
            self.guarded = sensitive(&decision);
            require_front(pid)?;
            let (id, actions, request, last) = match decision {
                Decision::Plan(id, steps, last) => {
                    let before_last = self.follow_plan(&frame, &id, steps)?;
                    self.finishing = before_last.filter(|_| last);
                    continue;
                }
                Decision::Act(id, actions, last) => (id, actions, None, last),
                Decision::Confirm(id, action, request) => (id, vec![action], Some(request), false),
                Decision::Refused(why) => {
                    self.answer_again(why)?;
                    self.replan(frame.pid, Instant::now());
                    continue;
                }
                Decision::Done(_)
                | Decision::HangUp
                | Decision::Partly(..)
                | Decision::Noted(..)
                | Decision::Lost(_) => unreachable!("answered above"),
            };
            let proposal = Proposal {
                id,
                actions,
                request,
            };
            if self.act(&frame, proposal)? && last {
                self.finishing = Some(frame);
            }
        }
    }

    fn record_screen(&mut self, frame: &Frame) {
        let before = std::mem::replace(&mut self.shown, frame.screen.display);
        if before.is_some() && before != self.shown {
            self.log.trace(format_args!("other_screen"));
            self.model.record_other_screen();
        }
    }

    // A Dock click or window close may switch apps asynchronously.
    // Resolve the next foreground from the post-input frame itself.
    pub fn after_last_input(&mut self) -> Result<Option<Arc<Frame>>> {
        let wait = self.dispatched.take();
        let Some(mut wait) = wait.filter(|_| self.expected.is_none()) else {
            return Ok(None);
        };
        let Some(watch) = self.sheet_watch.take() else {
            let after = wait.after;
            let mut frame = self.worker.post_input(self.video, &mut wait, after)?;
            let until = Instant::now() + REACTION;
            let quiet = |frame: &Frame| self.reaction.as_ref().is_some_and(|r| r.missing(frame));
            while quiet(&frame) && Instant::now() < until {
                let after = frame.started + Duration::from_millis(1);
                frame = self.worker.post_input(self.video, &mut wait, after)?;
            }
            return Ok(Some(frame));
        };
        let (frame, result) = self.worker.verify_sheet(self.video, watch, wait.after)?;
        self.model.record_sheet_result(result);
        self.telemetry.mark(result.event());
        self.log.trace(format_args!(
            "approval_result state={result:?} frame={}",
            frame.number
        ));
        Ok(Some(frame))
    }

    // The target may have closed during the utterance. Only a committed request
    // can end listening without a target.
    fn without_target(&self, ready: &Receiver<()>, error: &'static str) -> Result<Outcome> {
        ready.recv().map_err(|_| STOP)?;
        self.worker.check()?;
        if self.model.asks_to_hang_up() {
            Ok(Outcome::HangUp)
        } else {
            Err(error)
        }
    }

    fn current_frame(&mut self, pid: i32, shown: Option<Arc<Frame>>) -> Result<Arc<Frame>> {
        if self.expected.take().is_some_and(|required| required != pid) {
            return Err(FOCUS);
        }
        let frame = match shown {
            Some(frame) if frame.pid == pid => frame,
            _ => self.video.latest(pid, self.fence.take())?,
        };
        let changed_app =
            std::mem::take(&mut self.after_quit) || self.closing.is_some_and(|(old, _)| old != pid);
        if !changed_app {
            return Ok(frame);
        }
        let first = frame.number;
        let stable = self.worker.settle(self.video, frame)?;
        self.log.trace(format_args!(
            "settle frame={} advanced={}",
            stable.number,
            stable.number.saturating_sub(first)
        ));
        Ok(stable)
    }

    fn record_closure(&mut self, frame: &Frame) {
        let Some((previous, window)) = self.closing.take() else {
            return;
        };
        if window.map_or(previous != frame.pid, |id| !frame.screen.contains(id)) {
            self.model.record_close();
            self.telemetry.mark("close.observed");
            self.log.trace(format_args!("close_observed"));
        }
    }

    // The model sees one image at a time, so it cannot tell by itself that a
    // gesture changed nothing. It would send it again, or wait for its effect.
    pub fn record_reaction(&mut self, frame: &Frame) {
        let Some(last) = self.reaction.take() else {
            return;
        };
        if let Action::Click { x, y } = last.action {
            self.active = Some((frame.pid, (x, y)));
        }
        if !last.missing(frame) {
            return;
        }
        self.model.record_no_reaction(&last.action);
        self.progress.no_reaction();
        self.telemetry.mark("input.no_reaction");
        self.log.trace(format_args!("no_reaction"));
    }

    // Whether the gestures the model marked as its last end the request,
    // without another model call. See `progress::finished`.
    fn finished(&mut self, frame: &Frame) -> Result<bool> {
        let Some(planned) = self.finishing.take() else {
            return Ok(false);
        };
        if !progress::finished(&planned, frame) || self.interrupted()? {
            return Ok(false);
        }
        self.telemetry.mark("job.finish");
        self.log
            .trace(format_args!("finish frame={}", frame.number));
        Ok(true)
    }

    /// Whether the person spoke since the last reply of the model, which only
    /// another request can take into account.
    pub fn interrupted(&mut self) -> Result<bool> {
        // In this order: the words arrive before the speech ends.
        Ok(self.worker.speaking() || self.heard()?)
    }

    fn heard(&mut self) -> Result<bool> {
        let heard = self.worker.incorporate(self.model)?;
        if heard {
            self.progress.new_instruction();
        }
        Ok(heard)
    }

    // A correction can arrive while the model prepares the gesture that it
    // corrects. Let the person finish, then drop what was planned without these
    // words. The longest command that the model accepts limits how often.
    fn superseded(&mut self, frame: &Frame, decision: &Decision) -> Result<bool> {
        if !matches!(
            decision,
            Decision::Act(..) | Decision::Plan(..) | Decision::Confirm(..)
        ) {
            return Ok(false);
        }
        self.worker.hear_out()?;
        if !self.heard()? {
            return Ok(false);
        }
        self.telemetry.mark("input.superseded");
        self.log.trace(format_args!("replan reason=NewInstruction"));
        self.model.record_superseded(sensitive(decision));
        self.replan(frame.pid, Instant::now());
        Ok(true)
    }

    // True if the person had to finish a sentence, so that the image is old.
    fn accept_follow_up(&mut self, pid: i32) -> Result<bool> {
        let first = self.log.round == 1;
        // Keep the original goal, observed effects and progress guard.
        // A speculative first decision still belongs to its own turn.
        // A request sent before the end of the sentence would be wasted.
        let waited = !first && self.worker.hear_out()?;
        if !first {
            self.heard()?;
        }
        // A follow-up can plan against this desktop while we check the
        // result. Any further input invalidates that plan in the UI.
        if (!first && self.sent > 0 && self.pending.is_new()) || (first && !self.review) {
            let planning = self.worker.tx.send(Event::Planning(pid));
            planning.map_err(|_| STOP)?;
        }
        Ok(waited)
    }

    // The frame that was planned on, the decision, and whether it came with text.
    fn decide(
        &self,
        frame: Arc<Frame>,
        prepared: Option<Prepared>,
    ) -> Result<(Arc<Frame>, Decision, bool)> {
        let Self { worker, log, .. } = self;
        let mut streaming = false;
        let on_text = |text: &str| {
            worker.check()?;
            if !streaming {
                log.trace(format_args!("first_text"));
                streaming = true;
            }
            // A prepared job's receiver is only polled after commit.
            let shown = worker.tx.send(Event::Text(text.to_owned()));
            shown.map_err(|_| STOP)
        };
        log.trace(format_args!("planning frame={}", frame.number));
        let wait = self.telemetry.stage("decision");
        let (frame, decision) = if let Some(plan) = prepared {
            plan.decide(self.model, frame, on_text)?
        } else {
            let decision = self.model.decide(&frame.screen.pixels, on_text)?;
            (frame, decision)
        };
        drop(wait);
        // An in-flight response can outlive a voice interruption.
        worker.check()?;
        let latest = self.video.number();
        log.trace(format_args!(
            "decision frame={latest} advanced={}",
            latest.saturating_sub(frame.number)
        ));
        Ok((frame, decision, streaming))
    }

    // The next request gets a new image, since the screen can change meanwhile.
    fn ask_again(&mut self, pid: i32, why: &'static str) -> Result<()> {
        let sent = self.sent;
        self.log.trace(format_args!("lost sent={sent}"));
        self.worker.pause(&mut self.lost, why)?;
        self.telemetry.mark("llm.retry");
        self.replan(pid, Instant::now());
        Ok(())
    }

    // Nothing was sent from a refused reply. Tell the model why, unless it
    // already had its chances.
    fn answer_again(&mut self, why: Refusal) -> Result<()> {
        let sent = self.sent;
        self.log
            .trace(format_args!("refused why={why:?} sent={sent}"));
        self.pending.replan_refused(why).inspect_err(|_| {
            self.telemetry.mark("job.refused");
        })?;
        self.model.record_refusal(why);
        Ok(())
    }

    // Returns early when the model must plan again. True when every gesture
    // was sent and none asked for approval.
    fn act(&mut self, frame: &Arc<Frame>, proposal: Proposal) -> Result<bool> {
        let actions = proposal.actions.as_slice();
        // Both record a refusal for the model, so the order matters.
        let sensitive = proposal.request.is_some();
        if !self.check_arguments(frame, &proposal)?
            || !self.check_secret(frame.pid, actions)?
            || !self.check_progress(frame, actions, sensitive)?
        {
            self.replan(frame.pid, Instant::now());
            return Ok(false);
        }
        let mut asked = false;
        for index in 0..actions.len() {
            self.worker.check()?;
            if index > 0 && self.interrupted()? {
                self.stop_plan(index, actions.len(), Stop::Speech)?;
                return Ok(false);
            }
            let gesture = self.classify(frame, &proposal, index)?;
            asked |= gesture.asks();
            if !self.perform(gesture)? {
                if index > 0 {
                    self.stop_plan(index, actions.len(), Stop::Step)?;
                }
                return Ok(false);
            }
        }
        Ok(!asked)
    }

    pub fn replan(&mut self, pid: i32, after: Instant) {
        self.expected = Some(pid);
        self.fence = Some(after);
    }

    // False after a wrong argument that the model can correct.
    pub fn check_arguments(&mut self, frame: &Frame, proposal: &Proposal) -> Result<bool> {
        let size = frame.screen.pixels.dimensions();
        for action in &proposal.actions {
            if let Action::Scroll { x, y, lines } = action {
                self.log.trace(format_args!(
                    "scroll point=({x}, {y}) lines={lines} display={size:?}"
                ));
            }
            if action.validate(size).is_ok() && drawing::stays_inside(&frame.screen, action) {
                continue;
            }
            self.log.trace(format_args!(
                "invalid kind={} sent={}",
                action.kind(),
                self.sent
            ));
            // A plan is refused as a whole, with the consequences of its steps.
            let sensitive = proposal.request.is_some() || self.guarded;
            self.pending.replan_invalid(action, sensitive)?;
            match action {
                Action::Press { .. } => {
                    self.log.trace(format_args!("replan reason=InvalidPress"));
                    self.model.record_rejected_press();
                }
                Action::Type { text } => {
                    let why = TextFault::of(text);
                    self.log
                        .trace(format_args!("replan reason=InvalidText why={why:?}"));
                    self.model.record_rejected_text(why);
                }
                Action::Draw { .. } => {
                    self.log.trace(format_args!("replan reason=InvalidDrawing"));
                    self.model.record_rejected_drawing();
                }
                Action::Scroll { .. } => {
                    self.log.trace(format_args!("replan reason=InvalidScroll"));
                    self.model.record_rejected_scroll();
                }
                _ => {
                    self.log.trace(format_args!("replan reason=InvalidPoint"));
                    self.model.record_rejected_point();
                }
            }
            return Ok(false);
        }
        Ok(true)
    }

    // False if the gestures repeat what was already tried. Keeps the step to
    // record once they are sent.
    pub fn check_progress(
        &mut self,
        frame: &Frame,
        actions: &[Action],
        sensitive: bool,
    ) -> Result<bool> {
        self.step = None;
        if actions == [Action::Observe] {
            return Ok(true);
        }
        match self.progress.propose(frame, actions) {
            Ok(step) => self.step = Some(step),
            Err(Stuck::ScrollReversal) if self.pending.refreshes == 0 => {
                self.pending.refreshes += 1;
                self.log.trace(format_args!("replan reason=ScrollReversal"));
                self.model.record_scroll_reversal();
                return Ok(false);
            }
            Err(stuck) if self.progress.withhold(stuck, sensitive) => {
                self.log.trace(format_args!("replan reason={stuck:?}"));
                self.telemetry.mark("input.withheld");
                self.model.record_repetition();
                return Ok(false);
            }
            Err(stuck) => {
                let sent = self.sent;
                let reason: &str = stuck.into();
                self.log
                    .trace(format_args!("pause sent={sent} reason={reason}"));
                return Err(reason);
            }
        }
        Ok(true)
    }
}

// Whether the model marked a consequence.
fn sensitive(decision: &Decision) -> bool {
    match decision {
        Decision::Plan(_, steps, _) => steps.iter().any(|step| step.request.is_some()),
        Decision::Confirm(..) => true,
        _ => false,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::session::Voice;
    use crate::{frames::LiveScreen, planner::Command};
    use std::{sync::mpsc, thread};

    pub struct Outside {
        events: Receiver<Event>,
        say: mpsc::Sender<String>,
        voice: Arc<Voice>,
    }

    pub fn with_task(text: &str, test: impl FnOnce(&mut Task, Outside)) {
        let provider = Arc::new(roomkit_ai::MockAiProvider::new(Default::default()));
        let client = crate::providers::Client::new(provider, crate::usage::Access::Api);
        let command = Command::Transcript {
            text: text.into(),
            receipts: vec![],
            dialogue: String::new(),
            trace: Default::default(),
        };
        let mut model = Planner::new(client, command);
        let video = LiveScreen::produce(|| Ok(None));
        let (reader, telemetry) = (video.reader(), Trace::default());
        let (tx, events) = mpsc::channel();
        let (say, incoming) = mpsc::channel();
        let voice = Arc::<Voice>::default();
        let worker = Worker {
            tx,
            incoming,
            cancelled: Default::default(),
            voice: voice.clone(),
        };
        let mut task = Task::new(&worker, &mut model, &reader, &telemetry, false);
        let outside = Outside { events, say, voice };
        test(&mut task, outside);
    }

    // What was said after the last reply of the model, by its end or not yet.
    #[test]
    fn speech_during_a_gesture_leaves_the_rest_to_another_request() {
        with_task("Type Ada, then Paul", |task, outside| {
            assert_eq!(task.interrupted(), Ok(false));
            outside.voice.speaking.store(true, Ordering::Release);
            assert_eq!(task.interrupted(), Ok(true));
            outside.say.send("No, Pierre".to_owned()).unwrap();
            outside.voice.speaking.store(false, Ordering::Release);
            assert_eq!(task.interrupted(), Ok(true));
            let heard = outside.events.try_recv();
            assert!(matches!(heard, Ok(Event::Incorporated(text)) if text == "No, Pierre"));
            assert_eq!(task.interrupted(), Ok(false));
        });
    }

    fn click() -> Decision {
        let click = Action::Click { x: 20, y: 25 };
        Decision::Act("a".into(), vec![click], false)
    }

    #[test]
    fn words_said_while_the_model_thinks_replace_any_gesture_it_proposes() {
        let planned = crate::dictation::tests::frame(1);
        let typing = Action::Type { text: "Ada".into() };
        for decision in [click(), Decision::Act("b".into(), vec![typing], true)] {
            with_task("Open the first file", |task, outside| {
                assert_eq!(task.superseded(&planned, &decision), Ok(false));
                assert!(task.expected.is_none());
                // The sentence ends after the reply of the model.
                outside.voice.speaking.store(true, Ordering::Release);
                let Outside { say, voice, events } = outside;
                let person = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(40));
                    say.send("No, the second one".to_owned()).unwrap();
                    voice.speaking.store(false, Ordering::Release);
                });
                let before = Instant::now();
                assert_eq!(task.superseded(&planned, &decision), Ok(true));
                person.join().unwrap();
                assert!(before.elapsed() >= Duration::from_millis(40));
                assert_eq!(task.expected, Some(planned.pid));
                assert!(task.fence.is_some_and(|fence| fence > before));
                assert!(matches!(events.try_recv(), Ok(Event::Incorporated(_))));
                // The next proposal knows these words.
                assert_eq!(task.superseded(&planned, &decision), Ok(false));
            });
        }
    }

    #[test]
    fn a_noise_delays_a_gesture_but_an_unfinished_request_to_close_holds_it() {
        let planned = crate::dictation::tests::frame(1);
        with_task("Open the first file", |task, outside| {
            outside.voice.speaking.store(true, Ordering::Release);
            let before = Instant::now();
            assert_eq!(task.superseded(&planned, &click()), Ok(false));
            assert!(before.elapsed() >= crate::session::SENTENCE);

            outside.voice.redirecting.store(true, Ordering::Release);
            let voice = outside.voice.clone();
            let before = Instant::now();
            let person = thread::spawn(move || {
                thread::sleep(crate::session::SENTENCE.mul_f32(1.2));
                voice.redirecting.store(false, Ordering::Release);
            });
            assert_eq!(task.superseded(&planned, &click()), Ok(false));
            assert!(before.elapsed() >= crate::session::SENTENCE.mul_f32(1.2));
            person.join().unwrap();

            // A stop ends the wait.
            outside.voice.redirecting.store(true, Ordering::Release);
            task.worker.cancelled.store(true, Ordering::Release);
            assert_eq!(task.superseded(&planned, &click()), Err(STOP));
        });
    }

    #[test]
    fn a_sentence_holds_a_gesture_for_as_long_as_its_words_arrive() {
        let planned = crate::dictation::tests::frame(1);
        with_task("Open the first file", |task, outside| {
            outside.voice.speaking.store(true, Ordering::Release);
            let Outside { say, voice, events } = outside;
            let before = Instant::now();
            let person = thread::spawn(move || {
                while before.elapsed() < crate::session::SENTENCE.mul_f32(1.2) {
                    thread::sleep(Duration::from_millis(5));
                    voice.words.fetch_add(1, Ordering::Release);
                }
                say.send("No, the second one".to_owned()).unwrap();
                voice.speaking.store(false, Ordering::Release);
            });
            assert_eq!(task.superseded(&planned, &click()), Ok(true));
            assert!(before.elapsed() >= crate::session::SENTENCE.mul_f32(1.2));
            assert!(matches!(events.try_recv(), Ok(Event::Incorporated(_))));
            person.join().unwrap();
        });
    }

    // A stroke that leaves its window could drop something elsewhere.
    #[test]
    fn a_drawing_outside_its_window_is_planned_again_and_never_sent() {
        let mut frame = crate::dictation::tests::frame(1);
        let (width, height) = frame.screen.pixels.dimensions();
        frame.screen.surfaces = crate::action::Surfaces::Listed;
        frame.screen.windows = vec![crate::action::Window {
            owner: frame.pid,
            id: 1,
            left: 0,
            top: 0,
            right: width / 2,
            bottom: height,
        }];
        let drawing = |last: u32| Proposal {
            id: "1".into(),
            actions: [3, last]
                .map(|x| Action::Draw {
                    points: vec![(2, 2), (x, 5)],
                    curved: false,
                })
                .to_vec(),
            request: None,
        };
        with_task("Draw a cat", |task, _outside| {
            let inside = drawing(width / 2 - 1);
            assert_eq!(task.check_arguments(&frame, &inside), Ok(true));
            for outside in [width / 2, width] {
                task.pending = PendingInput::default();
                let outside = drawing(outside);
                assert_eq!(task.check_arguments(&frame, &outside), Ok(false));
                assert_eq!(task.check_arguments(&frame, &outside), Ok(false));
                assert!(task.check_arguments(&frame, &outside).is_err());
            }
        });
    }

    // The screen can change while the provider recovers.
    #[test]
    fn a_lost_request_is_asked_again_twice_on_a_new_image() {
        with_task("Open the menu", |task, _outside| {
            for lost in 1..=2 {
                let before = Instant::now();
                assert_eq!(task.ask_again(42, "Unavailable."), Ok(()));
                assert_eq!((task.lost, task.expected), (lost, Some(42)));
                assert!(task.fence.take().is_some_and(|fence| fence > before));
            }
            assert_eq!(task.ask_again(42, "Unavailable."), Err("Unavailable."));
            assert!(task.fence.is_none());
        });
    }

    #[test]
    fn a_stop_ends_the_wait_before_the_next_request() {
        with_task("Open the menu", |task, _outside| {
            task.worker.cancelled.store(true, Ordering::Release);
            assert_eq!(task.ask_again(42, "Unavailable."), Err(STOP));
            assert!(task.fence.is_none());
        });
    }
}
