//! Schedule microphone segments independently of the one desktop writer.
#![forbid(unsafe_code)]

use std::collections::HashSet;

/// Recognition decodes a growing audio prefix again each time. A changed
/// hypothesis replaces its predecessor, including words already emitted.
#[derive(Debug, Default)]
pub struct TranscriptRevision {
    number: u64,
    words: Vec<String>,
}

impl TranscriptRevision {
    pub fn update(&mut self, text: &str) -> (u64, &'static str) {
        self.revise(text, false)
    }

    pub fn finish(&mut self, text: &str) -> (u64, &'static str) {
        self.revise(text, true)
    }

    pub fn current(&self, revision: u64) -> bool {
        !self.words.is_empty() && self.number == revision
    }

    /// Ignore capitalization and sentence punctuation, preserving the
    /// contents of numbers, names and URLs. No domain-specific vocabulary.
    fn revise(&mut self, text: &str, is_final: bool) -> (u64, &'static str) {
        let next: Vec<_> = text
            .split_whitespace()
            .map(|word| {
                word.trim_end_matches(['.', ',', '!', '?', '…'])
                    .to_lowercase()
            })
            .filter(|word| !word.is_empty())
            .collect();
        // Only the whole-utterance decode can retract a prior hypothesis.
        if is_final && next.is_empty() {
            if self.words.is_empty() {
                return (self.number, "empty");
            }
            self.words.clear();
            self.number += 1;
            return (self.number, "withdrawn");
        }
        if next.is_empty() || next == self.words {
            return (self.number, "unchanged");
        }
        let change = if self.words.is_empty() {
            "new"
        } else if next.starts_with(&self.words) {
            "extended"
        } else {
            "revised"
        };
        self.number += 1;
        self.words = next;
        (self.number, change)
    }
}

#[derive(Debug)]
pub struct GestureTurn {
    turn: u64,
    calls: HashSet<String>,
    last_frame: Option<u64>,
}

impl GestureTurn {
    /// Claim under the input lock, after target resolution. A second gesture
    /// needs a new observation, even if the model changed the call ID.
    pub fn claim(&mut self, turn: u64, call_id: &str, observed: u64, current: u64) -> bool {
        if self.turn != turn
            || call_id.is_empty()
            || observed != current
            || self.last_frame.is_some_and(|frame| observed <= frame)
            || !self.calls.insert(call_id.to_owned())
        {
            return false;
        }
        self.last_frame = Some(observed);
        true
    }

    pub fn new(turn: u64) -> Self {
        Self {
            turn,
            calls: HashSet::new(),
            last_frame: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_observation_allows_one_gesture() {
        let mut turn = GestureTurn::new(7);
        assert!(turn.claim(7, "a", 1, 1));
        assert!(!turn.claim(7, "b", 1, 1));
        assert!(turn.claim(7, "b", 2, 2));
        assert!(!turn.claim(7, "c", 1, 1));
    }

    #[test]
    fn stale_and_mismatched_turns_cannot_dispatch() {
        let mut turn = GestureTurn::new(8);
        assert!(!turn.claim(9, "a", 1, 1));
        assert!(!turn.claim(8, "", 1, 1));
        assert!(!turn.claim(8, "a", 1, 2));
        assert!(turn.claim(8, "a", 2, 2));
    }

    #[test]
    fn replayed_call_cannot_consume_next_observation() {
        let mut turn = GestureTurn::new(1);
        assert!(turn.claim(1, "a", 1, 1));
        assert!(!turn.claim(1, "a", 2, 2));
        assert!(turn.claim(1, "b", 2, 2));
        assert!(GestureTurn::new(2).claim(2, "a", 1, 1));
    }

    #[test]
    fn revisions_replace_instead_of_appending() {
        let mut text = TranscriptRevision::default();
        assert_eq!(text.update("Open the calendar."), (1, "new"));
        assert_eq!(text.update("open the calculator"), (2, "revised"));
        assert!(!text.current(1));
        assert_eq!(text.update("Open the calculator and…"), (3, "extended"));
        assert_eq!(text.finish("open the calculator and"), (3, "unchanged"));
        assert!(text.current(3));
    }

    #[test]
    fn empty_final_retracts_only_an_existing_preview() {
        let mut text = TranscriptRevision::default();
        assert_eq!(text.finish(" "), (0, "empty"));
        assert!(!text.current(0));
        let mut text = TranscriptRevision::default();
        assert_eq!(text.update("Thanks."), (1, "new"));
        assert_eq!(text.update(""), (1, "unchanged"));
        assert!(text.current(1));
        assert_eq!(text.finish(" ... "), (2, "withdrawn"));
        assert!(!text.current(1));
        assert!(!text.current(2));
    }

    #[test]
    fn stale_results_and_repeated_hypotheses() {
        let mut text = TranscriptRevision::default();
        assert_eq!(text.update(" ... "), (0, "unchanged"));
        assert!(!text.current(0));
        assert_eq!(text.update("Go to roomkit.live."), (1, "new"));
        assert_eq!(text.update("go to roomkit.com"), (2, "revised"));
        assert_eq!(text.update("Go to"), (3, "revised"));
        assert!(!text.current(2));
    }
}
