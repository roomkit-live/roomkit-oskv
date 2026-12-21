//! A local interruption can revoke a pending gesture, never approve one.
use crate::i18n::{Lexicon, lexicons, normalize};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Control {
    Stop,
    Redirect,
}

fn strip<'a>(text: &'a str, options: &[String]) -> Option<&'a str> {
    options.iter().find_map(|s| {
        let rest = text.strip_prefix(s)?;
        if rest.is_empty() {
            Some(rest)
        } else {
            rest.strip_prefix(' ')
        }
    })
}
fn contains(text: &str, options: &[String]) -> bool {
    let padded = format!(" {text} ");
    options.iter().any(|s| padded.contains(&format!(" {s} ")))
}
fn classify(phrase: &str, l: &Lexicon) -> Option<Control> {
    let mut request = phrase;
    while let Some(rest) = strip(request, &l.prefix).or_else(|| {
        if request.len() < phrase.len() {
            strip(request, &l.object)
        } else {
            None
        }
    }) {
        request = rest;
    }
    if strip(request, &l.redirect).is_some() {
        return (!contains(request, &l.guard)).then_some(Control::Redirect);
    }
    let tail = strip(request, &l.stop)?;
    // Shared stop verbs must respect deferrals in either language.
    if lexicons()
        .iter()
        .any(|locale| contains(tail, &locale.guard))
    {
        return None;
    }
    Some(
        if tail.is_empty()
            || l.simple.iter().any(|p| p == tail)
            || (strip(tail, &l.activity).is_some() && !contains(tail, &l.sequence))
        {
            Control::Stop
        } else {
            Control::Redirect
        },
    )
}
pub(super) fn control(text: &str) -> Option<Control> {
    let phrase = normalize(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    // A shared verb may have a recognized stop suffix in only one locale.
    lexicons()
        .iter()
        .filter_map(|l| classify(&phrase, l))
        .max_by_key(|c| *c == Control::Stop)
}

#[cfg(test)]
mod tests {
    use super::{Control::*, control};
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
        ] {
            assert_eq!(control(phrase), expected, "{phrase}");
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
                assert_eq!(control(phrase), expected, "{phrase}");
            }
        }
    }
}
