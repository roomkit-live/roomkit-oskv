//! Voice turns, speculative proposals and handoff to the single UI writer.
mod control;
mod decoder;
mod handoff;
mod rolling;
mod segments;
#[cfg(test)]
pub(crate) mod tests;
mod turn;

use decoder::Decoder;
pub(crate) use handoff::Prepared;
use segments::{join_fragment, priority, stops};
use turn::Turn;

use crate::{
    action::{Action, ActionExt, Control},
    config::Result,
    delivery::Request,
    dialogue::Dialogue,
    frames::{Frame, Reader},
    planner::{Command, Decision, Planner},
    platform,
    providers::{SPEECH_ERROR as ERROR, Session},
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
// Finals come about 100 ms after the end of the speech. After this time, the
// person may have said the sentence again, so its words come too late.
const LATE: Duration = Duration::from_secs(10);
// A busy computer is not enough to explain this silence of the recognizer.
const SILENT: Duration = Duration::from_secs(30);
// Utterances that can wait for the recognizer.
const WAITING: usize = 4;
const NO_POST_INPUT_FRAME: &str =
    "No new screen image after the click. Check the active window and try again.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Off,
    Prepare,
    Live,
}

pub enum Event {
    Preempt {
        stop: bool,
        is_final: bool,
    },
    Interrupted(&'static str),
    /// The recognizer did not finish a sentence in time.
    Lost,
    Aim((u32, u32)),
    /// Send this click, then report it with `Conversation::sent`.
    Dispatch(Request),
    Final(Command, Option<Prepared>),
}

pub struct Conversation {
    pub(crate) provider: Arc<Session>,
    trace: crate::telemetry::Trace,
    decoder: Decoder,
    turns: VecDeque<Turn>,
    sent: usize,
    words: usize,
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
        let (input, mut audio) = tokio::sync::mpsc::channel(8);
        let ignore = async move { while audio.recv().await.is_some() {} };
        let session = Self {
            provider: Default::default(),
            trace: Default::default(),
            decoder: Decoder {
                input,
                output,
                task: Some(crate::runtime().spawn(ignore)),
                warming: None,
            },
            turns: (0..segments).map(|_| Turn::new(Some(5))).collect(),
            sent: 0,
            words: 0,
            dialogue: Dialogue::default(),
        };
        (session, tx)
    }
    /// The recognizer gave no reply in time for what was said so far.
    #[cfg(test)]
    pub(crate) fn test_late(&mut self) {
        let end = Instant::now() - LATE - Duration::from_secs(1);
        for turn in &mut self.turns {
            turn.ended = Some(end);
        }
    }
    /// A call in which the model proposed this click before the final words.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn test_click(frame: Arc<Frame>, click: Action) -> (Self, Sender<(bool, String)>) {
        let (mut session, words) = Self::test_input(1);
        let turn = &mut session.turns[0];
        turn.pid = Some(frame.pid);
        turn.live = rolling::Rolling::proposing(frame, [click].into());
        (session, words)
    }
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn test_receipts(&self) -> &[crate::planner::Note] {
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
            words: 0,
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
            turn.discard();
        }
    }
    /// Ignore the segment that just ended, but not the ones before it.
    pub fn discard_last(&mut self) {
        if let Some(turn) = self.turns.back_mut() {
            turn.discard();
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
    /// Whether something that was said still counts.
    pub fn pending(&self) -> bool {
        self.turns.iter().any(|t| !t.discarded)
    }
    /// Whether the recognizer still has to reply, even with words to ignore.
    pub fn unanswered(&self) -> bool {
        !self.turns.is_empty()
    }
    /// A number that changes with each new word.
    pub fn words(&self) -> usize {
        self.words
    }
    /// Whether the sentence in progress asks for something else so far.
    pub fn redirecting(&self) -> bool {
        self.turns.iter().any(|t| t.redirecting && !t.discarded)
    }
    /// Send the utterance so far to the recognizer. False if too many others
    /// wait for it: the next call sends this one from its start.
    pub fn feed(
        &mut self,
        pcm: &[i16],
        speech: Option<(Instant, Instant)>,
        pid: Option<i32>,
    ) -> Result<bool> {
        let end = speech.is_some();
        if self.sent == 0 {
            if self.turns.len() >= WAITING {
                return Ok(false);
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
        Ok(true)
    }
    pub fn poll(
        &mut self,
        video: Option<&Reader>,
        mode: Mode,
        busy: bool,
    ) -> Result<Option<Event>> {
        if let Some(event) = self.read_transcripts(busy)? {
            return Ok(Some(event));
        }
        self.turns.retain(|t| !(t.discarded && t.live.is_final));
        if self.give_up_late()? {
            return Ok(Some(Event::Lost));
        }
        if join_fragment(&mut self.turns, Instant::now())? {
            return Ok(None);
        }
        let last = self.turns.len() == 1;
        let Some(turn) = self.turns.front_mut() else {
            return Ok(None);
        };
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
        self.finish_turn()
    }

    // Drop the sentences that the recognizer did not finish in time. Each keeps
    // its slot for the reply. True if the person has to say one again.
    fn give_up_late(&mut self) -> Result<bool> {
        let mut lost = false;
        for turn in self.turns.iter_mut().filter(|t| !t.live.is_final) {
            let waited = turn.ended.map_or(Duration::ZERO, |end| end.elapsed());
            if waited > SILENT {
                return Err(ERROR);
            }
            if waited > LATE && !turn.discarded {
                timing!("OSKV voice · late waited_ms={}", waited.as_millis());
                // The first words of a stop were enough to obey it.
                turn.lost = !turn.stopping;
                lost |= turn.lost;
                turn.discard();
            }
        }
        Ok(lost)
    }

    fn read_transcripts(&mut self, busy: bool) -> Result<Option<Event>> {
        loop {
            let (end, text) = match self.decoder.output.try_recv() {
                Ok(transcript) => transcript,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => return Err(ERROR),
            };
            let mut turns = self.turns.iter();
            let index = turns.position(|t| !t.live.is_final).ok_or(ERROR)?;
            let t = &mut self.turns[index];
            if t.discarded {
                t.live.is_final = end;
                // A request that comes too late could surprise. A stop cannot.
                if busy && end && t.lost && stops(&text) {
                    t.trace.mark("stop");
                    return Ok(Some(Event::Preempt {
                        stop: true,
                        is_final: true,
                    }));
                }
                continue;
            }
            t.trace.mark(if end { "stt.final" } else { "stt.partial" });
            if !text.is_empty() {
                self.words += 1;
            }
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
            let event = priority(&mut self.turns, index, busy);
            if event.is_some() {
                return Ok(event);
            }
        }
    }

    fn finish_turn(&mut self) -> Result<Option<Event>> {
        let mut turn = self.turns.pop_front().ok_or(ERROR)?;
        // A noise after an unfinished sentence adds nothing to it.
        let text = turn.text().trim().to_owned();
        if text.is_empty() {
            turn.trace.mark("empty");
            return Ok(None);
        }
        let plan = turn.take_plan();
        let command = Command::Transcript {
            text,
            trace: turn.trace,
            receipts: turn.receipts,
            dialogue: self.dialogue.snapshot(),
        };
        Ok(Some(Event::Final(command, plan)))
    }
}
