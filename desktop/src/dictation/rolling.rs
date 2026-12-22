//! Concurrent proposals for a changing transcript and a single desktop writer.
use super::{Action, ActionExt, Control, Frame, MAX_AGE, control::retracts, platform};
use crate::intent::TranscriptRevision;
use std::{collections::VecDeque, sync::Arc, time::Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ticket {
    pub(crate) epoch: usize,
    pub(crate) revision: u64,
}
pub(crate) struct Reply {
    pub(crate) trace: crate::telemetry::Trace,
    pub(crate) ticket: Ticket,
    pub(crate) frame: Arc<Frame>,
    pub(crate) actions: crate::config::Result<VecDeque<Action>>,
    pub(crate) partial: bool,
}
impl Reply {
    pub(crate) fn first(&self) -> Option<&Action> {
        self.actions.as_ref().ok()?.front()
    }
    pub(crate) fn point(&self) -> Option<(u32, u32)> {
        self.first()?.point()
    }
}

pub(super) fn nearby((x, y): (u32, u32), (u, v): (u32, u32)) -> bool {
    x.abs_diff(u) <= 3 && y.abs_diff(v) <= 3
}

// Bind each request to a transcript revision and a desktop generation.
// Only the event loop that owns this state may commit a gesture.
#[derive(Default)]
pub(crate) struct Rolling {
    pub(crate) revisions: TranscriptRevision,
    pub(crate) text: String,
    pub(crate) revision: u64,
    pub(crate) is_final: bool,
    pub(crate) epoch: usize,
    pub(crate) launched: Option<Ticket>,
    // At most two running calls and one pointer motion.
    pub(crate) anchors: Vec<(Ticket, String)>,
    pub(crate) partial_miss: Option<Ticket>,
    pub(crate) aim: Option<(Instant, Reply)>,
    pub(crate) sent: Option<Instant>,
    pub(crate) errors: usize,
    pub(crate) history: Vec<Action>,
    pub(crate) in_flight: usize,
}

impl Rolling {
    /// The state after a first reply to “Click here”.
    #[cfg(test)]
    pub(crate) fn proposing(frame: Arc<Frame>, actions: VecDeque<Action>) -> Self {
        let mut live = Self::default();
        live.update(false, "Click here".into());
        let ticket = live.reserve(&frame).unwrap();
        live.receive(Reply {
            trace: Default::default(),
            ticket,
            frame,
            actions: Ok(actions),
            partial: false,
        });
        live
    }
    pub(crate) fn invalidate(&mut self) {
        self.epoch += 1;
        self.aim = None;
        self.anchors.clear();
        self.partial_miss = None;
    }
    pub(crate) fn update(&mut self, is_final: bool, text: String) {
        assert!(!self.is_final);
        let (revision, change) = if is_final {
            self.revisions.finish(&text)
        } else {
            self.revisions.update(&text)
        };
        if change == "withdrawn" {
            self.invalidate();
        } else if matches!(change, "revised" | "extended") {
            // A correction to words the model never heard cannot rewrite
            // its input. Compare each submitted prefix with the new text.
            // Added words keep a proposal unless they take the request back.
            self.anchors.retain(|(_, prefix)| {
                let mut comparison = TranscriptRevision::default();
                comparison.update(prefix);
                matches!(comparison.finish(&text).1, "unchanged" | "extended")
                    && !retracts(prefix, &text)
            });
            if self
                .aim
                .as_ref()
                .is_some_and(|(_, p)| !self.anchors.iter().any(|(t, _)| *t == p.ticket))
            {
                self.aim = None;
            }
        }
        self.text = text;
        self.revision = revision;
        self.is_final = is_final;
        // Let a provisional refusal fall back to the final transcript.
        if is_final && self.partial_miss == Some(self.ticket()) {
            self.invalidate();
        }
    }
    pub(crate) fn ticket(&self) -> Ticket {
        Ticket {
            epoch: self.epoch,
            revision: self.revision,
        }
    }
    pub(crate) fn reserve(&mut self, frame: &Frame) -> Option<Ticket> {
        let ticket = self.ticket();
        if !self.revisions.current(self.revision)
            || self.in_flight >= 2
            || self.launched == Some(ticket)
            || self.sent.is_some_and(|sent| frame.started <= sent)
        {
            return None;
        }
        self.launched = Some(ticket);
        self.anchors.push((ticket, self.text.clone()));
        self.in_flight += 1;
        Some(ticket)
    }
    pub(crate) fn receive(&mut self, reply: Reply) {
        self.in_flight -= 1;
        let t = reply.ticket;
        if reply.actions.is_err() {
            self.errors += 1;
        }
        if !self.anchors.iter().any(|(id, _)| *id == t) {
            return;
        }
        self.anchors
            .retain(|(id, _)| id.revision > t.revision || (*id == t && reply.point().is_some()));
        let Some(point) = reply.point() else {
            self.aim = None;
            if reply.partial {
                self.partial_miss = Some(t);
                if self.is_final && t == self.ticket() {
                    self.invalidate();
                }
            }
            return;
        };
        // Suppress a repeated proposal from the same utterance and don't
        // restart the pointer motion on tiny variations.
        if self
            .history
            .last()
            .and_then(Action::point)
            .is_some_and(|prev| nearby(prev, point))
        {
            self.aim = None;
            return;
        }
        if let Some((_, previous)) = self.aim.as_mut()
            && previous.point().is_some_and(|p| nearby(p, point))
        {
            // A newer decision for the same pixel neighborhood must
            // preserve the original hit test, frame and pointer trajectory.
            previous.ticket = reply.ticket;
            return;
        }
        self.aim = Some((Instant::now(), reply));
    }
    pub(crate) fn ready(&mut self, now: &Frame, control: Option<Control>) -> Option<Action> {
        let (at, reply) = self.aim.as_ref()?;
        if at.elapsed() < platform::AIM_TIME || now.started <= *at {
            return None;
        }
        let a = reply.first()?;
        if self.expired(Instant::now())
            || reply.frame.pid != now.pid
            || a.validate(now.screen.pixels.dimensions()).is_err()
            || a.change(&reply.frame.screen, &now.screen, control)
                .is_some()
        {
            self.aim = None;
            return None;
        }
        Some(a.clone())
    }
    // For a sequence, each successful check renews the deadline. All
    // targets are still compared against the original image of the pad.
    pub(crate) fn expired(&self, at: Instant) -> bool {
        self.aim.as_ref().is_none_or(|(_, r)| {
            let start = r.frame.started.max(self.sent.unwrap_or(r.frame.started));
            at.saturating_duration_since(start) >= MAX_AGE
        })
    }
    pub(crate) fn commit(&mut self, action: Action) {
        let rest = self.aim.take().and_then(|(_, mut reply)| {
            let actions = reply.actions.as_mut().ok()?;
            if actions.pop_front()? != action || actions.is_empty() {
                return None;
            }
            let (_, text) = self.anchors.iter().find(|(id, _)| *id == reply.ticket)?;
            Some((reply, text.clone()))
        });
        self.history.push(action);
        let at = Instant::now();
        self.sent = Some(at);
        self.invalidate();
        // Retire all concurrent proposals. Only the explicit remainder of
        // this sequence can continue, including intentionally repeated keys.
        if let Some((mut reply, prefix)) = rest {
            reply.ticket.epoch = self.epoch;
            self.anchors.push((reply.ticket, prefix));
            self.aim = Some((at, reply));
        }
    }
}
