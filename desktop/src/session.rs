//! One command, one reply channel. Only the UI thread owns the input driver.
//! Dropping a job disconnects every pending approval and dispatch.
use crate::{
    action::{Change, Control, Screen},
    config::Result,
    delivery::Request,
    dictation::Prepared,
    frames::{Frame, Reader},
    planner::{Command, Decision, Planner},
    platform,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

pub const EXPIRED: &str = "Timed out. Gesture cancelled.";
const STOP: &str = "Command cancelled.";

mod effects;
mod gesture;
mod pending;
mod plan;
mod post_input;
mod progress;
mod reaction;
mod secret;
mod setback;
mod task;
pub(crate) use post_input::PostInput;
pub(crate) use progress::{Progress, Step};

pub const TIMEOUT: Duration = Duration::from_secs(30);
// One more request after each.
const PAUSES: [Duration; 2] = if cfg!(test) {
    [Duration::from_millis(30); 2]
} else {
    [Duration::from_secs(1), Duration::from_secs(3)]
};
// How long a sound without a new word holds a task. The words of a sentence
// come while it is said, about every 600 ms. A slow machine can delay the person
// of a test by hundreds of milliseconds.
const SENTENCE: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_secs(8)
};
pub struct Approval {
    pub label: String,
    pub pid: Option<i32>,
    pub point: Option<(u32, u32)>,
    pub expires: Instant,
    /// An error ends the review without an approval.
    pub reply: Sender<Result<()>>,
}
pub enum Outcome {
    Reply(String),
    HangUp,
}
pub enum Event {
    Planning(i32),
    Incorporated(String),
    Text(String),
    ClearText,
    Aim((u32, u32)),
    Approval(Approval),
    Dispatch(Request),
    Finished(Result<Outcome>),
}

pub struct Job {
    // A spoken task ends with its microphone. A typed one does not.
    pub spoken: bool,
    pub trace: crate::telemetry::Trace,
    pub events: Receiver<Event>,
    updates: Sender<String>,
    commit: Option<Sender<()>>,
    cancelled: Arc<AtomicBool>,
    voice: Arc<Voice>,
}
/// What the person is saying, as far as a task that runs has to know.
#[derive(Default)]
struct Voice {
    speaking: AtomicBool,
    // The first words ask for something else, as in “Close the file”. The next
    // ones can still put it off, as in “once you are done”.
    redirecting: AtomicBool,
    // Changes with each new word.
    words: AtomicUsize,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release)
    }
}
impl Job {
    fn spawn(run: impl FnOnce(&Worker) -> Result<Outcome> + Send + 'static) -> Self {
        let (tx, events) = mpsc::channel();
        let (updates, incoming) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let voice = Arc::<Voice>::default();
        let worker = Worker {
            tx,
            incoming,
            cancelled: cancelled.clone(),
            voice: voice.clone(),
        };
        thread::spawn(move || {
            let result = run(&worker);
            let _ = worker.tx.send(Event::Finished(result));
        });
        Self {
            spoken: false,
            trace: Default::default(),
            events,
            updates,
            cancelled,
            voice,
            commit: None,
        }
    }
    pub fn follow_up(&self, text: &str) {
        // The UI retains the follow-up until this writer acknowledges it.
        // If it already finished, the ordinary next-turn path owns it.
        let _ = self.updates.send(text.to_owned());
    }
    /// Whether the person is saying something, and whether the first words
    /// already ask for something else. A task that was typed only listens to the
    /// second. `words` changes with each new word. Call it after `follow_up`, so
    /// that the worker that no longer sees speech finds the words.
    pub fn hear(&self, speaking: bool, redirecting: bool, words: usize) {
        let voice = &self.voice;
        voice.words.store(words, Ordering::Release);
        voice.redirecting.store(redirecting, Ordering::Release);
        voice
            .speaking
            .store(self.spoken && speaking, Ordering::Release);
    }
    pub fn check_hang_up(
        &self,
        command: Command,
        session: Arc<crate::providers::Session>,
    ) -> Receiver<()> {
        let (tx, rx) = mpsc::channel();
        let cancelled = self.cancelled.clone();
        thread::spawn(move || {
            if let Ok(provider) = session.planner()
                && !cancelled.load(Ordering::Acquire)
                && Planner::new(provider, command).asks_to_hang_up()
            {
                let _ = tx.send(());
            }
        });
        rx
    }
    pub fn demo(label: String) -> Self {
        Self::spawn(move |worker| {
            worker.review(label, None, None)?;
            Ok(Outcome::Reply(
                crate::i18n::tr("**Approved.** No input sent.").into(),
            ))
        })
    }
    // Conversation jobs own no frame reader and have no dispatch or approval path.
    pub fn conversation(build: impl FnOnce() -> Result<Planner> + Send + 'static) -> Self {
        Self::spawn(move |worker| {
            let model = build()?;
            worker.check()?;
            let mut lost = 0;
            loop {
                let reply = model.converse(|text| {
                    worker.check()?;
                    worker
                        .tx
                        .send(Event::Text(text.to_owned()))
                        .map_err(|_| STOP)
                })?;
                return match reply {
                    Decision::Done(text) => Ok(Outcome::Reply(text)),
                    Decision::HangUp => Ok(Outcome::HangUp),
                    Decision::Lost(why) => {
                        worker.tx.send(Event::ClearText).map_err(|_| STOP)?;
                        worker.pause(&mut lost, why)?;
                        continue;
                    }
                    _ => Err(crate::planner::REFUSED),
                };
            }
        })
    }

