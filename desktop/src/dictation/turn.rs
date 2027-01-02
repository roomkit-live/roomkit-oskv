//! One spoken segment: the plans made while the user speaks, and the clicks that
//! are sent before the last word.
use super::{
    Event, MAX_AGE, Mode, Prepared,
    rolling::{self, Reply, Rolling, Ticket},
};
use crate::{
    action::{Action, ActionExt, Control},
    config::Result,
    delivery::{Origin, Request},
    dialogue::Dialogue,
    frames::Frame,
    planner::{Command, Decision, Note, Planner},
    platform,
    providers::Session,
    session::PostInput,
    telemetry::Trace,
};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

// Decisions requiring approval are never presented as ordinary clicks.
pub(super) fn live_clicks(actions: &[Action]) -> VecDeque<Action> {
    if matches!(actions, [Action::DoubleClick { .. }])
        || actions.iter().all(|a| matches!(a, Action::Click { .. }))
    {
        actions.iter().cloned().collect()
    } else {
        VecDeque::new()
    }
}

pub(super) struct Pending {
    pub(super) ticket: Ticket,
    pub(super) text: String,
    pub(super) plan: Prepared,
}

pub(super) struct Turn {
    pub(super) trace: crate::telemetry::Trace,
    pub(super) discarded: bool,
    // Discarded because its words did not come in time.
    pub(super) lost: bool,
    pub(super) took_over: bool,
    pub(super) stopping: bool,
    // It asks for something else so far, but the sentence goes on.
    pub(super) redirecting: bool,
    // The rest of this segment belongs to the task it already stopped.
    pub(super) stopped_task: bool,
    pub(super) pending: Option<Pending>,
    pub(super) live: Rolling,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    pub(super) started: Instant,
    pub(super) prefix: String,
    pub(super) ended: Option<Instant>,
    pub(super) pid: Option<i32>,
    pub(super) aim: Option<((u32, u32), Option<Control>)>,
    // The current aim is on its way to the desktop.
    pub(super) sending: Option<Sending>,
    pub(super) wait: Option<PostInput>,
    pub(super) receipts: Vec<Note>,
    pub(super) progress: crate::session::Progress,
}

pub(super) struct Sending {
    // Recorded once the input was sent, for the first one of a proposal.
    pub(super) step: Option<crate::session::Step>,
}

