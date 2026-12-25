//! A voice call, from the microphone to its end.
use super::*;
use crate::dictation::{Conversation, Event as LiveEvent, Mode};

const TOO_LONG: &str =
    "OSKV ignored over 30 seconds of sound without a pause. Pause, then try again.";
const LOST: &str = "OSKV could not transcribe a sentence in time. Say it again.";

#[derive(Default)]
pub(super) struct Call {
    pub(super) dictation: Option<Conversation>,
    pub(super) mic: Option<Mic>,
    // The demo shows a call without a microphone.
    pub(super) simulated: bool,
    pub(super) muted: bool,
    // A phone on WhatsApp replaces the local microphone. Dropping it hangs up.
    pub(super) phone: Option<phone::Remote>,
}

impl Call {
    pub(super) fn active(&self) -> bool {
        self.dictation.is_some()
            || self.mic.is_some()
            || self.simulated
            || self.muted
            || self.phone.is_some()
    }

    pub(super) fn speaking(&self) -> bool {
        if self.dictation.as_ref().is_some_and(|s| s.pending()) {
            return true;
        }
        self.mic.as_ref().is_some_and(Mic::active)
    }
}

impl App {
    pub(super) fn in_call(&self) -> bool {
        self.call.active()
    }

    pub(super) fn speaking(&self) -> bool {
        self.call.speaking()
    }

    /// Whether the person is speaking, waits for what they said or is on the
    /// phone. A microphone that only waits for words can be set aside.
    pub(super) fn engaged(&self) -> bool {
        self.call.phone.is_some() || self.speaking() || (self.in_call() && self.turn.job.is_some())
    }

    /// Close the microphone of the computer while an agent has control.
    pub(super) fn hold_call(&mut self) {
        if !self.in_call() {
            return;
        }
        timing!("OSKV audio · held");
        let mut call = std::mem::take(&mut self.call);
        self.end_call();
        if let Some(mic) = &mut call.mic {
            mic.hold();
        }
        self.held = Some(call);
    }

    /// Listen again, as before the agent took control.
    pub(super) fn resume_call(&mut self) {
        if self.turn.caller.is_some() {
            return;
        }
        let Some(mut call) = self.held.take() else {
            return;
        };
        timing!("OSKV audio · resumed");
        let resumed = call.mic.as_mut().map_or(Ok(()), Mic::resume);
        self.call = call;
        if let Err(reason) = resumed {
            self.voice_failure(reason);
        }
    }

    pub(super) fn voice(&mut self) {
        if self.in_call() {
            self.cancel();
        } else if self.turn.caller.is_some() {
            let refused = tr("An agent controls the computer. The microphone stays off.");
            self.caption.finish(refused.into(), false);
        } else if self.page == Page::Bar && self.text.is_empty() {
            if !self.demo() {
                self.speech_setup.refresh();
            }
            if !self.demo() && !self.speech_setup.available() {
                if self.turn.job.is_none() {
                    self.navigate(Page::Voice);
                }
            } else if self.turn.job.is_some() || self.available() {
                self.caption.clear();
                self.start_listening();
            }
        }
    }

    pub(super) fn start_listening(&mut self) {
        self.call.muted = false;
        if self.demo() {
            self.call.simulated = true;
            return;
        }
        match Conversation::start(
            self.command_trace(),
            crate::providers::Session::new(&self.preferences),
        ) {
            Ok(session) => {
                self.converse(session);
                platform::restore(self.target);
            }
            Err(e) => self.voice_failure(e),
        }
    }

    // What was typed just before goes on by voice, but not with a phone.
    pub(super) fn converse(&mut self, mut session: Conversation) {
        if self.call.phone.is_none() {
            session.dialogue = std::mem::take(&mut self.typed);
        }
        self.call.dictation = Some(session);
    }

    pub(super) fn toggle_mute(&mut self) {
        timing!("OSKV audio · mute={}", !self.call.muted);
        if self.call.muted {
            self.start_listening();
        } else if self.in_call() {
            // Release the device and discard the partial phrase, pre-roll and
            // outstanding guesses. A committed command keeps its approval.
            self.call.mic = None;
            self.call = Call {
                muted: true,
                phone: self.call.phone.take(),
                ..Call::default()
            };
            self.turn.avoid = None;
            if !self.demo() {
                platform::restore(self.target);
            }
        }
    }

    pub(super) fn remote_hang_up(&mut self) {
        timing!("OSKV audio · hang_up");
        self.cancel();
        self.caption.finish(tr("Listening ended.").into(), false);
    }

    pub(super) fn preempt(&mut self, stop: bool, is_final: bool) {
        timing!(
            "OSKV voice · preempt kind={} is_final={is_final} busy={} queued={} pending={} approval={}",
            if stop { "stop" } else { "redirect" },
            self.turn.job.is_some(),
            self.turn.queued.is_some(),
            self.turn.pending.is_some(),
            self.turn.approval.is_some()
        );
        // poll_mic runs before dispatch. Disconnect the old writer, including
        // any gesture already travelling, before the event loop can send it.
        // Keep the decoder and the interrupting utterance alive.
        self.clear_turn();
        self.turn.queued = None;
        self.turn.attempts = 0;
        self.caption.clear();
        self.navigate(Page::Bar);
        if stop {
            self.caption
                .finish(tr("Task stopped. Still listening.").into(), false);
        }
    }

