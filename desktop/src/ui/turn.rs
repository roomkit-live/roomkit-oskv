//! The command that runs, and the one that waits for its end.
use super::*;
use std::sync::mpsc::{Receiver, TryRecvError};

/// The plan of the next command, made while the current one ends.
pub(super) struct Lookahead {
    pub(super) job: Job,
    pub(super) pid: i32,
    pub(super) started: Instant,
}

impl Lookahead {
    pub(super) fn fresh(&self, front: Option<i32>) -> bool {
        front == Some(self.pid) && self.started.elapsed() < Duration::from_secs(3)
    }
}

#[derive(Default)]
pub(super) struct Turn {
    pub(super) job: Option<Job>,
    // The agent that waits for the outcome of the job.
    pub(super) caller: Option<crate::mcp::Call>,
    // The application in front, as the agent knows it.
    pub(super) front: Option<agent::Front>,
    pub(super) approval: Option<approval::Prompt>,
    // A gesture that waits for the pointer or for the bar to move away.
    pub(super) pending: Option<Delivery>,
    // The bar stays away from this target.
    pub(super) avoid: Option<Pos2>,
    pub(super) aimed: Option<Instant>,
    pub(super) queued: Option<Command>,
    // The application that the job is planning on.
    pub(super) planning: Option<i32>,
    pub(super) lookahead: Option<Lookahead>,
    pub(super) attempts: u8,
    pub(super) hang_up_check: Option<Receiver<()>>,
}

impl App {
    pub(super) fn provider_session(&self) -> std::sync::Arc<crate::providers::Session> {
        #[cfg(all(test, target_os = "linux"))]
        if let Some(session) = &self.bench_session {
            return session.clone();
        }
        self.call.dictation.as_ref().map_or_else(
            || crate::providers::Session::new(&self.preferences),
            |call| call.provider.clone(),
        )
    }

    pub(super) fn video(&mut self) -> crate::frames::Reader {
        self.video
            .get_or_insert_with(|| crate::frames::LiveScreen::start(self.recording.trace.clone()))
            .reader()
    }

    /// The exchanges that the next command can refer to. While the microphone
    /// is open, what is typed belongs to the same conversation.
    fn dialogue(&mut self) -> &mut Dialogue {
        match &mut self.call.dictation {
            Some(dictation) => &mut dictation.dialogue,
            None => &mut self.typed,
        }
    }

    /// What was typed in the bar, with the exchanges before it.
    pub(super) fn typed_command(&mut self, text: String) -> Command {
        let trace = self.command_trace().turn("text");
        // The person at the computer may not be the one on the phone.
        let alone = self.call.phone.is_some();
        let dialogue = if alone {
            String::new()
        } else {
            self.dialogue().snapshot()
        };
        let command = Command::Text {
            text,
            dialogue,
            trace,
        };
        if !alone {
            self.dialogue().begin(&command);
        }
        command
    }

    pub(super) fn submit(&mut self, command: Command) {
        self.submit_with_plan(command, None);
    }

    pub(super) fn submit_with_plan(&mut self, command: Command, initial: Option<Prepared>) {
        if self.turn.job.is_some() {
            return;
        }
        self.caption.clear();
        let spoken = command.spoken();
        let mut job = if self.demo() {
            Job::demo(match command {
                Command::Text { text, .. } | Command::Agent(text, _) => text,
                _ => tr("Try approval").into(),
            })
        } else if !self.controls_desktop() {
            let session = self.provider_session();
            let trace = command.trace();
            let mut job =
                Job::conversation(move || crate::planner::Planner::configured(command, &session));
            job.trace = trace;
            job
        } else {
            // A new spoken command needs the same focus restoration as a
            // typed one. Never undo an app switch initiated by a live click.
            if !matches!(&command, Command::Transcript { receipts, .. } if !receipts.is_empty()) {
                platform::restore(self.target);
            }
            Job::prepare(
                command,
                self.review,
                initial,
                self.provider_session(),
                self.video(),
            )
            .commit()
        };
        job.spoken = spoken;
        self.turn.job = Some(job);
        self.navigate(Page::Bar);
    }

    pub(super) fn anticipate_followup(&mut self, initial: Option<Prepared>) {
        if !self.controls_desktop()
            || self.review
            || self.turn.lookahead.is_some()
            || self.turn.attempts >= 2
            || self.turn.approval.is_some()
            || self.turn.pending.is_some()
        {
            return;
        }
        let (Some(pid), Some(command), Some(video)) =
            (self.turn.planning, &self.turn.queued, &self.video)
        else {
            return;
        };
        if platform::front() != Some(pid) {
            return;
        }
        timing!(
            "OSKV lookahead · planning · frame={}",
            video.reader().number()
        );
        self.turn.attempts += 1;
        self.turn.lookahead = Some(Lookahead {
            pid,
            started: Instant::now(),
            job: Job::prepare(
                command.clone(),
                false,
                initial,
                self.provider_session(),
                video.reader(),
            ),
        });
    }