    // A speculative voice turn may compute its first decision, but it cannot
    // present it or send input until the same utterance reaches the endpoint.
    pub fn prepare(
        command: Command,
        review: bool,
        initial: Option<Prepared>,
        session: Arc<crate::providers::Session>,
        video: Reader,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let spoken = command.spoken();
        let trace = command.trace();
        let task = trace.clone();
        trace.mark(if review { "job.review" } else { "job.auto" });
        let mut job = Self::spawn(move |worker| {
            let mut model = {
                let _span = task.stage("provider");
                Planner::configured(command, &session)?
            };
            worker.run(&mut model, review, rx, initial, video)
        });
        job.spoken = spoken;
        job.trace = trace;
        job.commit = Some(tx);
        job
    }
    pub fn commit(mut self) -> Self {
        if let Some(tx) = self.commit.take() {
            self.trace.mark("job.commit");
            let _ = tx.send(());
        }
        self
    }
}

struct Worker {
    tx: Sender<Event>,
    incoming: Receiver<String>,
    cancelled: Arc<AtomicBool>,
    voice: Arc<Voice>,
}
impl Worker {
    fn redirecting(&self) -> bool {
        self.voice.redirecting.load(Ordering::Acquire)
    }
    fn speaking(&self) -> bool {
        self.redirecting() || self.voice.speaking.load(Ordering::Acquire)
    }
    /// Wait until the person has finished a sentence. A noise can last, so
    /// without new words the task goes on after a while, unless the last ones
    /// ask for something else. True if this took time.
    fn hear_out(&self) -> Result<bool> {
        let waits = self.speaking();
        let mut words = self.voice.words.load(Ordering::Acquire);
        let mut until = Instant::now() + SENTENCE;
        while self.redirecting() || self.speaking() && Instant::now() < until {
            self.check()?;
            thread::sleep(Duration::from_millis(20));
            let latest = self.voice.words.load(Ordering::Acquire);
            if latest != words {
                words = latest;
                until = Instant::now() + SENTENCE;
            }
        }
        self.check()?;
        Ok(waits)
    }
    /// Wait before the model is asked again after a lost request: a busy
    /// provider needs more time than a dropped connection. No input depends on
    /// a reply that never came, so asking again is safe. Fails with `why` once
    /// `lost` requests in a row were enough.
    fn pause(&self, lost: &mut usize, why: &'static str) -> Result<()> {
        let pause = *PAUSES.get(*lost).ok_or(why)?;
        *lost += 1;
        let until = Instant::now() + pause;
        while Instant::now() < until {
            self.check()?;
            thread::sleep(Duration::from_millis(20).min(pause));
        }
        self.check()
    }
    fn incorporate(&self, model: &mut Planner) -> Result<bool> {
        let mut updated = false;
        for text in self.incoming.try_iter() {
            self.check()?;
            if model.follow_up(&text) {
                self.tx.send(Event::Incorporated(text)).map_err(|_| STOP)?;
                updated = true;
            }
        }
        Ok(updated)
    }
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            Err(STOP)
        } else {
            Ok(())
        }
    }
    fn review(&self, label: String, pid: Option<i32>, point: Option<(u32, u32)>) -> Result<()> {
        let (reply, rx) = mpsc::channel();
        let expires = Instant::now() + TIMEOUT;
        self.tx
            .send(Event::Approval(Approval {
                label,
                pid,
                point,
                expires,
                reply,
            }))
            .map_err(|_| STOP)?;
        timing!("OSKV approval · waiting · timeout_s={}", TIMEOUT.as_secs());
        rx.recv_timeout(expires.saturating_duration_since(Instant::now()))
            .map_err(|err| match err {
                mpsc::RecvTimeoutError::Timeout => EXPIRED,
                mpsc::RecvTimeoutError::Disconnected => STOP,
            })??;
        if Instant::now() >= expires {
            return Err(EXPIRED);
        }
        self.check()?;
        timing!("OSKV approval · accepted");
        Ok(())
    }
    // A window or panel can finish opening while the planner is working.
    // Discard a stale proposal before showing it. Never swap in a new
    // reference image for an action the user is about to approve.
    fn review_if_current(
        &self,
        label: String,
        pid: i32,
        point: Option<(u32, u32)>,
        fresh: &Frame,
        change: impl FnOnce(&Screen) -> Option<Change>,
        telemetry: &crate::telemetry::Trace,
    ) -> Result<Option<Change>> {
        self.check()?;
        if fresh.pid != pid {
            return Err(FOCUS);
        }
        if let Some(why) = change(&fresh.screen) {
            return Ok(Some(why));
        }
        let _approval = telemetry.stage("approval");
        self.review(label, Some(pid), point)?;
        Ok(None)
    }
    fn run(
        &self,
        model: &mut Planner,
        review: bool,
        ready: Receiver<()>,
        initial: Option<Prepared>,
        video: Reader,
    ) -> Result<Outcome> {
        let telemetry = model.trace.clone();
        let task = task::Task::new(self, model, &video, &telemetry, review);
        task.run(&ready, initial.filter(|_| !review))
    }
}

