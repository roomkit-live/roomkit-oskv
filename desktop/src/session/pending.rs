//! How often a proposal can be planned again before the task stops.
use crate::{
    action::{Action, Change},
    config::Result,
    planner::{REFUSED, Refusal, UNCLEAR},
};

/// How often in a row the model can answer again after a refused reply.
const ANSWERS: u8 = 2;

// A new plan can replace a stale proposal, but cannot drop a requirement
// for confirmation. Waiting for a new frame does not reset either limit.
#[derive(Default)]
pub(super) struct PendingInput {
    pub refreshes: u8,
    refusals: u8,
    needs_confirmation: bool,
}
impl PendingInput {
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
        if self.refreshes >= 2 {
            return Err(why.message());
        }
        self.refreshes += 1;
        self.needs_confirmation |= sensitive;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
