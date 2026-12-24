//! How often a proposal can be planned again before the task stops.
use crate::{
    action::{Action, Change, Screen},
    config::Result,
    frames::Frame,
    planner::{REFUSED, Refusal, UNCLEAR},
};
use std::sync::Arc;

// The model can aim a few pixels away on another image of the same button.
const AIM: u32 = 8;

/// How often in a row the model can answer again after a refused reply.
const ANSWERS: u8 = 2;

/// How often one gesture can be planned again because the screen changed.
const REFRESHES: u8 = 4;
/// The same for a gesture that needs an approval.
const REVIEWED: u8 = 2;

// A new plan can replace a stale proposal, but cannot drop a requirement
// for confirmation. Waiting for a new frame does not reset either limit.
#[derive(Default)]
pub(super) struct PendingInput {
    pub refreshes: u8,
    refusals: u8,
    needs_confirmation: bool,
    // The last gesture that a moving window held back.
    held: Option<(Arc<Frame>, Action)>,
}
impl PendingInput {
    /// A log or a video never stops. The gesture waits for a second answer.
    pub fn hold(&mut self, planned: &Arc<Frame>, action: &Action) {
        self.held = Some((planned.clone(), action.clone()));
    }

    /// The model chose this gesture again, on a later image of the same windows.
    pub fn chosen_again(&self, planned: &Frame, action: &Action) -> bool {
        self.held.as_ref().is_some_and(|(earlier, held)| {
            earlier.pid == planned.pid
                && earlier.number != planned.number
                && earlier.screen.same_surfaces(&planned.screen)
                && same_gesture(held, action)
        })
    }

    // One fresh proposal before delivery, sharing the stale-frame budget.
    // Never retry a delivery failure or replace a sensitive action.
    pub fn replan_invalid(&mut self, actions: &[Action], sensitive: bool) -> Result<()> {
        if sensitive || self.needs_confirmation {
            return Err(crate::action::INVALID);
        }
        match actions {
            [Action::Scroll { .. } | Action::Press { .. } | Action::Type { .. }]
            | [Action::Draw { .. }, ..]
                if self.refreshes == 0 =>
            {
                self.refreshes += 1;
                Ok(())
            }
            [Action::Scroll { .. }] => {
                Err("Invalid scroll position or distance. Scroll cancelled.")
            }
            _ => Err(crate::action::INVALID),
        }
    }

    // The requirement for confirmation stays for the next answer. A refused
    // reply that marked a consequence gets no other try.
    pub fn replan_refused(&mut self, why: Refusal) -> Result<()> {
        if !why.recoverable() {
            return Err(UNCLEAR);
        }
        if self.refusals >= ANSWERS {
            return Err(REFUSED);
        }
        self.refusals += 1;
        Ok(())
    }

    // A secret that has no place to go yet. The model can click its field, or
    // tell the user what is missing.
    pub fn replan_secret(&mut self, why: &'static str) -> Result<()> {
        if self.refusals >= ANSWERS {
            return Err(why);
        }
        self.refusals += 1;
        Ok(())
    }

    pub fn check(&self, action: &Action, sensitive: bool) -> Result<()> {
        if self.needs_confirmation && !sensitive && action != &Action::Observe {
            return Err(crate::action::STALE);
        }
        Ok(())
    }
    pub fn refresh(&mut self, why: Change, sensitive: bool) -> Result<()> {
        self.needs_confirmation |= sensitive;
        let most = if self.needs_confirmation {
            REVIEWED
        } else {
            REFRESHES
        };
        if self.refreshes >= most {
            return Err(why.message());
        }
        self.refreshes += 1;
        Ok(())
    }
    pub fn needs_confirmation(&self) -> bool {
        self.needs_confirmation
    }
}

/// What a window that moves by itself can change around a gesture. A shared
/// screen does not say which window moved.
pub(super) fn moves_by_itself(
    planned: &Screen,
    now: &Screen,
    action: &Action,
    why: Change,
) -> bool {
    let scrolls = matches!(action, Action::Scroll { .. });
    (matches!(why, Change::Content | Change::Desktop) || scrolls && why == Change::Target)
        && !planned.composited()
        && !now.composited()
        && planned.same_surfaces(now)
}

