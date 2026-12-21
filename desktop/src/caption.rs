//! Streaming text and its reading time are independent of desktop ownership.
mod markdown;
pub use markdown::StyledText;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

const STEP: Duration = Duration::from_millis(25);
pub const MAX_CHARS: usize = 2000;

#[derive(Default)]
pub struct Caption {
    source: String,
    formatted: StyledText,
    dirty: bool,
    shown: usize,
    complete: bool,
    error: bool,
    next: Option<Instant>,
    expires: Option<Instant>,
}

impl Caption {
    pub fn append(&mut self, delta: &str) {
        if self.complete {
            self.clear();
        }
        self.source.push_str(delta);
        self.dirty = true;
    }

    pub fn finish(&mut self, text: String, error: bool) {
        // The final response is authoritative, even if the stream diverged.
        if self.complete || error {
            self.clear();
        }
        self.source = text;
        self.dirty = true;
        self.complete = true;
        self.error = error;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn visible(&self) -> &str {
        &self.formatted.text[..self.shown]
    }

    #[cfg(target_os = "macos")]
    pub fn styled(&self) -> StyledText {
        self.formatted.prefix(self.shown)
    }

    pub fn revealing(&self) -> bool {
        self.shown < self.formatted.text.len()
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn label(&self) -> &'static str {
        if self.error {
            crate::i18n::tr("Interrupted")
        } else {
            crate::i18n::tr("Reply")
        }
    }

    pub fn advance(&mut self, now: Instant, reduce_motion: bool) {
        if self.expires.is_some_and(|t| now >= t) {
            self.clear();
        }
        if self.dirty {
            let formatted = markdown::parse(&self.source, self.complete);
            if !formatted.text.starts_with(self.visible()) {
                // A closing delimiter may change the interpretation of an
                // earlier fragment. Keep the common prefix already shown.
                self.shown = self
                    .visible()
                    .chars()
                    .zip(formatted.text.chars())
                    .take_while(|(a, b)| a == b)
                    .map(|(a, _)| a.len_utf8())
                    .sum();
            }
            self.formatted = formatted;
            self.dirty = false;
        }
        if self.formatted.text.is_empty() || self.expires.is_some() {
            return;
        }
        if reduce_motion {
            self.shown = self.formatted.text.len();
        } else if self.revealing() {
            let next = self.next.get_or_insert(now);
            // Keep a steady cadence even if a frame or a network packet was late.
            while now >= *next && self.shown < self.formatted.text.len() {
                let rest = &self.formatted.text[self.shown..];
                let step = (rest.chars().count() / 80).max(1);
                self.shown += rest.graphemes(true).take(step).map(str::len).sum::<usize>();
                *next += STEP;
            }
            if !self.revealing() {
                self.next = None;
            }
        }
        if self.complete && !self.revealing() {
            let seconds = (self.formatted.text.graphemes(true).count() as f64 / 15.).clamp(6., 18.);
            self.expires = Some(now + Duration::from_secs_f64(seconds));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_then_finishes_without_restarting_or_expiring_early() {
        let start = Instant::now();
        let mut c = Caption::default();
        c.append("e\u{301}ta");
        c.advance(start, false);
        assert_eq!(c.visible(), "e\u{301}");
        c.append(" !");
        c.advance(start + STEP, false);
        assert_eq!(c.visible(), "e\u{301}t");
        c.finish("e\u{301}ta !".into(), false);
        c.advance(start + 2 * STEP, false);
        assert_eq!(c.visible(), "e\u{301}ta");
        c.advance(start + 4 * STEP, false);
        assert_eq!(c.visible(), "e\u{301}ta !");
        c.advance(start + Duration::from_secs(6), false);
        assert!(!c.visible().is_empty());
        c.advance(start + Duration::from_secs(6) + 4 * STEP, false);
        assert!(c.visible().is_empty());
    }

    #[test]
    fn split_markdown_keeps_the_visible_prefix() {
        let mut c = Caption::default();
        let now = Instant::now();
        for delta in ["Result ", "*", "*52", " + 28 = 80", "*", "*"] {
            c.append(delta);
            c.advance(now, true);
            assert!(!c.visible().contains('*'), "{}", c.visible());
        }
        assert_eq!(c.visible(), "Result 52 + 28 = 80");
        assert!(c.formatted.spans[0].1.bold);
        c.finish("Result **52 + 28 = 80**".into(), false);
        c.advance(now, false);
        assert_eq!(c.visible(), "Result 52 + 28 = 80");
    }

    #[test]
    fn reduced_motion_and_failed_stream_replace_partial_text() {
        let t = Instant::now();
        let mut c = Caption::default();
        c.append("Partial result");
        c.advance(t, true);
        c.advance(t + Duration::from_secs(20), true);
        assert_eq!(c.visible(), "Partial result");
        c.finish("Connection interrupted".into(), true);
        c.advance(t + Duration::from_secs(20), true);
        assert_eq!(c.visible(), "Connection interrupted");
        assert_eq!(c.label(), crate::i18n::tr("Interrupted"));
        c.clear();
        assert!(c.visible().is_empty());
        assert!(!c.revealing());
    }
}
