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
const PREVIEW_SILENCE: usize = 12;

pub struct Utterance {
    pub pcm: Vec<i16>,
    pub speech: (std::time::Instant, std::time::Instant),
}

pub struct Mic {
    source: Arc<dyn AudioCaptureSource>,
    subscription: CaptureSubscription,
    input: Receiver<(AudioFrame, std::time::Instant)>,
    speech: Speech,
    discard_until_pause: bool,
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
    pub fn start() -> Result<Self> {
        Self::open(crate::providers::microphone()?)
    }
    fn open(source: Arc<dyn AudioCaptureSource>) -> Result<Self> {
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
            discard_until_pause: false,
            last_sample: std::time::Instant::now(),
            captured: std::time::Instant::now(),
            level: 0.,
        };
        mic.source
            .start()
            .map_err(|error| report("microphone · start", error, ERROR))?;
        Ok(mic)
    }
    #[cfg(test)]
    pub fn test_input() -> (Self, Arc<roomkit::voice::MockCaptureSource>) {
        let source = Arc::new(roomkit::voice::MockCaptureSource::new(Default::default()).unwrap());
        (Self::open(source.clone()).unwrap(), source)
    }
    pub fn active(&self) -> bool {
        self.speech.active && !self.discard_until_pause
    }
    pub fn discard_current(&mut self) {
        // Keep the device and VAD alive. The tail of an interrupted
        // command must not become the beginning of a new command.
        self.discard_until_pause = self.speech.active;
    }
    pub fn tick(&mut self) -> Result<Option<Utterance>> {
        if !self.subscription.active() {
            return Err(report("microphone", "capture stopped", ERROR));
        }
        // The last callback can straddle a boundary between two commands.
        if self.speech.advance()? {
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
            if self.speech.advance()? {
                return Ok(self.finish());
            }
        }
    }
    fn finish(&mut self) -> Option<Utterance> {
        if !self.speech.active {
            return None;
        }
        let utterance = Utterance {
            speech: self.speech.bounds(self.captured),
            pcm: std::mem::take(&mut self.speech.command),
        };
        // Keep the detector and unread samples, never replay the previous
        // utterance as pre-roll or reuse its speculative decision.
        self.speech.active = false;
        self.speech.voiced = 0;
        self.speech.quiet = 0;
        self.speech.pause = 0;
        self.speech.total = 0;
        (!std::mem::take(&mut self.discard_until_pause)).then_some(utterance)
    }
    pub fn progress(&self) -> (usize, usize, &[i16]) {
        self.speech.progress()
    }
}
#[derive(Default)]
struct Speech {
    vad: Detector,
    samples: VecDeque<i16>,
    command: Vec<i16>,
    pre: VecDeque<i16>,
    active: bool,
    voiced: usize,
    quiet: usize,
    total: usize,
    onset: usize,
    pause: usize,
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

    fn progress(&self) -> (usize, usize, &[i16]) {
        let ms = if self.active {
            (self.revision() - self.onset) * 1000 / RATE as usize
        } else {
            0
        };
        (ms, self.pause, &self.command)
    }
    fn revision(&self) -> usize {
        self.total - self.quiet * FRAME_SIZE
    }
    fn advance(&mut self) -> Result<bool> {
        while self.samples.len() >= FRAME_SIZE {
            let mut frame = [0i16; FRAME_SIZE];
            for s in &mut frame {
                *s = self.samples.pop_front().unwrap();
            }
            self.total += FRAME_SIZE;
            let speech = self.vad.predict(&frame[..]).is_voice();
            if !self.active {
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
                if speech && self.quiet >= PREVIEW_SILENCE {
                    self.pause += 1;
                }
                self.quiet = if speech { 0 } else { self.quiet + 1 };
                if self.quiet >= 27 {
                    return Ok(true);
                }
                if self.command.len() >= MAX {
                    return Err("Command too long. Try again in under 30 seconds.");
                }
            }
        }
        Ok(false)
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
        assert_eq!(speech.progress().0, 0);
        speech.active = true;
        speech.onset = speech.total;
        speech.command = vec![1; 8000];
        speech.total += RATE as usize;
        assert_eq!(speech.progress().0, 1000);
        speech.total += 13 * FRAME_SIZE;
        speech.quiet = 13;
        assert_eq!(speech.progress().0, 1000);
        assert_eq!(speech.progress().2.len(), 8000);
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
    fn discarded_speech_is_drained_to_the_next_pause() {
        let (mut mic, source) = Mic::test_input();
        mic.speech.active = true;
        mic.speech.command = vec![1; 8000];
        mic.discard_current();
        assert!(!mic.active());
        source.feed(vec![0; 2 * 27 * FRAME_SIZE].into()).unwrap();
        assert!(mic.tick().unwrap().is_none());
        assert!(!mic.speech.active);
        mic.speech.active = true;
        mic.speech.command = vec![2; 8000];
        assert!(mic.active());
        source.feed(vec![0; 2 * 27 * FRAME_SIZE].into()).unwrap();
        let next = mic.tick().unwrap().unwrap();
        assert_eq!(next.pcm[0], 2);
        assert!(!next.pcm.contains(&1));
    }

    #[test]
    fn silence_cannot_send_a_command() {
        let mut speech = Speech::default();
        speech.samples.resize(13 * 16000, 0);
        assert!(!speech.advance().unwrap());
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
