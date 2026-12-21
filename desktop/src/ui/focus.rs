//! The approval prompt can take focus briefly, or get it back for good
//! when the app showing the dialog quits. Allow a normal switch first.
use std::time::{Duration, Instant};

const HANDOFF: Duration = Duration::from_millis(180);

#[derive(Default)]
pub(super) enum Recovery {
    #[default]
    Idle,
    Waiting(Instant),
    Requested,
}

impl Recovery {
    // A request is never evidence of focus. Only an observed foreground
    // process can become the next target for capture or input.
    pub fn poll(
        &mut self,
        missing: Option<i32>,
        now: Instant,
        exited: impl FnOnce(i32) -> bool,
    ) -> Option<i32> {
        let Some(previous) = missing else {
            *self = Self::Idle;
            return None;
        };
        match self {
            Self::Idle => *self = Self::Waiting(now),
            Self::Waiting(since) if now.duration_since(*since) >= HANDOFF => {
                if exited(previous) {
                    *self = Self::Requested;
                    return Some(previous);
                }
                *since = now;
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_then_exit_requests_one_handoff_until_focus_returns() {
        let start = Instant::now();
        let mut recovery = Recovery::default();
        let mut tick = |ms, missing, gone| {
            recovery.poll(missing, start + Duration::from_millis(ms), |pid| {
                assert_eq!(pid, 42);
                gone
            })
        };
        assert_eq!(tick(0, Some(42), false), None); // Local approval
        assert_eq!(tick(215, None, false), None); // Original app is back
        assert_eq!(tick(765, Some(42), false), None);
        assert_eq!(tick(970, Some(42), false), None); // App still running
        assert_eq!(tick(1200, Some(42), true), Some(42));
        assert_eq!(tick(1900, Some(42), true), None);
        assert_eq!(tick(2100, None, true), None);
        assert!(matches!(recovery, Recovery::Idle));
    }

    #[test]
    fn a_natural_switch_or_cancellation_disarms_recovery() {
        let mut recovery = Recovery::default();
        let now = Instant::now();
        for (at, missing) in [(0, Some(1)), (1, None), (2, Some(2)), (3, None)] {
            assert_eq!(
                recovery.poll(missing, now + HANDOFF * at, |_| panic!()),
                None
            );
        }
    }
}
