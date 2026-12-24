//! An explicit microphone session spans successive utterances. A pause ends
//! only the current utterance. Dropping Mic closes the capture stream.
use crate::cause::report;
use crate::config::Result;
use crate::providers::MIC_ERROR as ERROR;
use earshot::{Detector, FRAME_SIZE};
use roomkit::voice::{AudioCaptureSource, AudioFrame, CaptureSubscription};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};
const RATE: u32 = 16000;
pub const MAX: usize = RATE as usize * 30;
// Blocks of silence, 432 ms in all, that end a speech.
const PAUSE: usize = 27;

pub struct Utterance {
    pub pcm: Vec<i16>,
    pub speech: (std::time::Instant, std::time::Instant),
    /// It lasted `MAX` without a pause, so nobody knows how it ends.
    pub cut: bool,
}

pub struct Mic {
    source: Arc<dyn AudioCaptureSource>,
    subscription: CaptureSubscription,
    input: Receiver<(AudioFrame, std::time::Instant)>,
    speech: Speech,
    last_sample: std::time::Instant,
    captured: std::time::Instant,
    pub level: f32,
}
impl Drop for Mic {
    fn drop(&mut self) {
        self.subscription.unsubscribe();
        self.source.close();
    }
}
impl Mic {
    /// Listen to the local microphone or to the phone of a WhatsApp call.
    pub fn open(source: Arc<dyn AudioCaptureSource>) -> Result<Self> {
        let (tx, input) = mpsc::sync_channel(64);
        let subscription = source
            .subscribe(
                Arc::new(move |frame| {
                    let _ = tx.try_send((frame.clone(), std::time::Instant::now()));
                }),
                Default::default(),
            )
            .map_err(|error| report("microphone · subscribe", error, ERROR))?;
        let mic = Self {
            source,
            subscription,
            input,
            speech: Speech::default(),
            last_sample: std::time::Instant::now(),
            captured: std::time::Instant::now(),
            level: 0.,
        };
        mic.source
            .start()
            .map_err(|error| report("microphone · start", error, ERROR))?;
        Ok(mic)
    }
    /// A person or a noise that has not paused for as long as `MAX`.
    #[cfg(test)]
    pub fn test_endless(&mut self) {
        self.speech.active = true;
        self.speech.command = vec![1; MAX];
        self.speech.total = MAX;
    }
    #[cfg(test)]
    pub fn test_input() -> (Self, Arc<roomkit::voice::MockCaptureSource>) {
        let source = Arc::new(roomkit::voice::MockCaptureSource::new(Default::default()).unwrap());
        (Self::open(source.clone()).unwrap(), source)
    }
    pub fn active(&self) -> bool {
        self.speech.active
    }
    /// Release the device and forget what it heard. The subscription of RoomKit
    /// outlives the stop, so `resume` opens the same source again.
    pub fn hold(&mut self) {
        self.source.stop();
        self.speech = Speech::default();
        self.level = 0.;
    }
    pub fn resume(&mut self) -> Result<()> {
        // A last block can arrive while the device closes.
        while self.input.try_recv().is_ok() {}
        self.last_sample = std::time::Instant::now();
        self.source
            .start()
            .map_err(|error| report("microphone · resume", error, ERROR))
    }
    pub fn tick(&mut self) -> Result<Option<Utterance>> {
        if !self.subscription.active() {
            return Err(report("microphone", "capture stopped", ERROR));
        }
        // The last callback can straddle a boundary between two commands.
        if self.speech.advance() {
            return Ok(self.finish());
        }
        loop {
            let chunk = match self.input.try_recv() {
                Ok((frame, captured)) if !frame.data.is_empty() => {
                    self.captured = captured;
                    frame.data
                }
                Err(TryRecvError::Empty)
                    if self.last_sample.elapsed() < std::time::Duration::from_secs(3) =>
                {
                    return Ok(None);
                }
                Ok(_) => return Err(report("microphone", "empty block", ERROR)),
                Err(TryRecvError::Empty) => {
                    return Err(report("microphone", "no sound for 3 s", ERROR));
                }
                Err(TryRecvError::Disconnected) => {
                    return Err(report("microphone", "capture closed", ERROR));
                }
            };
            self.last_sample = std::time::Instant::now();
            let samples = chunk
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(i16::from_le_bytes);
            let peak = samples.clone().map(i16::unsigned_abs).max().unwrap_or(0);
            self.level = (f32::from(peak) * 6. / 32768.).clamp(self.level * 0.84, 1.);
            self.speech.samples.extend(samples);
            if self.speech.advance() {
                return Ok(self.finish());
            }
        }
    }
    fn finish(&mut self) -> Option<Utterance> {
        if !self.speech.active {
            return None;
        }
        let cut = self.speech.quiet < PAUSE;
        let utterance = Utterance {
            cut,
            speech: self.speech.bounds(self.captured),
            pcm: std::mem::take(&mut self.speech.command),
        };
        // Keep the detector and unread samples, never replay the previous
        // utterance as pre-roll or reuse its speculative decision.
        self.speech.active = false;
        self.speech.skipping = cut;
        self.speech.voiced = 0;
        self.speech.quiet = 0;
        self.speech.total = 0;
        Some(utterance)
    }
    /// The current utterance so far, with its pre-roll.
    pub fn audio(&self) -> &[i16] {
        &self.speech.command
    }
}
#[derive(Default)]
struct Speech {
    vad: Detector,
    samples: VecDeque<i16>,
    command: Vec<i16>,
    pre: VecDeque<i16>,
    active: bool,
    // The rest of a speech that was too long is not a command of its own.
    skipping: bool,
    voiced: usize,
    quiet: usize,
    total: usize,
    onset: usize,
}
impl Speech {
    // Estimate acoustic boundaries from the callback timestamp and sample
    // offsets. Exclude pre-roll, trailing silence and unread callback data.
    fn bounds(&self, captured: std::time::Instant) -> (std::time::Instant, std::time::Instant) {
        let at = |sample| {
            captured
                - std::time::Duration::from_secs_f64(
                    (self.samples.len() + self.total - sample) as f64 / f64::from(RATE),
                )
        };
        (at(self.onset), at(self.revision()))
    }

