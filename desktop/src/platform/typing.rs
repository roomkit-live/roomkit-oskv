//! A text typed key by key, for the platforms where OSKV sends each key.
use crate::{action::STALE, config::Result};
use std::time::{Duration, Instant};

/// The rest of a text, typed in short steps so that stopping the task ends it
/// between two keys. Every key is up between two steps.
pub struct Typing {
    chars: std::vec::IntoIter<char>,
    last: Instant,
    // Since when the application does not name the control of the next key.
    unanswered: Option<Instant>,
}

impl Typing {
    pub fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect::<Vec<_>>().into_iter(),
            last: Instant::now(),
            unanswered: None,
        }
    }

    /// Type for one step. True when nothing is left. `ready` tells whether the
    /// next key can be sent, and whether it can activate a control. `send`
    /// presses and releases the key of a character.
    pub fn poll(
        &mut self,
        ready: impl Fn(bool) -> Result<bool>,
        mut send: impl FnMut(char) -> Result<()>,
    ) -> Result<bool> {
        // The UI draws and listens between two steps.
        const STEP: Duration = Duration::from_millis(16);
        // The last character can move the keyboard to a button. Give the
        // application some time to tell before a space activates it.
        const SETTLE: Duration = Duration::from_millis(10);
        const PATIENCE: Duration = Duration::from_secs(2);
        let start = Instant::now();
        while start.elapsed() < STEP {
            let Some(&next) = self.chars.as_slice().first() else {
                break;
            };
            // A line break can act as Enter in some applications.
            let effect = matches!(next, ' ' | '\n' | '\r');
            if effect {
                std::thread::sleep(SETTLE.saturating_sub(self.last.elapsed()));
            }
            if !ready(effect)? {
                let since = self.unanswered.get_or_insert_with(Instant::now);
                if since.elapsed() > PATIENCE {
                    return Err(STALE);
                }
                break;
            }
            self.unanswered = None;
            self.chars.next();
            send(next)?;
            self.last = Instant::now();
        }
        Ok(self.chars.as_slice().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_key_that_can_activate_a_button_waits_for_its_name() {
        let effects = std::cell::RefCell::new(vec![]);
        let mut sent = String::new();
        let mut typing = Typing::new("a b\n");
        let ready = |effect| {
            effects.borrow_mut().push(effect);
            Ok(true)
        };
        let done = typing.poll(ready, |c| {
            sent.push(c);
            Ok(())
        });
        assert_eq!(done, Ok(true));
        assert_eq!(sent, "a b\n");
        assert_eq!(*effects.borrow(), [false, true, false, true]);
    }

    #[test]
    fn a_space_is_held_back_while_the_application_does_not_answer() {
        let sent = std::cell::RefCell::new(String::new());
        let send = |c| {
            sent.borrow_mut().push(c);
            Ok(())
        };
        let mut typing = Typing::new("a b");
        let unnamed = |effect: bool| Ok(!effect);
        assert_eq!(typing.poll(unnamed, send), Ok(false));
        assert_eq!(*sent.borrow(), "a", "the space waits");
        typing.unanswered = Some(Instant::now() - Duration::from_secs(3));
        assert_eq!(typing.poll(unnamed, send), Err(STALE));
        assert_eq!(*sent.borrow(), "a");
    }
}
