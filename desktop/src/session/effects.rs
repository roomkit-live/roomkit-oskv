//! What the desktop shows after an input: a new frame, a closed sheet or an
//! application that quits.
use super::{FOCUS, PostInput, Worker};
use crate::{
    config::Result,
    confirmation::{SheetResult, SheetWatch},
    frames::{Frame, Reader},
    platform,
};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

// A focus change alone cannot confirm Quit. Bind the transition to the
// first successor and reject a second switch, even if the old app exits.
struct ExitWatch {
    previous: i32,
    successor: Option<i32>,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum QuitState {
    Exited(i32),
    Dialog,
}
impl ExitWatch {
    fn observe(
        &mut self,
        front: Option<i32>,
        exited: bool,
        modal: bool,
    ) -> Result<Option<QuitState>> {
        let Some(pid) = front else { return Ok(None) };
        if self.successor.is_some_and(|seen| seen != pid) {
            return Err(FOCUS);
        }
        if pid == self.previous {
            return Ok(modal.then_some(QuitState::Dialog));
        }
        self.successor = Some(pid);
        Ok(exited.then_some(QuitState::Exited(pid)))
    }
}

impl Worker {
    pub(super) fn await_exit(&self, previous: i32) -> Result<QuitState> {
        let deadline = Instant::now() + Duration::from_millis(2500);
        let mut probe = Instant::now() + Duration::from_millis(200);
        let mut watch = ExitWatch {
            previous,
            successor: None,
        };
        while Instant::now() < deadline {
            self.check()?;
            let front = platform::front();
            let exited =
                front.is_some_and(|pid| pid != previous) && platform::application_exited(previous);
            let modal = front == Some(previous) && Instant::now() >= probe && {
                probe = Instant::now() + Duration::from_millis(200);
                platform::has_modal_dialog(previous)
            };
            if let Some(state) = watch.observe(front, exited, modal)? {
                return Ok(state);
            }
            thread::sleep(Duration::from_millis(20));
        }
        Err("Could not confirm that the app quit. Check the screen.")
    }
    pub(super) fn post_input(&self, video: &Reader, mut wait: PostInput) -> Result<Arc<Frame>> {
        let mut after = wait.after;
        loop {
            self.check()?;
            let frame = video.after_input(after)?;
            if wait.ready(&frame)? {
                return Ok(frame);
            }
            after = frame.started + Duration::from_millis(1);
        }
    }
    // The approved click was already delivered. Observe through the sheet
    // animation and any focus gap without ever issuing another input.
    pub(super) fn verify_sheet(
        &self,
        video: &Reader,
        mut watch: SheetWatch,
        after: Instant,
    ) -> Result<(Arc<Frame>, SheetResult)> {
        let next = |after| {
            self.check()?;
            video.after_input(after).map_err(|reason| {
                timing!("OSKV approval · result=unverified reason={reason}");
                "Approved click sent once. I couldn't check the result on screen."
            })
        };
        let mut frame = next(after)?;
        let deadline = frame.started + Duration::from_millis(900);
        loop {
            self.check()?;
            if let Some(result) = watch.observe(&frame.screen, frame.started >= deadline) {
                return Ok((frame, result));
            }
            frame = next(frame.started + Duration::from_millis(1))?;
        }
    }
    // The first frame after a Dock click can show a window mid-animation.
    // Closing the last window can also shift every Dock icon. Consume a
    // bounded number of local frames before sending one to the model.
    pub(super) fn settle(
        &self,
        video: &Reader,
        mut frame: Arc<Frame>,
        after_close: bool,
    ) -> Result<Arc<Frame>> {
        let start = frame.started;
        for _ in 0..4 {
            self.check()?;
            let next = video.after_input(frame.started + Duration::from_millis(1))?;
            if next.pid != frame.pid {
                return Err(FOCUS);
            }
            let ready = if after_close {
                frame.screen.edges_stable(&next.screen)
            } else {
                !next.screen.windows.is_empty() && frame.screen.windows == next.screen.windows
            };
            frame = next;
            if ready || start.elapsed() >= Duration::from_millis(500) {
                break;
            }
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Event, Job, Outcome};
    use super::*;
    use crate::action::{Screen, Surfaces, Window};
    use crate::frames::LiveScreen;
    use image::RgbImage;

    #[test]
    fn approved_sheet_survives_a_focus_gap_without_replaying_the_click() {
        let document = Window {
            owner: 42,
            id: 1,
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        let sheet = Window {
            id: 2,
            left: 10,
            right: 90,
            bottom: 50,
            ..document
        };
        let mut screen = Screen {
            keyboard_owner: Some(42),
            pixels: RgbImage::new(100, 100),
            surfaces: Surfaces::Listed,
            windows: vec![sheet, document],
            background: vec![],
            panels: vec![],
        };
        let watch = SheetWatch::new(&screen, sheet);
        let job = Job::spawn(move |worker| {
            worker.review("Discard changes".into(), Some(42), Some((99, 0)))?;
            let after = Instant::now();
            let mut n = 0;
            let feed = LiveScreen::produce(move || {
                n += 1;
                match n {
                    1 => Ok(Some((42, screen.clone()))),
                    2..=4 => Ok(None),
                    _ => {
                        screen.windows.clear();
                        screen.keyboard_owner = Some(43);
                        Ok(Some((43, screen.clone())))
                    }
                }
            });
            let (frame, result) = worker.verify_sheet(&feed.reader(), watch, after)?;
            assert_eq!(result, SheetResult::WindowGone);
            assert_eq!(frame.pid, 43);
            assert!(frame.number >= 3);
            Ok(Outcome::Reply(String::new()))
        });
        let Event::Approval(approval) = job.events.recv().unwrap() else {
            panic!()
        };
        assert_eq!(approval.pid, Some(42));
        assert_eq!(approval.point, Some((99, 0)));
        approval.reply.send(()).unwrap();
        assert!(matches!(job.events.recv(), Ok(Event::Finished(Ok(_)))));
    }

    #[test]
    fn failure_after_approval_reports_the_click_and_does_not_retry() {
        let sheet = Window {
            owner: 42,
            id: 2,
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        };
        let screen = Screen {
            keyboard_owner: Some(42),
            pixels: RgbImage::new(10, 10),
            surfaces: Surfaces::Listed,
            windows: vec![sheet],
            background: vec![],
            panels: vec![],
        };
        let job = Job::spawn(move |worker| {
            let feed = LiveScreen::produce(|| Err("Capture failed"));
            worker.verify_sheet(
                &feed.reader(),
                SheetWatch::new(&screen, sheet),
                Instant::now(),
            )?;
            panic!("capture failure should stop the turn")
        });
        assert!(
            matches!(job.events.recv(), Ok(Event::Finished(Err(reason))) if reason.contains("sent once"))
        );
    }

    #[test]
    fn quit_requires_a_new_foreground_and_a_confirmed_exit() {
        let mut watch = ExitWatch {
            previous: 101,
            successor: None,
        };
        assert_eq!(watch.observe(Some(101), false, false), Ok(None));
        assert_eq!(watch.observe(None, true, false), Ok(None));
        assert_eq!(watch.observe(Some(101), true, false), Ok(None));
        assert_eq!(watch.observe(Some(102), false, false), Ok(None));
        assert_eq!(
            watch.observe(Some(102), true, false),
            Ok(Some(QuitState::Exited(102)))
        );
    }

    #[test]
    fn a_quit_dialog_belongs_to_the_original_app_and_is_not_an_exit() {
        let mut watch = ExitWatch {
            previous: 101,
            successor: None,
        };
        assert_eq!(watch.observe(None, false, true), Ok(None));
        assert_eq!(
            watch.observe(Some(101), false, true),
            Ok(Some(QuitState::Dialog))
        );
        assert_eq!(watch.observe(Some(102), false, true), Ok(None));
        assert_eq!(watch.observe(Some(101), false, true), Err(FOCUS));
    }

    #[test]
    fn another_switch_during_quit_stops_the_command() {
        for changed in [101, 103] {
            let mut watch = ExitWatch {
                previous: 101,
                successor: None,
            };
            assert_eq!(watch.observe(Some(102), false, false), Ok(None));
            assert_eq!(watch.observe(Some(changed), true, false), Err(FOCUS));
        }
    }
}
