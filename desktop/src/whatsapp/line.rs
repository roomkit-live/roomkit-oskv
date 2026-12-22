//! One call: the caller's voice as a microphone, the screen as a camera.
use super::picture::{Encoder, compose};
use crate::{
    cause::{Cause, note},
    frames::Reader,
};
use roomkit::{
    ChannelError,
    voice::{AudioCaptureSource, AudioFrame, AudioFrameOptions, CaptureBuffer, CaptureOptions},
};
use roomkit_providers_overlay::TextOverlayRenderer;
use roomkit_providers_whatsapp_personal::Session;
use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const RATE: u32 = 16_000;
const BLOCK: Duration = Duration::from_millis(20);
// Longer than the gaps of a call that works.
const GAP: Duration = Duration::from_millis(200);
const PICTURE: Duration = Duration::from_millis(100);
// The length of the blocks that WhatsApp takes.
const QUIET: Duration = Duration::from_millis(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ringing,
    Live,
    Ended,
}

/// What the phone shows over the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub text: String,
    /// The pixel of the screenshot under a proposed gesture.
    pub target: Option<(u32, u32)>,
}

struct State {
    phase: Phase,
    screen: Option<Reader>,
    view: View,
}

struct Shared {
    ear: Ear,
    state: Mutex<State>,
    hang_up: AtomicBool,
}