use crate::frames::NO_FOREGROUND;
pub const FOCUS: &str = "Active application changed. No further input sent.";
fn foreground() -> Result<i32> {
    let deadline = Instant::now() + Duration::from_millis(450);
    while Instant::now() < deadline {
        if let Some(pid) = platform::front() {
            return Ok(pid);
        }
        thread::sleep(Duration::from_millis(12));
    }
    Err(NO_FOREGROUND)
}

fn require_front(pid: i32) -> Result<()> {
    if platform::front() == Some(pid) {
        Ok(())
    } else {
        Err(FOCUS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Action, ActionExt, Surfaces, Window};
    use image::RgbImage;

    #[test]
    fn only_the_settled_window_or_panel_reaches_approval() {
        for panel in [false, true] {
            let job = Job::spawn(move |worker| {
                let point = (70, 35);
                let click = Action::Click {
                    x: point.0,
                    y: point.1,
                };
                let window = Window {
                    owner: 42,
                    id: 8,
                    left: 10,
                    top: 10,
                    right: 100,
                    bottom: 80,
                };
                let frame = |number, top| {
                    let bounds = Window { top, ..window };
                    Frame {
                        pid: 42,
                        number,
                        started: Instant::now(),
                        screen: Screen {
                            display: None,
                            keyboard_owner: Some(42),
                            pixels: RgbImage::new(100, 100),
                            surfaces: Surfaces::Listed,
                            windows: if panel { vec![] } else { vec![bounds] },
                            background: vec![],
                            panels: if panel { vec![bounds] } else { vec![] },
                        },
                    }
                };
                let opening = frame(32, 11);
                let stable = frame(46, 10);
                let review = |planned: &Frame, current: &Frame| {
                    let control = panel.then(|| Control::Panel {
                        point,
                        window: planned.screen.panels[0],
                        item: None,
                    });
                    worker.review_if_current(
                        format!("frame {}", planned.number),
                        planned.pid,
                        click.point(),
                        current,
                        |now| click.review_change(&planned.screen, now, control),
                        &Default::default(),
                    )
                };
                assert_eq!(review(&opening, &stable)?, Some(Change::Window));
                let mut switched = frame(47, 10);
                switched.pid += 1;
                assert_eq!(review(&stable, &switched), Err(FOCUS));
                assert_eq!(review(&stable, &frame(48, 10))?, None);
                Ok(Outcome::Reply(String::new()))
            });
            let Event::Approval(approval) = job.events.recv().unwrap() else {
                panic!("expected exactly one approval for the stable target")
            };
            assert_eq!(approval.label, "frame 46");
            approval.reply.send(Ok(())).unwrap();
            assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
        }
    }

    #[test]
    fn updates_are_consumed_once_by_the_current_writer() {
        let (go, start) = mpsc::channel();
        let job = Job::spawn(move |worker| {
            let mut model = Planner::new(
                crate::providers::Client::new(
                    Arc::new(roomkit_ai::MockAiProvider::new(Default::default())),
                    crate::usage::Access::Api,
                ),
                Command::Transcript {
                    text: "Continue".into(),
                    receipts: vec![],
                    trace: Default::default(),
                    dialogue: String::new(),
                },
            );
            start.recv().unwrap();
            assert!(worker.incorporate(&mut model)?);
            assert!(!worker.incorporate(&mut model)?);
            Ok(Outcome::Reply("OK".into()))
        });
        job.follow_up("One detail");
        job.follow_up("Another detail");
        go.send(()).unwrap();
        for expected in ["One detail", "Another detail"] {
            assert!(matches!(job.events.recv(), Ok(Event::Incorporated(text)) if text == expected));
        }
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
    }
    // Speech stops the later gestures of a reply, until its words arrive.
    #[test]
    fn a_spoken_task_hears_the_person_and_a_typed_one_does_not() {
        let mut job = Job::demo("Test".into());
        let heard = |job: &Job| {
            let voice = &job.voice;
            [&voice.speaking, &voice.redirecting].map(|flag| flag.load(Ordering::Acquire))
        };
        job.hear(true, false, 0);
        assert_eq!(heard(&job), [false, false]);
        // Any task ends on a request to close the window.
        job.hear(true, true, 1);
        assert_eq!(heard(&job), [false, true]);
        job.spoken = true;
        job.hear(true, false, 2);
        assert_eq!(heard(&job), [true, false]);
        job.hear(false, false, 2);
        assert_eq!(heard(&job), [false, false]);
    }
    // The UI keeps every unacknowledged segment for the next turn, in order.
    #[test]
    fn a_followup_that_does_not_fit_is_left_for_the_next_turn_with_later_ones() {
        let (go, start) = mpsc::channel();
        let job = Job::spawn(move |worker| {
            let mut model = Planner::new(
                crate::providers::Client::new(
                    Arc::new(roomkit_ai::MockAiProvider::new(Default::default())),
                    crate::usage::Access::Api,
                ),
                Command::Transcript {
                    text: "Continue".into(),
                    receipts: vec![],
                    trace: Default::default(),
                    dialogue: String::new(),
                },
            );
            start.recv().unwrap();
            assert!(!worker.incorporate(&mut model)?);
            Ok(Outcome::Reply("OK".into()))
        });
        job.follow_up(&"x".repeat(8192));
        job.follow_up("short");
        go.send(()).unwrap();
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
    }
    #[test]
    fn review_fails_closed() {
        let job = Job::demo("Test".into());
        let Event::Approval(a) = job.events.recv().unwrap() else {
            panic!()
        };
        drop(a);
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Err(_)))));
    }
    #[test]
    fn cancellation_invalidates_pending_approval() {
        let job = Job::demo("Test".into());
        let Event::Approval(a) = job.events.recv().unwrap() else {
            panic!()
        };
        let cancelled = job.cancelled.clone();
        drop(job);
        let _ = a.reply.send(Ok(()));
        assert!(cancelled.load(Ordering::Acquire));
    }
}