impl Turn {
    pub(super) fn new(pid: Option<i32>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            trace: Default::default(),
            discarded: false,
            lost: false,
            took_over: false,
            stopping: false,
            redirecting: false,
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
    pub(super) fn text(&self) -> String {
        format!("{}{}", self.prefix, self.live.text)
    }
    pub(super) fn invalidate(&mut self) {
        self.live.invalidate();
        self.aim = None;
        self.sending = None;
        self.pending = None;
    }
    pub(super) fn discard(&mut self) {
        self.trace.mark("discarded");
        self.discarded = true;
        self.invalidate();
        self.wait = None;
    }
    // The next words can still take the aim back.
    pub(super) fn sending(&self) -> bool {
        self.sending.is_some() && self.live.aim.is_some()
    }
    pub(super) fn take_plan(&mut self) -> Option<Prepared> {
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
        let command = Command::Transcript {
            text,
            receipts: self.receipts.clone(),
            dialogue: dialogue.snapshot(),
            trace: trace.clone(),
        };
        let session = session.clone();
        timing!(
            "OSKV voice · plan r={} frame={} sent={} is_final=false mode={mode:?}",
            ticket.revision,
            frame.number,
            self.receipts.len()
        );
        thread::spawn(move || {
            let response = preview(&session, command, &frame, &trace);
            let memo = response.as_ref().ok().and_then(|d| d.parts().0);
            let memo = memo.map(str::to_owned);
            let actions = proposal(response, ticket, previous, send);
            let _ = tx.send(Reply {
                trace,
                ticket,
                frame,
                memo,
                actions,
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
    pub(super) fn advance(
        &mut self,
        frame: Arc<Frame>,
        mode: Mode,
        session: &Arc<Session>,
        dialogue: &Dialogue,
    ) -> Result<Option<Event>> {
        if !self.confirmed(&frame)? || !self.follow_desktop(&frame) || self.sending() {
            return Ok(None);
        }
        self.sending = None;
        self.receive();
        if mode == Mode::Prepare {
            if !self.live.is_final {
                self.plan(frame, session, mode, dialogue);
            }
            return Ok(None);
        }
        let candidate = self.candidate(&frame);
        if let Some((point, target)) = candidate {
            if self.aim.is_none() {
                self.start_aim(point, target, &frame);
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

    // Drop the proposals made for another application. False if the frame is
    // older than the last click or shows another application.
    fn follow_desktop(&mut self, frame: &Frame) -> bool {
        if self.live.sent.is_some_and(|at| frame.started <= at) {
            return false;
        }
        if platform::front() != Some(frame.pid) {
            self.invalidate();
            return false;
        }
        if self.pid != Some(frame.pid) {
            // A previous input can switch the foreground after the first
            // post-input frame. Keep its receipt, retire the old proposals.
            self.invalidate();
            self.pid = Some(frame.pid);
        }
        true
    }

    fn receive(&mut self) {
        for reply in self.rx.try_iter() {
            timing!(
                "OSKV voice · proposal r={} point={:?} age_ms={}",
                reply.ticket.revision,
                reply.point(),
                reply.frame.started.elapsed().as_millis()
            );
            self.live.receive(reply);
        }
    }

    // The proposed target, if it is still the same on this frame.
    fn candidate(&self, frame: &Frame) -> Option<((u32, u32), Option<Control>)> {
        let (_, reply) = self.live.aim.as_ref()?;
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
    }

    fn start_aim(&mut self, point: (u32, u32), target: Option<Control>, frame: &Frame) {
        // A proposal can be older than the pointer animation when
        // another command held the desktop. Start travel only now.
        if let Some((at, reply)) = self.live.aim.as_mut() {
            *at = Instant::now();
            reply.trace.mark("aim.live");
        }
        self.aim = Some((point, target));
        timing!(
            "OSKV voice · aim point={point:?} frame={} panel={}",
            frame.number,
            matches!(target, Some(Control::Panel { .. }))
        );
    }

    // The remaining clicks of an explicit sequence retain the original
    // planning frame, which predates the first click.
    pub(super) fn request(
        &mut self,
        action: Action,
        target: Option<Control>,
        pid: i32,
    ) -> Result<Event> {
        let (_, reply) = self.live.aim.as_mut().ok_or(crate::action::STALE)?;
        let first = self.live.sent.is_none_or(|at| reply.frame.started > at);
        let display = reply.frame.screen.display;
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
            secret: None,
            name: None,
            pid,
            display,
            first_in_call: first,
            created: Instant::now(),
            trace: reply.trace.clone(),
            origin: Origin::Speech,
        }))
    }

    pub(super) fn sent(&mut self, request: Request) {
        if let Some(step) = self.sending.take().and_then(|sending| sending.step) {
            self.progress.commit(step);
        }
        let receipt = Note::about(
            &request.action,
            format!(
                "{} already sent. Check the screen and continue without repeating it.",
                request.action.description()
            ),
        );
        let click = matches!(request.action, Action::Click { .. });
        // This click can hide what the model read.
        let aim = self.live.aim.as_mut();
        let memo = aim.and_then(|(_, reply)| reply.memo.take());
        self.receipts.extend(memo.as_deref().map(Note::memo));
        self.live.commit(request.action);
        self.pending = None;
        self.receipts.push(receipt);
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

fn preview(session: &Session, command: Command, frame: &Frame, trace: &Trace) -> Result<Decision> {
    let provider = {
        let _span = trace.stage("provider");
        session.planner()
    }?;
    // Keychain approval can outlive the preview's entire validity window.
    if frame.started.elapsed() >= MAX_AGE {
        return Err(crate::session::EXPIRED);
    }
    let model = Planner::new(provider, command)
        .with_preferences(session.preferences().instructions.clone())
        .with_memo(session.preferences().memo);
    model.live_decision(&frame.screen.pixels, MAX_AGE)
}

// The clicks that can be sent early. The endpoint gets the whole decision.
fn proposal(
    response: Result<Decision>,
    ticket: Ticket,
    previous: Option<(u32, u32)>,
    send: impl FnOnce(Decision),
) -> Result<VecDeque<Action>> {
    let decision = response.inspect_err(|error| {
        timing!("OSKV voice · preview · {error}");
    })?;
    match decision.parts() {
        (_, Decision::Act(_, actions, _)) => {
            let clicks = live_clicks(actions);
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
                send(decision);
            }
            Ok(clicks)
        }
        _ => Ok(VecDeque::new()),
    }
}

pub(super) fn post_input_delay(target: Option<Control>, live: &Rolling) -> Duration {
    match target {
        Some(Control::Panel { .. } | Control::Close { .. }) => Duration::from_millis(310),
        // After commit, only the remainder of an explicit click_sequence
        // can have an aim. Start it on the first post-click frame. The
        // actual click still requires another frame during the new glide.
        None if live.aim.is_some() => Duration::ZERO,
        _ => Duration::from_millis(110),
    }
}