    fn revision(&self) -> usize {
        self.total - self.quiet * FRAME_SIZE
    }
    // True at the end of a speech.
    fn advance(&mut self) -> bool {
        while self.samples.len() >= FRAME_SIZE {
            let mut frame = [0i16; FRAME_SIZE];
            for s in &mut frame {
                *s = self.samples.pop_front().unwrap();
            }
            self.total += FRAME_SIZE;
            let speech = self.vad.predict(&frame[..]).is_voice();
            if self.skipping {
                self.quiet = if speech { 0 } else { self.quiet + 1 };
                if self.quiet >= PAUSE {
                    self.quiet = 0;
                    self.skipping = false;
                }
            } else if !self.active {
                self.pre.extend(frame);
                if self.pre.len() > 8000 {
                    self.pre.drain(..FRAME_SIZE);
                }
                self.voiced = if speech { self.voiced + 1 } else { 0 };
                if self.voiced >= 5 {
                    self.active = true;
                    self.onset = self.total - self.voiced * FRAME_SIZE;
                    self.command.extend(self.pre.drain(..));
                }
            } else {
                self.command.extend(frame);
                self.quiet = if speech { 0 } else { self.quiet + 1 };
                if self.quiet >= PAUSE || self.command.len() >= MAX {
                    return true;
                }
            }
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_clock_ignores_preroll_and_trailing_silence() {
        let mut speech = Speech {
            total: 6 * RATE as usize,
            ..Default::default()
        };
        speech.onset = speech.total;
        speech.total += RATE as usize + 13 * FRAME_SIZE;
        speech.quiet = 13;
        speech.samples.extend([0; 32]);
        let captured = std::time::Instant::now();
        let (start, end) = speech.bounds(captured);
        assert_eq!((end - start).as_millis(), 1000);
        assert_eq!(
            (captured - end).as_micros(),
            ((13 * FRAME_SIZE + 32) * 1_000_000 / RATE as usize) as u128
        );
    }
    #[test]
    fn preview_matches_silence_only() {
        let mut speech = Speech {
            total: 50 * FRAME_SIZE,
            quiet: 12,
            ..Default::default()
        };
        let revision = speech.revision();
        speech.total += FRAME_SIZE;
        speech.quiet += 1;
        assert_eq!(speech.revision(), revision);
        speech.quiet = 0;
        assert_ne!(speech.revision(), revision);
    }
    #[test]
    fn device_lifetime_is_scoped_to_one_microphone_session() {
        let (mut mic, source) = Mic::test_input();
        source.feed(vec![0, 64, 0, 0].into()).unwrap();
        assert!(mic.tick().unwrap().is_none());
        assert_eq!(mic.level, 1.);
        assert_eq!(source.start_count(), 1);
        drop(mic);
        assert!(!source.started());
    }
    #[test]
    fn a_held_microphone_releases_the_device_and_forgets_what_it_heard() {
        let (mut mic, source) = Mic::test_input();
        mic.speech.active = true;
        mic.speech.command = vec![1; 512];
        mic.hold();
        assert!(!source.started() && !mic.active() && mic.audio().is_empty());
        source.feed(vec![0, 64, 0, 0].into()).unwrap();
        mic.resume().unwrap();
        assert!(source.started());
        assert!(mic.tick().unwrap().is_none());
        assert_eq!(mic.level, 0., "sound from before the return");
        source.feed(vec![0, 64, 0, 0].into()).unwrap();
        assert!(mic.tick().unwrap().is_none());
        assert_eq!(mic.level, 1.);
    }
    #[test]
    fn a_speech_without_a_pause_is_cut_and_its_rest_is_ignored() {
        let (mut mic, source) = Mic::test_input();
        let blocks = |n: usize| vec![0; 2 * n * FRAME_SIZE];
        mic.test_endless();
        source.feed(blocks(1).into()).unwrap();
        let utterance = mic.tick().unwrap().unwrap();
        assert!(utterance.cut && utterance.pcm.len() > MAX);
        assert!(mic.speech.skipping && !mic.active());
        // No pre-roll either: these are not the first words of a command.
        source.feed(blocks(PAUSE - 1).into()).unwrap();
        assert!(mic.tick().unwrap().is_none());
        assert!(mic.speech.skipping && mic.speech.pre.is_empty());
        source.feed(blocks(2).into()).unwrap();
        assert!(mic.tick().unwrap().is_none());
        assert!(!mic.speech.skipping && mic.speech.pre.len() == FRAME_SIZE);
        assert!(source.started());
    }
    #[test]
    fn a_pause_at_the_limit_still_ends_a_command() {
        let (mut mic, source) = Mic::test_input();
        mic.test_endless();
        mic.speech.quiet = PAUSE - 1;
        source.feed(vec![0; 2 * FRAME_SIZE].into()).unwrap();
        assert!(!mic.tick().unwrap().unwrap().cut);
        assert!(!mic.speech.skipping);
    }
    #[test]
    fn silence_cannot_send_a_command() {
        let mut speech = Speech::default();
        speech.samples.resize(13 * 16000, 0);
        assert!(!speech.advance());
        assert!(speech.command.is_empty());
        assert!(!speech.active);
        assert!(speech.pre.len() <= 8000);
    }
    #[test]
    #[ignore = "requires OSKV_TEST_PCM, synthetic mono 16 kHz signed 16-bit little endian"]
    fn synthetic_speech() {
        let bytes = std::fs::read(std::env::var("OSKV_TEST_PCM").unwrap()).unwrap();
        let mut data = bytes;
        data.extend([0; 2 * 16000]);
        let (mut mic, source) = Mic::test_input();
        let mut two = data.clone();
        two.extend(vec![0; 2 * 13 * 16000]);
        two.extend(&data);
        source.feed(two.into()).unwrap();
        for _ in 0..2 {
            let utterance = mic.tick().unwrap().unwrap();
            assert!((8000..data.len() / 2 + 8000).contains(&utterance.pcm.len()));
            assert!(!mic.active());
        }
        assert!(mic.tick().unwrap().is_none());
    }
}
