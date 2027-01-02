//! One producer per active desktop session. Consumers can skip frames but
//! cannot make the producer wait for inference, validation or pointer motion.
use crate::{action::Screen, config::Result, platform};
use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
    images::{Image, ImageRef},
};
use image::RgbImage;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_millis(100);
// How long an image stays usable once it is ready. A busy computer can take
// longer than this to capture one: that time has its own limit.
const MAX_AGE: Duration = Duration::from_millis(350);
const SLOWEST: Duration = Duration::from_millis(1500);
// A capture can fail for a few seconds on a busy computer. Without the
// permission, none ever succeeded.
const OUTAGE: Duration = Duration::from_secs(4);
pub const FAILED: &str = "No recent image. Check screen access.";
pub const NO_FOREGROUND: &str =
    "No active app detected. Click the desktop or a window to continue.";
pub const FRAME_TIMEOUT: Duration = Duration::from_secs(6);

pub struct Frame {
    pub number: u64,
    pub screen: Screen,
    pub pid: i32,
    pub started: Instant,
}
/// The same image, smaller. A sharper filter keeps small text readable.
pub fn shrink(
    image: &RgbImage,
    (width, height): (u32, u32),
    filter: FilterType,
) -> std::result::Result<RgbImage, Box<dyn std::error::Error>> {
    let mut smaller = RgbImage::new(width, height);
    let source = ImageRef::new(
        image.width(),
        image.height(),
        image.as_raw(),
        PixelType::U8x3,
    )?;
    let mut target = Image::from_slice_u8(width, height, &mut smaller, PixelType::U8x3)?;
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
    Resizer::new().resize(&source, &mut target, &options)?;
    Ok(smaller)
}

struct Ready {
    frame: Arc<Frame>,
    at: Instant,
}
impl Ready {
    fn recent(&self) -> bool {
        self.at.elapsed() <= MAX_AGE && self.frame.started.elapsed() <= SLOWEST
    }
}

struct Slot {
    latest: Mutex<Option<Result<Ready>>>,
    changed: Condvar,
    stopped: AtomicBool,
    captured: AtomicBool,
}
pub struct LiveScreen(Reader);
#[derive(Clone)]
pub struct Reader(Arc<Slot>);

