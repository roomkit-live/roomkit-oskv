//! Short-lived context for one open microphone. Only the UI knows which
//! commands actually ran and which replies were shown.
use crate::planner::Command;
use serde::Serialize;
use std::collections::VecDeque;

const TURNS: usize = 8;

#[derive(Serialize)]
struct Exchange {
    user: String,
    sent_inputs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    oskv: Option<String>,
}

#[derive(Default)]
pub(crate) struct Dialogue {
    recent: VecDeque<Exchange>,
    active: Option<Exchange>,
}

// Preserve the initial subject and the latest correction on long turns.
fn excerpt(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let first = text.char_indices().nth(limit / 2).unwrap().0;
    let last = text
        .char_indices()
        .rev()
        .nth(limit - limit / 2 - 2)
        .unwrap()
        .0;
    format!("{}…{}", &text[..first], &text[last..])
}

impl Dialogue {
    pub(crate) fn begin(&mut self, command: &Command) {
        if let Command::Transcript { text, receipts, .. } = command {
            self.active = Some(Exchange {
                user: excerpt(text, 512),
                sent_inputs: receipts.len(),
                oskv: None,
            });
        }
    }

    pub(crate) fn incorporate(&mut self, segment: &str) {
        if let Some(turn) = &mut self.active {
            turn.user = excerpt(&format!("{}\n{segment}", turn.user), 512);
        }
    }

    pub(crate) fn sent(&mut self) {
        if let Some(turn) = &mut self.active {
            turn.sent_inputs += 1;
        }
    }

    pub(crate) fn refresh(&self, queued: &mut Option<Command>) {
        if let Some(Command::Transcript { dialogue, .. }) = queued {
            *dialogue = self.snapshot();
        }
    }

    pub(crate) fn finish(&mut self, success: bool, displayed: Option<&str>) {
        let Some(mut turn) = self.active.take() else {
            return;
        };
        if success {
            turn.oskv = displayed.map(|text| excerpt(text, 192));
            if self.recent.len() == TURNS {
                self.recent.pop_front();
            }
            self.recent.push_back(turn);
        }
        timing!(
            "OSKV voice · dialogue turns={} displayed={}",
            self.recent.len(),
            displayed.is_some()
        );
    }

    // A follow-up can be prepared while its predecessor is finishing. Its
    // context must already include that request, even if no reply is shown.
    pub(crate) fn snapshot(&self) -> String {
        let turns = self.recent.iter().chain(&self.active);
        let skip = (self.recent.len() + usize::from(self.active.is_some())).saturating_sub(TURNS);
        let context: Vec<_> = turns.skip(skip).collect();
        if context.is_empty() {
            return String::new();
        }
        serde_json::to_string(&context).expect("dialogue contains only text and counts")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(text: &str) -> Command {
        Command::Transcript {
            text: text.into(),
            receipts: vec!["Click at (200, 100)".into()],
            trace: Default::default(),
            dialogue: String::new(),
        }
    }

    #[test]
    fn an_interrupted_or_failed_request_cannot_become_a_previous_instruction() {
        let mut history = Dialogue::default();
        history.begin(&command("Open the list"));
        history.sent();
        history.finish(true, Some("The list is open."));
        let saved = history.snapshot();
        assert!(!saved.contains("200"));
        assert!(saved.contains("\"sent_inputs\":2"));
        history.begin(&command("Delete the last one"));
        history.incorporate("And the first one");
        history.finish(false, None);
        assert_eq!(history.snapshot(), saved);
        history.finish(true, Some("Response without a spoken request"));
        assert_eq!(history.snapshot(), saved);
    }

    #[test]
    fn bounded_context_preserves_the_subject_and_recent_corrections() {
        let mut history = Dialogue::default();
        for i in 0..TURNS {
            history.begin(&command(&format!("Topic {i}")));
            history.finish(true, Some(&"🔵".repeat(300)));
        }
        history.begin(&command(&format!("Folder “summer” {}", "🖼".repeat(600))));
        history.incorporate("In the last tab.");
        let pending = history.snapshot();
        history.finish(true, None);
        assert_eq!(history.snapshot(), pending);
        let turns: Vec<serde_json::Value> = serde_json::from_str(&pending).unwrap();
        assert_eq!(turns.len(), TURNS);
        assert_eq!(turns[0]["user"], "Topic 1");
        assert_eq!(turns[0]["oskv"].as_str().unwrap().chars().count(), 192);
        let last = turns.last().unwrap();
        let user = last["user"].as_str().unwrap();
        assert_eq!(user.chars().count(), 512);
        assert!(user.starts_with("Folder “summer”") && user.ends_with("In the last tab."));
        assert!(last.get("oskv").is_none());
    }
}
