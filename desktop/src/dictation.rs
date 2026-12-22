//! Voice turns, speculative proposals and handoff to the single UI writer.
mod control;
mod decoder;
mod dialogue;
mod handoff;
mod rolling;
#[cfg(test)]
mod tests;

use decoder::Decoder;
use dialogue::Dialogue;
pub(crate) use handoff::Prepared;
use rolling::{Reply, Rolling, Ticket};

use crate::{
    action::{Action, ActionExt, Control},
    config::Result,
    delivery::{Origin, Request},
    frames::{Frame, Reader},
    planner::{Command, Decision, Planner},
    platform,
    providers::{SPEECH_ERROR as ERROR, Session},
    session::PostInput,
};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
const MAX_AGE: Duration = Duration::from_millis(2400);
const NO_POST_INPUT_FRAME: &str =
    "No new screen image after the click. Check the active window and try again.";

// Decisions requiring approval are never presented as ordinary clicks.
fn live_clicks(actions: &[Action]) -> VecDeque<Action> {
    if matches!(actions, [Action::DoubleClick { .. }])
        || actions.iter().all(|a| matches!(a, Action::Click { .. }))
    {
        actions.iter().cloned().collect()
    } else {
        VecDeque::new()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Off,
    Prepare,
    Live,
}

struct Pending {
    ticket: Ticket,
    text: String,
    plan: Prepared,
}

struct Turn {
    trace: crate::telemetry::Trace,
    discarded: bool,
    took_over: bool,
    stopping: bool,
    // The rest of this segment belongs to the task it already stopped.
    stopped_task: bool,
    pending: Option<Pending>,
    live: Rolling,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    started: Instant,
    prefix: String,
    ended: Option<Instant>,
    pid: Option<i32>,
    aim: Option<((u32, u32), Option<Control>)>,
    // The current aim is on its way to the desktop.
    sending: Option<Sending>,
    wait: Option<PostInput>,
    receipts: Vec<String>,
    progress: crate::session::Progress,
}

struct Sending {
    // Recorded once the input was sent, for the first one of a proposal.
    step: Option<crate::session::Step>,
}

impl Turn {
    fn new(pid: Option<i32>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            trace: Default::default(),
            discarded: false,
            took_over: false,
            stopping: false,
            stopped_task: false,
            pending: None,
            live: Rolling::default(),
            tx,
            rx,
            started: Instant::now(),
            prefix: String::new(),
            ended: None,
            pid,
            aim: None,
            sending: None,
            wait: None,
            receipts: vec![],
            progress: Default::default(),
        }
    }
    fn text(&self) -> String {
        format!("{}{}", self.prefix, self.live.text)
    }
    fn invalidate(&mut self) {
        self.live.invalidate();
        self.aim = None;
        self.sending = None;
        self.pending = None;
    }
    // The next words can still take the aim back.
    fn sending(&self) -> bool {
        self.sending.is_some() && self.live.aim.is_some()
    }
    fn take_plan(&mut self) -> Option<Prepared> {
        let pending = self.pending.take()?;
        (pending.ticket == self.live.ticket() && pending.text == self.text())
            .then_some(pending.plan)
    }
    fn plan(&mut self, frame: Arc<Frame>, session: &Arc<Session>, mode: Mode, dialogue: &Dialogue) {
        if mode == Mode::Live && self.aim.is_some() {
            return;
        }
        let Some(ticket) = self.live.reserve(&frame) else {
            return;
        };
        let tx = self.tx.clone();
        let text = self.text();
        let trace = self.trace.request("llm.preview");
        let (plan, send) = Prepared::new(frame.clone(), trace.clone());
        self.pending = Some(Pending {
            ticket,
            text: text.clone(),
            plan,
        });
        let previous = self.live.history.last().and_then(Action::point);
        let receipts = self.receipts.clone();
        let dialogue = dialogue.snapshot();
        let session = session.clone();
        timing!(
            "OSKV voice · plan r={} frame={} sent={} is_final=false mode={mode:?}",
            ticket.revision,
            frame.number,
            receipts.len()
        );
        thread::spawn(move || {
            let provider = {
                let _span = trace.stage("provider");
                session.planner()
            };
            let response = provider.and_then(|provider| {
                // Keychain approval can outlive the preview's entire validity window.
                if frame.started.elapsed() >= MAX_AGE {
                    return Err(crate::session::EXPIRED);
                }
                let model = Planner::new(
                    provider,
                    Command::Transcript {
                        text,
                        receipts,
                        dialogue,
                        trace: trace.clone(),
                    },
                )
                .with_preferences(session.preferences().instructions.clone());
                model.live_decision(&frame.screen.pixels, MAX_AGE)
            });
            let actions = match response {
                Ok(Decision::Act(id, actions)) => {
                    let clicks = live_clicks(&actions);
                    timing!(
                        "OSKV voice · prepared r={} kind={} count={}",
                        ticket.revision,
                        actions[0].kind(),
                        actions.len()
                    );
                    // The endpoint must not revive a navigation click
                    // suppressed by Rolling's duplicate check.
                    if !previous
                        .zip(clicks.front().and_then(Action::point))
                        .is_some_and(|(p, q)| rolling::nearby(p, q))
                    {
                        send(Decision::Act(id, actions));
                    }
                    Ok(clicks)
                }
                Ok(_) => Ok(VecDeque::new()),
                Err(error) => {
                    timing!("OSKV voice · preview · {error}");
                    Err(error)
                }
            };
            let _ = tx.send(Reply {
                trace,
                ticket,
                frame,
                actions,
                // Misses fall back to the full voice request in the worker.
                partial: false,
            });
        });
    }
    fn confirmed(&mut self, frame: &Frame) -> Result<bool> {
        let Some(wait) = &mut self.wait else {
            return Ok(true);
        };
        if !wait.ready(frame)? {
            return Ok(false);
        }
        self.pid = Some(frame.pid);
        self.wait = None;
        self.trace.mark("frame.live");
        timing!("OSKV voice · post_input frame={}", frame.number);
        Ok(true)
    }
    fn advance(
        &mut self,
        frame: Arc<Frame>,
        mode: Mode,
        session: &Arc<Session>,
        dialogue: &Dialogue,
    ) -> Result<Option<Event>> {
        if !self.confirmed(&frame)? {
            return Ok(None);
        }
        if self.live.sent.is_some_and(|at| frame.started <= at) {
            return Ok(None);
        }
        if platform::front() != Some(frame.pid) {
            self.invalidate();
            return Ok(None);
        }
        if self.pid != Some(frame.pid) {
            // A previous input can switch the foreground after the first
            // post-input frame. Keep its receipt, retire the old proposals.
            self.invalidate();
            self.pid = Some(frame.pid);
        }
        if self.sending() {
            return Ok(None);
        }
        self.sending = None;
        for reply in self.rx.try_iter() {
            timing!(
                "OSKV voice · proposal r={} point={:?} age_ms={}",
                reply.ticket.revision,
                reply.point(),
                reply.frame.started.elapsed().as_millis()
            );
            self.live.receive(reply);
        }
        if mode == Mode::Prepare {
            if !self.live.is_final {
                self.plan(frame, session, mode, dialogue);
            }
            return Ok(None);
        }
        let candidate = self.live.aim.as_ref().and_then(|(_, reply)| {
            let a = reply.first()?;
            if reply.frame.pid != frame.pid
                || self.live.expired(Instant::now() + platform::AIM_TIME) && self.aim.is_none()
            {
                return None;
            }
            let point = a.point()?;
            a.validate(frame.screen.pixels.dimensions()).ok()?;
            if let Some((original, target)) = self.aim
                && original == point
            {
                // Keep the original identity until dispatch, where it is
                // rechecked before and after moving the physical mouse.
                return Some((original, target));
            }
            // A model-marked sensitive gesture never enters this path. A
            // locally detected one belongs to the regular approval UI too.
            if crate::confirmation::Observed::detect(a).is_some() || a.requests_quit(frame.pid) {
                return None;
            }
            let target = a.control(&reply.frame.screen);
            if let Some(reason) = a.change(&reply.frame.screen, &frame.screen, target) {
                timing!("OSKV voice · stale reason={reason:?}");
                return None;
            }
            Some((point, target))
        });
        if let Some((point, target)) = candidate {
            if self.aim.is_none() {
                // A proposal can be older than the pointer animation when
                // another command held the desktop. Start travel only now.
                if let Some((at, reply)) = self.live.aim.as_mut() {
                    *at = Instant::now();
                    reply.trace.mark("aim.live");
                }
                self.aim = candidate;
                timing!(
                    "OSKV voice · aim point={point:?} frame={} panel={}",
                    frame.number,
                    matches!(target, Some(Control::Panel { .. }))
                );
                return Ok(Some(Event::Aim(point)));
            }
            if self.aim != candidate {
                self.aim = None;
                self.live.aim = None;
            } else if let Some(action) = self.live.ready(&frame, target) {
                return self.request(action, target, frame.pid).map(Some);
            }
        } else {
            self.live.aim = None;
        }
        if self.live.aim.is_none() {
            self.aim = None;
        }
        if !self.live.is_final {
            self.plan(frame, session, mode, dialogue);
        }
        Ok(None)
    }

    // The remaining clicks of an explicit sequence retain the original
    // planning frame, which predates the first click.
    fn request(&mut self, action: Action, target: Option<Control>, pid: i32) -> Result<Event> {
        let (_, reply) = self.live.aim.as_mut().ok_or(crate::action::STALE)?;
        let first = self.live.sent.is_none_or(|at| reply.frame.started > at);
        let step = if first {
            let actions = reply.actions.as_mut().map_err(|e| *e)?;
            let actions = actions.make_contiguous();
            Some(self.progress.propose(&reply.frame, actions)?)
        } else {
            None
        };
        self.sending = Some(Sending { step });
        Ok(Event::Dispatch(Request {
            action,
            control: target,
            observed: None,
            pid,
            first_in_call: first,
            created: Instant::now(),
            trace: reply.trace.clone(),
            origin: Origin::Speech,
        }))
    }

    fn sent(&mut self, request: Request) {
        if let Some(step) = self.sending.take().and_then(|sending| sending.step) {
            self.progress.commit(step);
        }
        let previous = request.action.description();
        let click = matches!(request.action, Action::Click { .. });
        self.live.commit(request.action);
        self.pending = None;
        self.receipts.push(format!(
            "{previous} already sent. Check the screen and continue without repeating it."
        ));
        self.wait = Some(PostInput::new(
            Instant::now() + post_input_delay(request.control, &self.live),
            request.pid,
            click,
            request.control,
        ));
        self.aim = None;
        timing!(
            "OSKV voice · click sent={} is_final={}",
            self.receipts.len(),
            self.live.is_final
        );
    }
}

