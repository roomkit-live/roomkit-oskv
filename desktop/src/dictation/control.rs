//! A local interruption can revoke a pending gesture, never approve one.
use crate::i18n::{Lexicon, lexicons, normalize};

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
pub(super) enum Control {
    Redirect,
    /// "Wait" also opens ordinary requests. Only a final can stop on it.
    Wait,
    /// "Arrête de lire" can address OSKV or an application.
    Activity,
    Stop,
}

// Punctuation separates a stop from its explanation. "Arrête, pas ça" and
// "arrête pas" have opposite meanings.
const BREAK: &str = "|";

fn phrase(text: &str) -> String {
    let mut words = String::new();
    for c in normalize(text).chars() {
        match c {
            _ if c.is_alphanumeric() => words.push(c),
            ',' | '.' | ';' | ':' | '!' | '?' | '…' => words.push_str(" | "),
            _ => words.push(' '),
        }
    }
    let mut words: Vec<_> = words.split_whitespace().collect();
    words.dedup_by(|a, b| a == b && *a == BREAK);
    words.join(" ").trim_matches(['|', ' ']).to_owned()
}
fn unbroken(phrase: &str) -> String {
    phrase
        .split(' ')
        .filter(|w| *w != BREAK)
        .collect::<Vec<_>>()
        .join(" ")
}

// The longest option counts: "not that one" also starts with "not that".
fn strip<'a>(text: &'a str, options: &[String]) -> Option<&'a str> {
    let rests = options.iter().filter_map(|s| {
        let rest = text.strip_prefix(s)?;
        if rest.is_empty() {
            Some(rest)
        } else {
            rest.strip_prefix(' ')
        }
    });
    rests.min_by_key(|rest| rest.len())
}
// "Arrête ça tout de suite, s'il te plaît" adds nothing to "arrête".
fn only(mut text: &str, options: &[String]) -> bool {
    while let Some(rest) = strip(text, options) {
        text = rest;
    }
    text.is_empty()
}
fn contains(text: &str, options: &[String]) -> bool {
    let padded = format!(" {text} ");
    options.iter().any(|s| padded.contains(&format!(" {s} ")))
}
// Shared verbs must respect negations and deferrals in either language.
fn blocked(tail: &str) -> bool {
    lexicons().iter().any(|l| {
        let object = strip(tail, &l.object).unwrap_or(tail);
        contains(tail, &l.deferral)
            || strip(tail, &l.negation).is_some()
            || strip(object, &l.negation).is_some()
    })
}
// One clause that only says what was wrong, as in "Stop, not that one".
fn explains(clause: &str) -> bool {
    !clause.contains(BREAK) && lexicons().iter().any(|l| contains(clause, &l.negation))
}

fn classify(phrase: &str, l: &Lexicon) -> Option<Control> {
    let mut request = phrase;
    loop {
        let (clause, rest) = request.split_once(" | ").unwrap_or((request, ""));
        if l.wait.iter().any(|w| w == clause) {
            if rest.is_empty() || explains(rest) || l.simple.iter().any(|s| s == rest) {
                return Some(Control::Wait);
            }
            request = rest;
            continue;
        }
        let next = request
            .strip_prefix("| ")
            .or_else(|| strip(request, &l.prefix))
            .or_else(|| {
                (request.len() < phrase.len())
                    .then(|| strip(request, &l.object))
                    .flatten()
            });
        let Some(rest) = next else { break };
        request = rest;
    }
    if let Some(tail) = strip(request, &l.redirect) {
        return (!blocked(tail)).then_some(Control::Redirect);
    }
    let tail = strip(request, &l.stop)?;
    if blocked(tail) {
        return None;
    }
    let explanation = tail.strip_prefix("| ");
    let words = unbroken(tail);
    Some(
        if only(&words, &l.simple) || explanation.is_some_and(explains) {
            Control::Stop
        } else if strip(&words, &l.activity).is_some() && !contains(&words, &l.sequence) {
            Control::Activity
        } else {
            Control::Redirect
        },
    )
}
// "Stop stop stop" and "arrête, arrête" say the same thing once.
fn once(phrase: &str) -> String {
    let mut clauses: Vec<_> = phrase
        .split(" | ")
        .map(|clause| {
            let mut words: Vec<_> = clause.split(' ').collect();
            words.dedup();
            words.join(" ")
        })
        .collect();
    clauses.dedup();
    clauses.join(" | ")
}
// People object before they say stop, as in "Not the blue one, stop!". A later
// clause counts if it is a stop on its own, unless a condition comes first.
fn late(phrase: &str, l: &Lexicon) -> Option<Control> {
    phrase.match_indices(" | ").find_map(|(at, mark)| {
        let (earlier, rest) = (&phrase[..at], &phrase[at + mark.len()..]);
        let clause = rest.split(" | ").next()?;
        let deferred = lexicons().iter().any(|l| contains(earlier, &l.deferral));
        (!deferred && classify(clause, l) == Some(Control::Stop))
            .then(|| classify(rest, l))
            .flatten()
    })
}
fn control(text: &str) -> Option<Control> {
    let whole = once(&phrase(text));
    // What follows a colon can be a text to write.
    let own = once(&phrase(text.split(':').next().unwrap_or_default()));
    // A shared verb may have a recognized stop suffix in only one locale.
    lexicons()
        .iter()
        .filter_map(|l| classify(&whole, l).or_else(|| late(&own, l)))
        .max()
}