    pub(super) fn voice_failure(&mut self, reason: &'static str) {
        timing!("OSKV audio · session_failed · reason={reason}");
        let mut text = String::from(tr(reason));
        if self.turn.job.as_ref().is_some_and(|job| !job.spoken) {
            self.end_call();
            text.push_str(tr(" The current task continues."));
        } else {
            self.cancel();
        }
        self.caption.finish(text, true);
    }

    // Drop everything that was spoken. A typed task keeps its approval and
    // the space cleared around its target.
    pub(super) fn end_call(&mut self) {
        self.invalidate_lookahead();
        self.turn.hang_up_check = None;
        self.turn.queued = None;
        self.call = Call::default();
        if self.turn.aimed.is_none() {
            self.turn.avoid = None;
        }
    }

    pub(super) fn dictation_mode(&self) -> Mode {
        if !self.controls_desktop()
            || self.review
            || self.page != Page::Bar
            || self.turn.queued.is_some()
        {
            Mode::Off
        } else if self.turn.job.is_none() {
            Mode::Live
        } else {
            Mode::Prepare
        }
    }

    pub(super) fn poll_dictation(&mut self, ctx: &Context) -> Result<()> {
        self.open_microphone()?;
        let mode = self.dictation_mode();
        if !self.hear()? {
            return Ok(());
        }
        let video = self.controls_desktop().then(|| self.video());
        let busy = self.turn.job.is_some();
        let Some(conversation) = self.call.dictation.as_mut() else {
            return Ok(());
        };
        let update = conversation.poll(video.as_ref(), mode, busy)?;
        if mode == Mode::Live && !conversation.aiming() {
            self.turn.avoid = None;
        }
        match update {
            Some(event) => self.heard(ctx, event),
            None => Ok(()),
        }
    }

    fn open_microphone(&mut self) -> Result<()> {
        if self.call.mic.is_none()
            && !self.demo()
            && let Some(session) = &mut self.call.dictation
            && session.ready()?
        {
            let source = match &self.call.phone {
                Some(phone) => phone.microphone(),
                None => crate::providers::microphone()?,
            };
            self.call.mic = Some(Mic::open(source)?);
            self.recording.trace.mark("mic.listening");
        }
        Ok(())
    }

    // Whether the recognizer has words to deal with.
    fn hear(&mut self) -> Result<bool> {
        let Some(mic) = self.call.mic.as_mut() else {
            return Ok(false);
        };
        let was_active = mic.active();
        let utterance = mic.tick()?;
        let Some(conversation) = self.call.dictation.as_mut() else {
            return Ok(false);
        };
        if let Some(utterance) = utterance {
            let kept = conversation.feed(&utterance.pcm, Some(utterance.speech), self.target)?;
            if utterance.cut {
                if kept {
                    conversation.discard_last();
                }
                self.unheard(TOO_LONG);
                return Ok(true);
            }
            if !kept {
                self.unheard(LOST);
                return Ok(true);
            }
        } else if mic.active() {
            if !was_active {
                self.caption.clear();
            }
            conversation.feed(mic.audio(), None, self.target)?;
        }
        Ok(conversation.unanswered())
    }

    // The microphone stays open, and a task that runs goes on.
    fn unheard(&mut self, reason: &'static str) {
        timing!("OSKV audio · unheard · reason={reason}");
        let mut text = String::from(tr(reason));
        if self.turn.job.is_some() {
            text.push_str(tr(" The current task continues."));
        }
        self.caption.finish(text, true);
    }

    fn heard(&mut self, ctx: &Context, event: LiveEvent) -> Result<()> {
        match event {
            LiveEvent::Preempt { stop, is_final } => self.preempt(stop, is_final),
            LiveEvent::Interrupted(reason) => self.finish(Err(reason)),
            LiveEvent::Lost => self.unheard(LOST),
            LiveEvent::Aim(point) => {
                let tip = Display::controlled(ctx).point(point);
                self.turn.avoid = Some(tip);
                self.previous_size = Vec2::ZERO;
                if let Some(c) = &mut self.cursor {
                    c.aim(tip, tr("Target"));
                }
            }
            LiveEvent::Dispatch(request) => self.turn.pending = Some(Delivery::new(request)),
            LiveEvent::Final(command, plan) if self.turn.job.is_some() => {
                self.queue_followup(command, plan)?;
            }
            LiveEvent::Final(command, plan) => {
                self.turn.avoid = None;
                if let Some(call) = &mut self.call.dictation {
                    call.dialogue.begin(&command);
                }
                self.submit_with_plan(command, plan);
            }
        }
        Ok(())
    }

    pub(super) fn redirecting(&self) -> bool {
        self.call
            .dictation
            .as_ref()
            .is_some_and(|s| s.redirecting())
    }

    /// A number that changes with each new word.
    pub(super) fn words(&self) -> usize {
        self.call.dictation.as_ref().map_or(0, Conversation::words)
    }

    pub(super) fn preview_aiming(&self) -> bool {
        self.call.dictation.as_ref().is_some_and(|s| s.aiming())
    }

    pub(super) fn poll_mic(&mut self, ctx: &Context) {
        if let Err(error) = self.poll_dictation(ctx) {
            self.voice_failure(error);
        }
    }
}