fn post_input_delay(target: Option<Control>, live: &Rolling) -> Duration {
    match target {
        Some(Control::Panel { .. } | Control::Close { .. }) => Duration::from_millis(310),
        // After commit, only the remainder of an explicit click_sequence
        // can have an aim. Start it on the first post-click frame. The
        // actual click still requires another frame during the new glide.
        None if live.aim.is_some() => Duration::ZERO,
        _ => Duration::from_millis(110),
    }
}

// The acoustic boundary can fall in the middle of a sentence. Only hold
// explicitly unfinished fragments, and only until the next nearby onset.
// Never carry an outstanding mouse motion or inference into another segment.
const CONTINUATION: Duration = Duration::from_millis(800);
fn join_fragment(turns: &mut VecDeque<Turn>, now: Instant) -> Result<bool> {
    while let Some(first) = turns.front_mut() {
        let Some(end) = first.ended else { break };
        let tail = first.live.text.trim_end();
        if first.discarded
            || !first.live.is_final
            || first.wait.is_some()
            || first.aim.is_some()
            || first.text().len() > 8192
            || !(tail.ends_with("...") || tail.ends_with('…'))
        {
            break;
        }
        if first.pending.is_some() || first.live.aim.is_some() {
            first.invalidate();
        }
        let Some(next) = turns.get(1) else {
            return Ok(now < end + CONTINUATION);
        };
        if next.discarded || next.started > end + CONTINUATION {
            break;
        }
        let previous = turns.pop_front().ok_or(ERROR)?;
        let next = turns.front_mut().ok_or(ERROR)?;
        previous.trace.link("continued", &next.trace);
        let prefix = previous.text();
        next.prefix = format!(
            "{} ",
            prefix.trim_end().trim_end_matches(['.', '…']).trim_end()
        );
        next.receipts = previous.receipts;
        next.progress = previous.progress;
        timing!(
            "OSKV voice · continuation gap_ms={}",
            next.started.saturating_duration_since(end).as_millis()
        );
    }
    Ok(false)
}