    pub(super) fn queue_followup(
        &mut self,
        command: Command,
        initial: Option<Prepared>,
    ) -> Result<()> {
        let job = self.turn.job.as_ref().ok_or("No active command.")?;
        let Command::Transcript { text: extra, .. } = &command else {
            unreachable!()
        };
        // Refuse it before the worker or the next turn can see a part of it.
        if let Some(Command::Transcript { text, .. }) = &self.turn.queued
            && text.len() + 1 + extra.len() > 8192
        {
            let refused = tr("Follow-up too long. The current task continues.");
            self.caption.finish(refused.into(), true);
            return Ok(());
        }
        command.trace().link("queued", &job.trace);
        job.follow_up(extra);
        if let Some(Command::Transcript { text, trace, .. }) = &mut self.turn.queued {
            command.trace().link("merged", trace);
            text.push(' ');
            text.push_str(extra);
        } else {
            self.turn.queued = Some(command);
        }
        self.turn.lookahead = None;
        self.turn.attempts = 0;
        self.turn.hang_up_check = None;
        self.anticipate_followup(initial);
        Ok(())
    }

    pub(super) fn incorporated(&mut self, segment: &str) {
        // Another final may have arrived since the worker read this one.
        // Only remove the acknowledged prefix, never the next instruction.
        let Some(Command::Transcript { text, trace, .. }) = self.turn.queued.as_mut() else {
            return;
        };
        let previous = trace.clone();
        if text == segment {
            self.turn.queued = None;
        } else if text
            .strip_prefix(segment)
            .is_some_and(|s| s.starts_with(' '))
        {
            text.drain(..=segment.len());
        } else {
            return;
        }
        if let Some(job) = &self.turn.job {
            previous.link("incorporated", &job.trace);
        }
        if let Some(dictation) = &mut self.call.dictation {
            dictation.dialogue.incorporate(segment);
            dictation.dialogue.refresh(&mut self.turn.queued);
        }
        self.turn.lookahead = None;
        self.turn.hang_up_check = None;
        timing!(
            "OSKV voice · incorporated queued={}",
            self.turn.queued.is_some()
        );
    }

    pub(super) fn invalidate_lookahead(&mut self) {
        self.turn.planning = None;
        if self.turn.lookahead.take().is_some() {
            timing!("OSKV lookahead · discarded");
        }
    }

    pub(super) fn finish(&mut self, outcome: Result<String>) {
        if let Some(job) = &self.turn.job {
            if outcome == Err(crate::confirmation::SECURE) {
                job.trace.mark("input.secure");
            }
            job.trace.mark(if outcome.is_ok() {
                "job.ok"
            } else {
                "job.error"
            });
        }
        timing!(
            "OSKV turn · success={} queued={} speaking={}",
            outcome.is_ok(),
            self.turn.queued.is_some(),
            self.speaking()
        );
        if let Some(delivery) = self.turn.pending.take() {
            self.tell_agent_stopped(&delivery);
        }
        if let Some(caller) = self.turn.caller.take() {
            caller.finish(outcome.clone());
        }
        let interrupted =
            self.turn.job.is_some() && (self.speaking() || self.turn.queued.is_some());
        // The early returns below suppress the reply, not the user's words.
        let displayed = outcome.as_deref().ok().filter(|_| !interrupted);
        self.dialogue().finish(outcome.is_ok(), displayed);
        let prepared = self.turn.lookahead.take();
        self.clear_turn();
        let next = self.turn.queued.take();
        if outcome.is_ok() {
            if let Some(command) = next {
                self.start_next(command, prepared);
                return;
            }
            if self.speaking() {
                // A following dictation is in progress. Keep the microphone
                // indicator visible and let that utterance finish normally.
                return;
            }
        }
        self.show_outcome(outcome, interrupted);
    }

    fn start_next(&mut self, command: Command, prepared: Option<Lookahead>) {
        if !self.available() {
            self.call.mic = None;
            self.call.dictation = None;
            self.call.phone = None;
            return;
        }
        if let Some(dictation) = &mut self.call.dictation {
            dictation.dialogue.begin(&command);
        }
        if let Some(plan) = prepared.filter(|p| p.fresh(platform::front())) {
            timing!(
                "OSKV lookahead · committed · overlap_ms={}",
                plan.started.elapsed().as_millis()
            );
            self.caption.clear();
            self.turn.job = Some(plan.job.commit());
        } else {
            self.submit(command);
        }
    }