impl LiveScreen {
    pub fn start(trace: crate::telemetry::Trace) -> Self {
        Self::spawn(move || {
            let mut capture = platform::capture_source();
            let mut previous = "active";
            move || {
                let _capture = trace.stage("capture");
                let (state, result) = match platform::front() {
                    None => ("no_foreground", Ok(None)),
                    Some(pid) => match capture(pid) {
                        Err(error) => ("capture_failed", Err(error)),
                        Ok(_) if platform::front() != Some(pid) => ("foreground_changed", Ok(None)),
                        Ok(screen) => ("active", Ok(Some((pid, screen)))),
                    },
                };
                if state != previous {
                    timing!("OSKV video · state={state}");
                    previous = state;
                }
                result
            }
        })
    }
    #[cfg(test)]
    pub(crate) fn produce(
        capture: impl FnMut() -> Result<Option<(i32, Screen)>> + Send + 'static,
    ) -> Self {
        Self::spawn(move || capture)
    }
    fn spawn<F: FnMut() -> Result<Option<(i32, Screen)>>>(
        init: impl FnOnce() -> F + Send + 'static,
    ) -> Self {
        let slot = Arc::new(Slot {
            latest: Mutex::new(None),
            changed: Condvar::new(),
            stopped: AtomicBool::new(false),
            captured: AtomicBool::new(false),
        });
        let reader = Reader(slot.clone());
        thread::spawn(move || {
            let mut capture = init();
            let mut number = 0;
            let mut last_report = Instant::now();
            while !slot.stopped.load(Ordering::Acquire) {
                let started = Instant::now();
                let frame = capture().transpose().map(|result| {
                    result.map(|(pid, screen)| {
                        number += 1;
                        let frame = Arc::new(Frame {
                            number,
                            started,
                            pid,
                            screen,
                        });
                        let at = Instant::now();
                        Ready { frame, at }
                    })
                });
                if slot.stopped.load(Ordering::Acquire) {
                    break;
                }
                if matches!(frame, Some(Ok(_))) {
                    slot.captured.store(true, Ordering::Release);
                }
                let Ok(mut last) = slot.latest.lock() else {
                    break;
                };
                *last = frame;
                drop(last);
                slot.changed.notify_all();
                if last_report.elapsed() >= Duration::from_secs(1) {
                    timing!(
                        "OSKV video · frame={number} capture_ms={}",
                        started.elapsed().as_millis()
                    );
                    last_report = Instant::now();
                }
                thread::sleep(PERIOD.saturating_sub(started.elapsed()));
            }
        });
        Self(reader)
    }
    pub fn reader(&self) -> Reader {
        self.0.clone()
    }
}
impl Drop for LiveScreen {
    fn drop(&mut self) {
        let slot = &self.0.0;
        slot.stopped.store(true, Ordering::Release);
        if let Ok(mut last) = slot.latest.lock() {
            *last = None;
        }
        slot.changed.notify_all();
    }
}
impl Reader {
    // The fence is the earliest *start* of an acceptable frame. A capture
    // already in progress when an input was sent can never verify its effect.
    pub fn latest(&self, pid: i32, after: Option<Instant>) -> Result<Arc<Frame>> {
        self.read(Some(pid), after)
    }
    pub fn after_input(&self, after: Instant) -> Result<Arc<Frame>> {
        self.read(None, Some(after))
    }
    fn read(&self, pid: Option<i32>, after: Option<Instant>) -> Result<Arc<Frame>> {
        let start = Instant::now();
        let deadline = start + FRAME_TIMEOUT;
        let mut state = self.0.latest.lock().map_err(|_| FAILED)?;
        loop {
            if self.0.stopped.load(Ordering::Acquire) {
                return Err(FAILED);
            }
            if let Some(Err(error)) = state.as_ref()
                && (!self.0.captured.load(Ordering::Acquire) || start.elapsed() >= OUTAGE)
            {
                return Err(error);
            }
            // Another application came forward since. Do not wait for this one.
            if let Some(Ok(ready)) = state.as_ref()
                && pid.is_some_and(|pid| pid != ready.frame.pid)
                && ready.frame.started >= start
            {
                return Err(crate::session::FOCUS);
            }
            if let Some(Ok(ready)) = state.as_ref() {
                let frame = &ready.frame;
                if pid.is_none_or(|pid| frame.pid == pid)
                    && after.is_none_or(|f| frame.started >= f)
                    && ready.recent()
                {
                    return Ok(frame.clone());
                }
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                // A missing foreground prevents capture from even starting.
                // Never report it as a Screen Recording permission failure.
                drop(state);
                return Err(if platform::front().is_none() {
                    NO_FOREGROUND
                } else {
                    FAILED
                });
            }
            state = self
                .0
                .changed
                .wait_timeout(state, wait)
                .map_err(|_| FAILED)?
                .0;
        }
    }
    pub fn current(&self) -> Option<Arc<Frame>> {
        let latest = self.0.latest.lock().ok()?;
        let ready = latest.as_ref()?.as_ref().ok()?;
        ready.recent().then(|| ready.frame.clone())
    }
    pub fn number(&self) -> u64 {
        self.current().map_or(0, |f| f.number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_window_after_dispatch_does_not_wait_for_the_previous_app() {
        let mut app = 1;
        let feed = LiveScreen::produce(move || {
            let pid = app;
            app = 2;
            Ok(Some((
                pid,
                Screen {
                    display: None,
                    keyboard_owner: None,
                    pixels: image::RgbImage::new(1, 1),
                    surfaces: crate::action::Surfaces::Listed,
                    windows: vec![],
                    background: vec![],
                    panels: vec![],
                },
            )))
        });
        let reader = feed.reader();
        let first = reader.after_input(Instant::now() + PERIOD).unwrap();
        assert_eq!(first.pid, 2);
    }
    // Under a heavy load, a capture can last longer than MAX_AGE. Its image was
    // then too old as soon as it was ready, and each gesture waited for luck.
    #[test]
    fn a_slow_capture_still_gives_an_image_that_can_be_used() {
        let feed = LiveScreen::produce(|| {
            thread::sleep(MAX_AGE + Duration::from_millis(50));
            Ok(Some((
                1,
                Screen {
                    display: None,
                    keyboard_owner: None,
                    pixels: image::RgbImage::new(2, 2),
                    surfaces: crate::action::Surfaces::Listed,
                    windows: vec![],
                    background: vec![],
                    panels: vec![],
                },
            )))
        });
        let reader = feed.reader();
        let first = reader.latest(1, None).unwrap();
        assert!(reader.current().is_some());
        let next = reader.latest(1, Some(Instant::now())).unwrap();
        // The capture that was already running does not count.
        assert!(next.number <= first.number + 2);
    }
    #[test]
    fn a_capture_that_fails_for_a_moment_is_not_a_missing_permission() {
        let screen = || crate::dictation::tests::frame(1).screen;
        let mut count = 0;
        let feed = LiveScreen::produce(move || {
            count += 1;
            match count {
                2..=5 => Err(platform::NO_CAPTURE),
                _ => Ok(Some((1, screen()))),
            }
        });
        let reader = feed.reader();
        let first = reader.latest(1, None).unwrap();
        let next = reader.latest(1, Some(Instant::now() + PERIOD)).unwrap();
        assert!(next.started >= first.started + PERIOD * 4);
        let refused = LiveScreen::produce(|| Err(platform::NO_CAPTURE));
        let start = Instant::now();
        let result = refused.reader().latest(1, None);
        assert_eq!(result.err(), Some(platform::NO_CAPTURE));
        assert!(start.elapsed() < OUTAGE);
    }
    #[test]
    fn an_old_image_is_never_used_again() {
        let ready = |started: Duration, at: Duration| Ready {
            frame: Arc::new(Frame {
                started: Instant::now() - started,
                ..crate::dictation::tests::frame(1)
            }),
            at: Instant::now() - at,
        };
        assert!(ready(MAX_AGE * 2, Duration::ZERO).recent());
        assert!(!ready(MAX_AGE * 3, MAX_AGE * 2).recent());
        assert!(!ready(SLOWEST * 2, Duration::ZERO).recent());
    }
    #[test]
    fn an_application_that_left_the_front_is_not_waited_for() {
        let screen = || crate::dictation::tests::frame(1).screen;
        let mut app = 1;
        let feed = LiveScreen::produce(move || {
            let pid = app;
            app = 2;
            Ok(Some((pid, screen())))
        });
        let reader = feed.reader();
        reader.after_input(Instant::now() + PERIOD).unwrap();
        // The image of the new application is on its way, or it is the one.
        assert_eq!(reader.latest(2, None).unwrap().pid, 2);
        let start = Instant::now();
        let result = reader.latest(1, None);
        assert_eq!(result.err(), Some(crate::session::FOCUS));
        assert!(start.elapsed() < PERIOD * 5);
    }
    #[test]
    fn producer_runs_past_blocked_consumer_and_obeys_input_fences() {
        let feed = LiveScreen::produce(|| {
            Ok(Some((
                1,
                Screen {
                    display: None,
                    keyboard_owner: None,
                    pixels: image::RgbImage::new(2, 2),
                    surfaces: crate::action::Surfaces::Listed,
                    windows: vec![],
                    background: vec![],
                    panels: vec![],
                },
            )))
        });
        let reader = feed.reader();
        let first = reader.latest(1, None).unwrap();
        let next = reader.latest(1, Some(first.started + PERIOD * 2)).unwrap();
        assert!(next.number > first.number);
        assert!(next.started >= first.started + PERIOD * 2);
        assert_eq!(Arc::strong_count(&first), 1);
        drop(feed);
        assert!(reader.latest(1, None).is_err());
    }
}
