//! What stops a gesture without saying anything about the request: another
//! program comes to the front, or an image is missing. The task looks at the
//! screen again and goes on. Every new gesture passes all the usual checks.
use super::{FOCUS, NO_FOREGROUND, STOP, task::Task};
use crate::{
    action::STALE,
    config::Result,
    delivery::{EXPIRED, OBSCURED},
    frames::FAILED,
    platform::{self, NO_CAPTURE},
};
use std::{
    sync::mpsc::Receiver,
    thread,
    time::{Duration, Instant},
};

/// How often one task can go on. A program that comes back all the time wins.
const MOST: u8 = 5;
// A program that opens can take the front twice.
const SETTLE: Duration = Duration::from_millis(500);
const SETTLE_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setback {
    Front,
    Screen,
    /// Between the last check and the input.
    Input,
}

impl Setback {
    fn of(why: &str, delivering: bool) -> Option<Self> {
        match why {
            FOCUS => Some(Self::Front),
            NO_FOREGROUND | FAILED | NO_CAPTURE => Some(Self::Screen),
            STALE | EXPIRED | OBSCURED if delivering => Some(Self::Input),
            _ => None,
        }
    }
}

impl Task<'_> {
    /// Prepare another round after `why`, or fail with it.
    pub fn carry_on(&mut self, ready: &Receiver<()>, why: &'static str) -> Result<()> {
        self.worker.check()?;
        let front = self.survive(why, platform::pressed_since)?;
        // A task prepared in advance still waits for the end of its command.
        if !self.committed {
            ready.recv().map_err(|_| STOP)?;
            self.committed = true;
        }
        if front {
            let now = settled(|| self.worker.check(), platform::front)?.ok_or(why)?;
            if Some(now) != self.app {
                let name = self.app.and_then(platform::application_name);
                self.model.record_other_application(name.as_deref());
            }
        }
        self.fence = Some(Instant::now());
        Ok(())
    }

    // Whether the front application has to settle first. Fails with `why` when
    // the task must end.
    fn survive(&mut self, why: &'static str, by_hand: impl Fn(Instant) -> bool) -> Result<bool> {
        let delivering = std::mem::take(&mut self.delivering);
        let Some(setback) = Setback::of(why, delivering) else {
            return Err(why);
        };
        // Another plan could drop the mark of a consequence, and a person who
        // changes the application takes over.
        if self.guarded
            || self.pending.needs_confirmation()
            || self.setbacks >= MOST
            || setback == Setback::Front && by_hand(self.since)
        {
            return Err(why);
        }
        self.setbacks += 1;
        self.log.trace(format_args!(
            "setback reason={setback:?} delivering={delivering} count={}",
            self.setbacks
        ));
        self.telemetry.mark("job.setback");
        // These two are only reported before the first event.
        if delivering && why != EXPIRED && why != OBSCURED {
            self.model.record_interrupted_input();
        }
        // Nothing planned on the old image is left.
        let sent = self.sent - self.sent_before;
        self.progress.cut(sent.try_into().unwrap_or(usize::MAX));
        self.step = None;
        self.expected = None;
        self.dispatched = None;
        self.reaction = None;
        self.finishing = None;
        self.active = None;
        Ok(setback != Setback::Input)
    }
}

// The application in front once it stays there, if there is one.
fn settled(check: impl Fn() -> Result<()>, front: impl Fn() -> Option<i32>) -> Result<Option<i32>> {
    let start = Instant::now();
    let (mut current, mut since) = (front(), start);
    loop {
        check()?;
        if current.is_some() && since.elapsed() >= SETTLE || start.elapsed() >= SETTLE_LIMIT {
            return Ok(current);
        }
        thread::sleep(Duration::from_millis(12));
        let now = front();
        if now != current {
            (current, since) = (now, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{action::Change, session::task::tests::with_task};
    use std::cell::Cell;

    #[test]
    fn a_program_that_comes_to_the_front_does_not_end_the_task() {
        with_task("Open the file", |task, _outside| {
            task.expected = Some(5);
            for _ in 0..MOST {
                assert_eq!(task.survive(FOCUS, |_| false), Ok(true));
                assert_eq!(task.expected, None);
            }
            assert_eq!(task.survive(FOCUS, |_| false), Err(FOCUS));
        });
    }

    #[test]
    fn a_person_who_changes_the_application_ends_the_task() {
        with_task("Open the file", |task, _outside| {
            let since = task.since;
            let by_hand = |at| {
                assert_eq!(at, since);
                true
            };
            assert_eq!(task.survive(FOCUS, by_hand), Err(FOCUS));
            // It says nothing about a missing image.
            assert_eq!(task.survive(FAILED, |_| true), Ok(true));
        });
    }

    #[test]
    fn a_consequence_is_never_planned_again_after_a_setback() {
        with_task("Send the message", |task, _outside| {
            task.guarded = true;
            assert_eq!(task.survive(FOCUS, |_| false), Err(FOCUS));
            task.guarded = false;
            task.pending.refresh(Change::Window, true).unwrap();
            assert_eq!(task.survive(FOCUS, |_| false), Err(FOCUS));
        });
    }

    #[test]
    fn only_an_input_on_its_way_can_be_planned_again_after_a_moved_target() {
        with_task("Type my name", |task, _outside| {
            for why in [STALE, EXPIRED, OBSCURED] {
                assert_eq!(task.survive(why, |_| false), Err(why));
                task.delivering = true;
                assert_eq!(task.survive(why, |_| false), Ok(false));
                assert!(!task.delivering);
            }
            // The person moved the pointer or stopped the task.
            for why in ["Pointer movement interrupted.", STOP] {
                task.delivering = true;
                assert_eq!(task.survive(why, |_| false), Err(why));
            }
        });
    }

    #[test]
    fn a_program_that_opens_can_take_the_front_twice() {
        let start = Instant::now();
        let step = Duration::from_millis(100);
        let fronts = || match start.elapsed() {
            at if at < step => Some(7),
            at if at < 2 * step => None,
            _ => Some(8),
        };
        assert_eq!(settled(|| Ok(()), fronts), Ok(Some(8)));
        assert!(start.elapsed() >= 2 * step + SETTLE);
        let checks = Cell::new(0);
        let stop = || {
            checks.set(checks.get() + 1);
            if checks.get() > 3 { Err(STOP) } else { Ok(()) }
        };
        assert_eq!(settled(stop, || None), Err(STOP));
    }
}