    // Show the reply or the reason of the interruption.
    fn show_outcome(&mut self, outcome: Result<String>, interrupted: bool) {
        let error = outcome.is_err();
        if let Err(reason) = &outcome {
            if let Some(dictation) = &mut self.call.dictation {
                // Dictation needs the rest of the segment to line up decoder replies.
                dictation.discard_pending();
            }
            timing!(
                "OSKV turn · interrupted · listening={} muted={} reason={reason}",
                self.call.mic.is_some(),
                self.call.muted
            );
        }
        let mut text = outcome.unwrap_or_else(|reason| tr(reason).into());
        if interrupted {
            text.push_str(tr(" The next utterance was cancelled."));
        }
        if error && self.call.mic.is_some() {
            text.push_str(tr(" Still listening."));
        }
        if !error && *crate::timings::REPLIES {
            timing!("OSKV voice · reply text={text:?}");
        }
        self.caption.finish(text, error);
        self.navigate(Page::Bar);
    }

    pub(super) fn decline(&mut self) {
        timing!("OSKV approval · cancelled");
        self.finish(Err("Gesture cancelled."));
    }

    pub(super) fn cancel(&mut self) {
        // Closing the microphone can take time. Stop the task and release a held
        // button first.
        self.call.dictation = None;
        self.clear_turn();
        self.caption.clear();
        self.call = Call::default();
        self.held = None;
        self.turn.queued = None;
        self.navigate(Page::Bar);
    }

    /// Send the events of the running job to the window, until one needs it.
    pub(super) fn poll_job(&mut self, ctx: &Context) {
        // Drain available text before painting so a burst of small deltas
        // cannot delay an approval, gesture or completed turn.
        while let Some(job) = &self.turn.job {
            match job.events.try_recv() {
                Ok(event) => {
                    if self.job_event(ctx, event) {
                        return;
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.finish(Err("The command was interrupted."));
                    return;
                }
                Err(TryRecvError::Empty) => return,
            }
        }
    }

    // True if the window must be painted before the next event.
    fn job_event(&mut self, ctx: &Context, event: Event) -> bool {
        match event {
            Event::Incorporated(segment) => {
                self.incorporated(&segment);
                return false;
            }
            Event::Planning(pid) => {
                // An observation with no intervening input does not
                // retire a follow-up already planned on this desktop.
                if self.turn.planning != Some(pid) {
                    self.invalidate_lookahead();
                    self.turn.planning = Some(pid);
                }
                self.anticipate_followup(None);
                return false;
            }
            Event::Text(text) => {
                if !self.speaking() && self.turn.queued.is_none() {
                    self.caption.append(&text);
                }
                return false;
            }
            Event::ClearText => {
                self.caption.clear();
                return false;
            }
            Event::Finished(Ok(Outcome::HangUp)) => {
                if let Some(job) = &self.turn.job {
                    job.trace.mark("hang_up");
                }
                self.remote_hang_up();
            }
            Event::Finished(Ok(Outcome::Reply(text))) => self.finish(Ok(text)),
            Event::Finished(Err(error)) => self.finish(Err(error)),
            Event::Aim(point) => self.aim(Display::controlled(ctx).point(point), false),
            Event::Approval(request) => self.show_approval(ctx, request),
            Event::Dispatch(request) => {
                self.invalidate_lookahead();
                self.look_for_agent(request.pid);
                self.deliver(ctx, Delivery::new(request));
            }
        }
        true
    }

    // One check per queued revision, while an approval is shown. It can only
    // cancel the pending gesture. Its receiver is discarded with the owning turn.
    pub(super) fn asked_to_hang_up(&mut self) -> bool {
        if self.demo() || self.turn.approval.is_none() {
            return false;
        }
        let (Some(job), Some(queued)) = (&self.turn.job, &self.turn.queued) else {
            return false;
        };
        if self.turn.hang_up_check.is_none() {
            let check = job.check_hang_up(queued.clone(), self.provider_session());
            self.turn.hang_up_check = Some(check);
        }
        let asked = self.turn.hang_up_check.as_ref();
        let asked = asked.is_some_and(|check| check.try_recv().is_ok());
        if asked && let Some(queued) = &self.turn.queued {
            queued.trace().mark("hang_up");
        }
        asked
    }

    pub(super) fn clear_turn(&mut self) {
        self.invalidate_lookahead();
        self.turn.hang_up_check = None;
        if let Some(job) = &self.turn.job {
            job.trace.mark("job.closed");
        }
        self.turn.job = None;
        // A command that did not end normally leaves no exchange. A microphone
        // or a phone may have opened since it was typed.
        self.dialogue().finish(false, None);
        self.typed.finish(false, None);
        if let Some(delivery) = self.turn.pending.take() {
            self.tell_agent_stopped(&delivery);
        }
        self.turn.caller = None;
        self.turn.front = None;
        self.turn.avoid = None;
        self.turn.aimed = None;
        self.turn.approval = None;
    }
}
