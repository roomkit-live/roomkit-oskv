//! The WhatsApp account linked to this computer and the phones it answers.
use super::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhatsApp {
    /// Turned on in the experimental settings. Off, OSKV never connects.
    pub opted_in: bool,
    /// Stay online and answer the video calls of `callers`.
    pub enabled: bool,
    /// Number of the linked account, digits only.
    pub account: Option<String>,
    /// Numbers with their `+`, or the `@lid` identifiers WhatsApp sends instead.
    pub callers: Vec<String>,
}

const CALLERS: usize = 10;

impl WhatsApp {
    pub fn is_unused(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<()> {
        let known = |id: &String| caller(id).as_ref() == Ok(id);
        let account = self
            .account
            .as_ref()
            .is_none_or(|n| known(&format!("+{n}")));
        if account && self.callers.len() <= CALLERS && self.callers.iter().all(known) {
            Ok(())
        } else {
            Err("Check the WhatsApp numbers.")
        }
    }

    /// Let this phone call. Adding it twice changes nothing.
    pub fn allow(&mut self, text: &str) -> Result<()> {
        let id = caller(text)?;
        if self.account.as_ref().is_some_and(|n| id == format!("+{n}")) {
            return Err("WhatsApp cannot call itself. Add the number of another account.");
        }
        if self.callers.contains(&id) {
            return Ok(());
        }
        if self.callers.len() == CALLERS {
            return Err("Remove a phone before adding another one.");
        }
        self.callers.push(id);
        Ok(())
    }
}

/// A number as people write it, or an identifier as WhatsApp sends it.
fn caller(text: &str) -> Result<String> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit());
    let text = text.trim();
    if text.strip_suffix("@lid").is_some_and(digits) {
        return Ok(text.to_owned());
    }
    let compact: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.' | '(' | ')'))
        .collect();
    let number = compact
        .strip_prefix('+')
        .or_else(|| compact.strip_prefix("00"))
        .unwrap_or_default();
    if digits(number) && (7..=15).contains(&number.len()) && !number.starts_with('0') {
        Ok(format!("+{number}"))
    } else {
        Err("Enter the number with its country code, for example +1 418 555 0123.")
    }
}

/// Whether a number can be dialed. An identifier can only call.
pub fn dialable(caller: &str) -> bool {
    caller.starts_with('+')
}

/// Enough to recognize a phone without showing its number on a shared screen.
pub fn masked(caller: &str) -> String {
    let id = caller.strip_suffix("@lid");
    let digits = id.unwrap_or(caller);
    let end = &digits[digits.len().saturating_sub(4)..];
    match id {
        Some(_) => format!("WhatsApp ID ••••{end}"),
        None => format!("+••••{end}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_stored_as_whatsapp_reports_them() {
        let mut settings = WhatsApp::default();
        for text in ["+1 (418) 555-0123", "0014185550123", " +1.418.555.0123 "] {
            settings.allow(text).unwrap();
        }
        settings.allow("12025550199@lid").unwrap();
        assert_eq!(settings.callers, ["+14185550123", "12025550199@lid"]);
        settings.validate().unwrap();
        // A national number is ambiguous, and an identifier is never a number.
        for text in ["", "+", "418 555 0123", "+0123456789", "abc@lid", "12@g.us"] {
            assert!(settings.allow(text).is_err(), "{text}");
        }
        assert!(dialable("+14185550123") && !dialable("12025550199@lid"));
    }

    #[test]
    fn the_linked_account_cannot_be_its_own_caller() {
        let mut settings = WhatsApp {
            account: Some("14185550123".into()),
            ..Default::default()
        };
        assert!(settings.allow("+1 418 555 0123").is_err());
        assert!(settings.callers.is_empty());
    }

    #[test]
    fn edited_files_cannot_authorize_a_malformed_caller() {
        for callers in [vec!["14185550123".into()], vec!["*".into()]] {
            let settings = WhatsApp {
                callers,
                ..Default::default()
            };
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn a_masked_phone_shows_four_digits() {
        assert_eq!(masked("+14185550123"), "+••••0123");
        assert_eq!(masked("12025550199@lid"), "WhatsApp ID ••••0199");
    }
}