fn same_gesture(a: &Action, b: &Action) -> bool {
    let same_kind = match (a, b) {
        (Action::Draw { .. }, _) => a == b,
        (Action::Scroll { lines: a, .. }, Action::Scroll { lines: b, .. }) => {
            a.signum() == b.signum()
        }
        _ => a.kind() == b.kind(),
    };
    same_kind
        && match (a.point(), b.point()) {
            (Some(a), Some(b)) => a.0.abs_diff(b.0) <= AIM && a.1.abs_diff(b.1) <= AIM,
            _ => a == b,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_gesture_must_be_chosen_again_on_another_image_of_the_same_windows() {
        let earlier = Arc::new(crate::dictation::tests::frame(1));
        let later = crate::dictation::tests::frame(2);
        let click = |x| Action::Click { x, y: 40 };
        let scroll = |lines| Action::Scroll {
            x: 70,
            y: 40,
            lines,
        };
        let text = |text: &str| Action::Type { text: text.into() };
        let mut pending = PendingInput::default();
        assert!(!pending.chosen_again(&later, &click(70)));
        pending.hold(&earlier, &click(70));
        assert!(pending.chosen_again(&later, &click(70 + AIM)));
        assert!(!pending.chosen_again(&later, &click(71 + AIM)));
        assert!(!pending.chosen_again(&later, &Action::RightClick { x: 70, y: 40 }));
        // The same image says nothing new.
        assert!(!pending.chosen_again(&earlier, &click(70)));
        let mut other = crate::dictation::tests::frame(2);
        other.screen.keyboard_owner = Some(7);
        assert!(!pending.chosen_again(&other, &click(70)));

        pending.hold(&earlier, &scroll(6));
        assert!(pending.chosen_again(&later, &scroll(4)));
        assert!(!pending.chosen_again(&later, &scroll(-6)));
        pending.hold(&earlier, &text("yes"));
        assert!(pending.chosen_again(&later, &text("yes")));
        assert!(!pending.chosen_again(&later, &text("no")));
    }

    #[test]
    fn only_one_isolated_invalid_scroll_can_request_a_fresh_plan() {
        let mut pending = PendingInput::default();
        let scroll = Action::Scroll {
            x: 11,
            y: 8,
            lines: 0,
        };
        let click = Action::Click { x: 11, y: 8 };
        assert_eq!(
            pending.replan_invalid(std::slice::from_ref(&click), false),
            Err(crate::action::INVALID)
        );
        assert!(
            pending
                .replan_invalid(&[scroll.clone(), click], false)
                .is_err()
        );
        let single = std::slice::from_ref(&scroll);
        pending.replan_invalid(single, false).unwrap();
        assert!(pending.replan_invalid(single, false).is_err());

        let mut stale = PendingInput::default();
        stale.refresh(Change::Target, true).unwrap();
        assert!(stale.replan_invalid(single, false).is_err());
        assert!(stale.needs_confirmation);
    }

    #[test]
    fn an_unsupported_key_or_text_can_be_replanned_once_without_sending_input() {
        let key = Action::Press {
            key: "PageDown".into(),
        };
        let long = Action::Type {
            text: "a".repeat(2000),
        };
        for action in [[key], [long]] {
            let mut pending = PendingInput::default();
            assert!(action[0].validate((1920, 1080)).is_err());
            assert!(pending.replan_invalid(&action, true).is_err());
            pending.replan_invalid(&action, false).unwrap();
            assert!(pending.replan_invalid(&action, false).is_err());
            let mut stale = PendingInput::default();
            stale.refresh(Change::Target, true).unwrap();
            assert!(stale.replan_invalid(&action, false).is_err());
            assert!(stale.needs_confirmation);
        }
    }

    #[test]
    fn a_refused_reply_can_be_answered_again_twice_and_keeps_the_confirmation() {
        let mut pending = PendingInput::default();
        assert_eq!(pending.replan_refused(Refusal::Sensitive), Err(UNCLEAR));
        pending.refresh(Change::Target, true).unwrap();
        for _ in 0..ANSWERS {
            pending.replan_refused(Refusal::Arguments).unwrap();
        }
        assert_eq!(pending.replan_refused(Refusal::Arguments), Err(REFUSED));
        let click = Action::Click { x: 70, y: 35 };
        assert_eq!(pending.check(&click, false), Err(crate::action::STALE));
    }

    #[test]
    fn an_ordinary_gesture_gets_more_plans_than_a_sensitive_one() {
        let mut pending = PendingInput::default();
        for _ in 0..REFRESHES {
            pending.refresh(Change::Window, false).unwrap();
        }
        let why = Err(Change::Target.message());
        assert_eq!(pending.refresh(Change::Target, false), why);
        let mut pending = PendingInput::default();
        for _ in 0..REVIEWED {
            pending.refresh(Change::Window, false).unwrap();
        }
        assert_eq!(pending.refresh(Change::Target, true), why);
    }

    #[test]
    fn stale_sensitive_proposal_cannot_become_automatic_or_retry_forever() {
        let click = Action::Click { x: 70, y: 35 };
        let mut pending = PendingInput::default();
        pending.check(&click, false).unwrap();
        pending.refresh(Change::Window, true).unwrap();
        pending.check(&Action::Observe, false).unwrap();
        assert_eq!(pending.check(&click, false), Err(crate::action::STALE));
        pending.check(&click, true).unwrap();
        pending.refresh(Change::Content, true).unwrap();
        assert_eq!(
            pending.refresh(Change::Window, true),
            Err(Change::Window.message())
        );
    }
}