impl Shared {
    fn new() -> Self {
        Self {
            ear: Ear::new(),
            state: Mutex::new(State {
                phase: Phase::Ringing,
                screen: None,
                view: View::default(),
            }),
            hang_up: AtomicBool::new(false),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Dropping the line hangs up.
pub struct Line(Arc<Shared>);

impl Drop for Line {
    fn drop(&mut self) {
        self.0.ear.stop();
        self.0.hang_up.store(true, Ordering::Release);
    }
}

impl Line {
    pub(super) fn open(session: Session, dial: Option<String>) -> Self {
        let line = Arc::new(Shared::new());
        let session = Arc::new(session);
        let (sound, sender) = (line.clone(), session.clone());
        thread::spawn(move || listen(&sound, &sender, dial));
        let picture = line.clone();
        thread::spawn(move || film(&picture, &session));
        Self(line)
    }

    #[cfg(test)]
    pub fn test(phase: Phase) -> (Self, TestPeer) {
        let line = Arc::new(Shared::new());
        line.state().phase = phase;
        (Self(line.clone()), TestPeer(line))
    }

    pub fn phase(&self) -> Phase {
        self.0.state().phase
    }

    pub fn microphone(&self) -> Arc<dyn AudioCaptureSource> {
        self.0.clone()
    }

    pub fn show(&self, screen: Option<Reader>, view: View) {
        let mut state = self.0.state();
        state.screen = screen;
        state.view = view;
    }
}

/// The phone at the other end, without WhatsApp.
#[cfg(test)]
pub struct TestPeer(Arc<Shared>);

#[cfg(test)]
impl TestPeer {
    pub fn set(&self, phase: Phase) {
        self.0.state().phase = phase;
    }
    pub fn hung_up(&self) -> bool {
        self.0.hang_up.load(Ordering::Acquire)
    }
    pub fn view(&self) -> View {
        self.0.state().view.clone()
    }
    pub fn sees_the_screen(&self) -> bool {
        self.0.state().screen.is_some()
    }
}

fn phase(state: &str) -> Phase {
    match state {
        "answered" => Phase::Live,
        "connecting" | "reconnecting" | "ready" | "dialing" => Phase::Ringing,
        _ => Phase::Ended,
    }
}

fn listen(line: &Shared, session: &Session, mut dial: Option<String>) {
    let mut heard = Instant::now();
    let mut quiet = Instant::now();
    loop {
        if line.hang_up.load(Ordering::Acquire) {
            session.close();
        }
        let phase = phase(session.state());
        line.state().phase = phase;
        if phase == Phase::Ended {
            break;
        }
        if session.state() == "ready"
            && let Some(number) = dial.take()
            && let Err(error) = session.dial_video(&number)
        {
            note("whatsapp · dial", error.cause());
            session.close();
        }
        // OSKV answers in the picture. Its side of the line stays open and quiet.
        let now = Instant::now();
        if phase == Phase::Live && now >= quiet {
            // At most one block at a time: a full queue drops it.
            let _ = session.write(&[0; silence(QUIET)]);
            quiet = (quiet + QUIET).max(now);
        }
        while let Some(pcm) = session.read() {
            heard = Instant::now();
            line.ear.hear(pcm);
        }
        // WhatsApp sends nothing while the phone is muted. The end of a
        // sentence and the health of the microphone both need the silence.
        if heard.elapsed() >= GAP {
            line.ear.hear(vec![0; silence(BLOCK)]);
        }
        thread::sleep(BLOCK);
    }
    if let Some(code) = session.failure() {
        note("whatsapp · call", code);
    }
}

const fn silence(time: Duration) -> usize {
    RATE as usize * 2 * time.as_millis() as usize / 1000
}

// Without the text of an approval, the picture must not be sent either.
fn film(line: &Shared, session: &Session) {
    let text = TextOverlayRenderer::new();
    let text = text.map_err(|_| note("whatsapp · text", "no font"));
    let sent = text.and_then(|text| send_pictures(line, session, &text));
    if sent.is_err() {
        line.hang_up.store(true, Ordering::Release);
    }
}

fn send_pictures(line: &Shared, session: &Session, text: &TextOverlayRenderer) -> Result<(), ()> {
    let mut encoder = Encoder::new()?;
    let start = Instant::now();
    // The last picture stays up while no application is in front.
    let mut last = None;
    loop {
        let began = Instant::now();
        let (phase, screen, view) = {
            let state = line.state();
            (state.phase, state.screen.clone(), state.view.clone())
        };
        if phase == Phase::Ended {
            return Ok(());
        }
        if phase == Phase::Live {
            last = screen.as_ref().and_then(Reader::current).or(last);
            let screen = last.as_ref().map(|frame| &frame.screen.pixels);
            if session.take_video_keyframe_request() {
                encoder.restart();
            }
            let data = encoder.encode(&compose(text, screen, &view))?;
            // 90 kHz, wrapping as the protocol expects.
            let time = (start.elapsed().as_micros() * 9 / 100) as u32;
            match session.write_video(&data, time, 0) {
                Ok(true) => {}
                // The next picture cannot build on one that was never sent.
                Ok(false) => encoder.restart(),
                Err(error) => note("whatsapp · picture", error.cause()),
            }
        }
        thread::sleep(PICTURE.saturating_sub(began.elapsed()));
    }
}

/// The voice of the caller, for the same code as the local microphone.
struct Ear {
    buffer: CaptureBuffer,
    open: AtomicBool,
}

impl Ear {
    fn new() -> Self {
        let options = CaptureOptions {
            sample_rate: RATE,
            backlog_seconds: 0.02,
            ..Default::default()
        };
        Self {
            buffer: CaptureBuffer::new(options).expect("mono PCM16"),
            open: AtomicBool::new(false),
        }
    }

    fn stop(&self) {
        self.open.store(false, Ordering::Release);
    }

    fn hear(&self, pcm: Vec<u8>) {
        if !self.open.load(Ordering::Acquire) || pcm.is_empty() {
            return;
        }
        let options = AudioFrameOptions {
            sample_rate: RATE,
            channels: 1,
            sample_width: 2,
            ..Default::default()
        };
        if let Ok(frame) = AudioFrame::new(pcm.into(), options) {
            self.buffer.dispatch(&frame);
        }
    }
}

impl AudioCaptureSource for Shared {
    fn buffer(&self) -> &CaptureBuffer {
        &self.ear.buffer
    }
    fn start(&self) -> std::result::Result<(), ChannelError> {
        self.ear.open.store(true, Ordering::Release);
        Ok(())
    }
    fn stop(&self) {
        self.ear.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Mic;

    #[test]
    fn the_phone_replaces_the_microphone_until_it_is_muted() {
        let (line, peer) = Line::test(Phase::Live);
        let speak = || peer.0.ear.hear(vec![0, 64]);
        // Before OSKV listens, the voice of the caller goes nowhere.
        speak();
        let mut mic = Mic::open(line.microphone()).unwrap();
        assert!(mic.tick().unwrap().is_none());
        assert_eq!(mic.level, 0.);
        speak();
        mic.tick().unwrap();
        assert_eq!(mic.level, 1.);
        drop(mic);
        assert!(!peer.0.ear.open.load(Ordering::Acquire));
        // Unmuting opens the same line again.
        let mut mic = Mic::open(line.microphone()).unwrap();
        speak();
        mic.tick().unwrap();
        assert_eq!(mic.level, 1.);
        assert!(!peer.hung_up());
        drop(line);
        assert!(peer.hung_up());
    }

    #[test]
    fn only_an_answered_call_is_live() {
        for state in ["connecting", "ready", "dialing"] {
            assert_eq!(phase(state), Phase::Ringing);
        }
        assert_eq!(phase("answered"), Phase::Live);
        for state in ["ended", "closed", "failed", "unlinked"] {
            assert_eq!(phase(state), Phase::Ended);
        }
    }

    #[test]
    fn silence_lasts_as_long_as_the_block_it_replaces() {
        assert_eq!(silence(BLOCK), 640);
        assert_eq!(silence(QUIET), 1920, "the provider refuses any other size");
    }
}