/// Classify a segment that may continue an unfinished one. A stop counts on
/// its own, unless the first fragment is a condition or a negation.
pub(super) fn intent(prefix: &str, text: &str, is_final: bool) -> Option<Control> {
    let first = unbroken(&phrase(prefix));
    let deferred = lexicons()
        .iter()
        .any(|l| contains(&first, &l.deferral) || contains(&first, &l.preverb));
    let alone = control(text).filter(|c| *c != Control::Redirect && !deferred);
    alone
        .or_else(|| control(&format!("{prefix}{text}")))
        .filter(|c| *c != Control::Wait || is_final)
}

/// Words added to a request that take back what it asked for so far.
pub(super) fn retracts(before: &str, now: &str) -> bool {
    let (before, now) = (unbroken(&phrase(before)), unbroken(&phrase(now)));
    let added = now.strip_prefix(&before).unwrap_or(&now);
    lexicons()
        .iter()
        .any(|l| contains(added.trim(), &l.retraction))
}

#[cfg(test)]
mod tests {
    use super::{
        Control::{self, *},
        control,
    };

    fn stops(phrase: &str) -> Option<Control> {
        // Both forms stop a running task.
        control(phrase).map(|c| if c == Activity { Stop } else { c })
    }

    #[test]
    fn local_interruptions_and_deferred_instructions() {
        for (phrase, expected) in [
            ("Can you stop?", Some(Stop)),
            ("Stop the game and close", Some(Redirect)),
            ("Stop the music.", Some(Redirect)),
            ("Stop when done", None),
            ("Stopwatch", None),
            ("Please close the app", Some(Redirect)),
            ("Do not stop", None),
            ("Close the file when ready", None),
            ("Type stop", None),
            ("No, stop!", Some(Stop)),
            ("Stop, not that one", Some(Stop)),
            ("Stop, not that one, open Photos", Some(Redirect)),
            ("Stop, when the page is ready", None),
            ("Wait for the page to load", None),
            ("No, not that one, stop!", Some(Stop)),
            ("Not the blue one, stop!", Some(Stop)),
            ("Oh, stop!", Some(Stop)),
            ("Hey stop", Some(Stop)),
            ("Just stop", Some(Stop)),
            ("I said stop!", Some(Stop)),
            ("Stop stop stop", Some(Stop)),
            ("Stop it right now, please.", Some(Stop)),
            ("Cancel that", Some(Stop)),
            ("Stop typing", Some(Stop)),
            ("Wait wait wait", Some(Wait)),
            ("Not that one, stop, open Photos", Some(Redirect)),
            ("Stop it and close the window", Some(Redirect)),
            ("Stop that song", Some(Redirect)),
            ("When it is done, stop.", None),
            ("Not now, stop when it is done", None),
            ("I said don't stop", None),
            ("Write to Alex: no, stop!", None),
            ("Open the timer, stop the music", None),
        ] {
            assert_eq!(stops(phrase), expected, "{phrase}");
        }
    }
    #[test]
    fn spoken_regressions() {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("../../i18n/fr.cases.json")).unwrap();
        for (kind, expected) in [
            ("redirect", Some(Redirect)),
            ("stop", Some(Stop)),
            ("ordinary", None),
        ] {
            let cases = fixtures[kind].as_array().unwrap();
            assert!(!cases.is_empty());
            for item in cases {
                let phrase = item.as_str().unwrap();
                assert_eq!(stops(phrase), expected, "{phrase}");
            }
        }
    }
}