pub enum Event {
    Preempt {
        stop: bool,
        is_final: bool,
    },
    Interrupted(&'static str),
    Aim((u32, u32)),
    /// Send this click, then report it with `Conversation::sent`.
    Dispatch(Request),
    Final(Command, Option<Prepared>),
}

// The decoder finishes segments in order, but the first one can still be
// waiting for a frame, a sequence of clicks or the end of a fragment.
// Give the newest instruction priority before ANY of those paths run.
fn priority(turns: &mut VecDeque<Turn>, index: usize, busy: bool) -> Option<Event> {
    use control::{Control, intent};
    let turn = &mut turns[index];
    let was_stopping = turn.stopping;
    let running = busy || index > 0 || turn.stopped_task;
    // With nothing to stop, "arrête de lire la vidéo" is a desktop command.
    let intent = intent(&turn.prefix, &turn.live.text, turn.live.is_final)
        .filter(|c| *c != Control::Activity || running);
    let stop = intent.is_some_and(|c| c != Control::Redirect);
    turn.stopping = stop;
    if intent.is_none() || (!stop && (turn.took_over || (!busy && index == 0))) {
        return None;
    }
    let is_final = turn.live.is_final;
    if was_stopping {
        if is_final {
            turns.remove(index);
        }
        return None;
    }
    // Every earlier segment already received its final. Keep later audio
    // and the interrupted segment's own receipts in sync with the decoder.
    turn.trace.mark(if stop { "stop" } else { "redirect" });
    turn.took_over = true;
    turn.invalidate();
    turn.wait = None;
    turn.live.sent = Some(Instant::now());
    if stop {
        turn.stopped_task = running;
        turn.prefix.clear();
    }
    turns.drain(..index);
    if stop && is_final {
        turns.pop_front();
    }
    Some(Event::Preempt { stop, is_final })
}

pub struct Conversation {
    pub(crate) provider: Arc<Session>,
    trace: crate::telemetry::Trace,
    decoder: Decoder,
    turns: VecDeque<Turn>,
    sent: usize,
    pub(crate) dialogue: Dialogue,
}
impl Drop for Conversation {
    fn drop(&mut self) {
        self.trace.mark("mic.closed");
    }
}
impl Conversation {
    #[cfg(test)]
    pub(crate) fn test_input(segments: usize) -> (Self, Sender<(bool, String)>) {
        let (tx, output) = mpsc::channel();
        let (input, _) = tokio::sync::mpsc::channel(1);
        let session = Self {
            provider: Default::default(),
            trace: Default::default(),
            decoder: Decoder {
                input,
                output,
                task: None,
                warming: None,
            },
            turns: (0..segments).map(|_| Turn::new(Some(5))).collect(),
            sent: 0,
            dialogue: Dialogue::default(),
        };
        (session, tx)
    }
    /// A call in which the model proposed this click before the final words.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn test_click(frame: Arc<Frame>, click: Action) -> (Self, Sender<(bool, String)>) {
        let (mut session, words) = Self::test_input(1);
        let turn = &mut session.turns[0];
        turn.pid = Some(frame.pid);
        turn.live = Rolling::proposing(frame, [click].into());
        (session, words)
    }
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn test_receipts(&self) -> &[String] {
        &self.turns[0].receipts
    }
    pub fn start(trace: crate::telemetry::Trace, provider: Arc<Session>) -> Result<Self> {
        trace.mark("mic.warmup");
        Ok(Self {
            trace,
            provider,
            decoder: Decoder::start()?,
            turns: VecDeque::new(),
            sent: 0,
            dialogue: Dialogue::default(),
        })
    }
    // A cold model can take longer to load than the utterance timeout.
    // Do not start the microphone or its timers until warmup succeeds.
    pub fn ready(&mut self) -> Result<bool> {
        if let Some(rx) = &self.decoder.warming {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.trace.mark("mic.ready");
                    self.decoder.warming = None
                }
                Ok(Err(error)) => return Err(error),
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => return Err(ERROR),
            }
        }
        Ok(true)
    }
    pub fn discard_pending(&mut self) {
        // The decoder replies in order and has no segment IDs. Keep a slot
        // for each outstanding final so it cannot leak into the next turn.
        for turn in &mut self.turns {
            turn.trace.mark("discarded");
            turn.discarded = true;
            turn.invalidate();
            turn.wait = None;
        }
    }
    // Any real input from the previous job retires its desktop generation.
    // Keep listening and replan on a frame captured after that input.
    pub fn desktop_changed(&mut self) {
        if let Some(turn) = self.turns.front_mut() {
            turn.invalidate();
            turn.live.sent = Some(Instant::now());
            turn.pid = None;
        }
    }
    /// Whether the click of the last `Event::Dispatch` can still be sent.
    pub fn sending(&self) -> bool {
        self.turns.front().is_some_and(Turn::sending)
    }
    pub fn sent(&mut self, request: Request) {
        if let Some(turn) = self.turns.front_mut() {
            turn.sent(request);
        }
    }
    pub fn aiming(&self) -> bool {
        self.turns.front().is_some_and(|t| t.aim.is_some())
    }
    pub fn pending(&self) -> bool {
        !self.turns.is_empty()
    }
    pub fn feed(
        &mut self,
        pcm: &[i16],
        speech: Option<(Instant, Instant)>,
        pid: Option<i32>,
    ) -> Result<()> {
        let end = speech.is_some();
        if self.sent == 0 {
            if self.turns.len() >= 4 {
                return Err("Too many pending utterances.");
            }
            let mut turn = Turn::new(pid);
            turn.trace = self.trace.turn("voice");
            self.turns.push_back(turn);
            timing!("OSKV voice · onset");
        }
        let turn = self.turns.back_mut().ok_or(ERROR)?;
        if let Some((start, last)) = speech {
            turn.trace.at("speech.start", start);
            turn.trace.at("speech.end", last);
            turn.trace.mark("speech.endpoint");
        }
        if self.sent != pcm.len() || end {
            self.decoder
                .input
                .try_send((
                    end,
                    pcm.get(self.sent..).ok_or(ERROR)?.to_vec(),
                    turn.trace.clone(),
                ))
                .map_err(|_| ERROR)?;
        }
        self.sent = if end {
            turn.ended = Some(Instant::now());
            0
        } else {
            pcm.len()
        };
        Ok(())
    }
    pub fn poll(
        &mut self,
        video: Option<&Reader>,
        mode: Mode,
        busy: bool,
    ) -> Result<Option<Event>> {
        loop {
            match self.decoder.output.try_recv() {
                Ok((end, text)) => {
                    let index = self
                        .turns
                        .iter()
                        .position(|t| !t.live.is_final)
                        .ok_or(ERROR)?;
                    let t = &mut self.turns[index];
                    if t.discarded {
                        t.live.is_final = end;
                        continue;
                    }
                    t.trace.mark(if end { "stt.final" } else { "stt.partial" });
                    t.live.update(end, text);
                    timing!(
                        "OSKV voice · transcript r={} is_final={end} chars={}{}",
                        t.live.revision,
                        t.live.text.chars().count(),
                        if *crate::timings::TRANSCRIPTS {
                            format!(" text={:?}", t.live.text)
                        } else {
                            String::new()
                        }
                    );
                    if let Some(event) = priority(&mut self.turns, index, busy) {
                        return Ok(Some(event));
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(ERROR),
            }
        }
        self.turns.retain(|t| !(t.discarded && t.live.is_final));
        if join_fragment(&mut self.turns, Instant::now())? {
            return Ok(None);
        }
        let last = self.turns.len() == 1;
        let Some(turn) = self.turns.front_mut() else {
            return Ok(None);
        };
        if !turn.live.is_final
            && turn
                .ended
                .is_some_and(|end| end.elapsed() > Duration::from_secs(10))
        {
            return Err(ERROR);
        }
        if turn.discarded || turn.stopping {
            return Ok(None);
        }
        // A second microphone segment does not cancel a pointer in flight.
        if mode != Mode::Off && (last || turn.aim.is_some() || turn.wait.is_some()) {
            if let Some(frame) = video.and_then(Reader::current) {
                match turn.advance(frame, mode, &self.provider, &self.dialogue) {
                    Ok(Some(event)) => return Ok(Some(event)),
                    Ok(None) => {}
                    Err(reason) => return Ok(Some(Event::Interrupted(reason))),
                }
            }
            // A missing post-click frame is a desktop failure. Keep the warm
            // recognizer and never replay the click or use a pre-input frame.
            if let Some(wait) = &turn.wait {
                if wait.after.elapsed() >= crate::frames::FRAME_TIMEOUT {
                    timing!("OSKV video · post_input_timeout");
                    return Ok(Some(Event::Interrupted(NO_POST_INPUT_FRAME)));
                }
                return Ok(None);
            }
            if mode == Mode::Live
                && turn.aim.is_some()
                && turn.ended.is_none_or(|at| at.elapsed() < MAX_AGE)
            {
                return Ok(None);
            }
        } else {
            if turn.pending.is_some() || turn.live.aim.is_some() {
                turn.invalidate();
            }
            turn.pid = None;
        }
        if !turn.live.is_final || turn.sending() {
            return Ok(None);
        }
        let mut turn = self.turns.pop_front().ok_or(ERROR)?;
        // A noise after an unfinished sentence adds nothing to it.
        let text = turn.text().trim().to_owned();
        if text.is_empty() {
            turn.trace.mark("empty");
            return Ok(None);
        }
        let plan = turn.take_plan();
        Ok(Some(Event::Final(
            Command::Transcript {
                text,
                trace: turn.trace,
                receipts: turn.receipts,
                dialogue: self.dialogue.snapshot(),
            },
            plan,
        )))
    }
}
