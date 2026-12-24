//! UI strings and spoken controls. Only static interface text is translated.
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub fn language() -> &'static str {
    static LANGUAGE: LazyLock<String> = LazyLock::new(|| {
        std::env::var("OSKV_LANGUAGE")
            .unwrap_or_else(|_| sys_locale::get_locale().unwrap_or_default())
    });
    if LANGUAGE
        .split(['-', '_', '.'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("fr"))
    {
        "fr"
    } else {
        "en"
    }
}

// English source strings are the fallback. Never translate arbitrary user text.
static FRENCH: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../i18n/fr.json")).expect("bundled translations")
});
pub fn tr(english: &'static str) -> &'static str {
    if language() == "fr" {
        FRENCH.get(english).copied().unwrap_or(english)
    } else {
        english
    }
}

pub fn normalize(text: &str) -> String {
    text.to_lowercase()
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect()
}

#[derive(Deserialize)]
pub struct Lexicon {
    pub prefix: Vec<String>,
    pub object: Vec<String>,
    // Negates the verb it follows, as in "arrête pas".
    pub negation: Vec<String>,
    // Negates the verb that comes next, as in "do not stop".
    pub preverb: Vec<String>,
    pub deferral: Vec<String>,
    pub wait: Vec<String>,
    pub retraction: Vec<String>,
    pub stop: Vec<String>,
    pub simple: Vec<String>,
    pub activity: Vec<String>,
    pub sequence: Vec<String>,
    pub redirect: Vec<String>,
    pub delete: Vec<String>,
    // "Delete" and "this message" make a command too.
    pub delete_verb: Vec<String>,
    pub determiner: Vec<String>,
    pub thing: Vec<String>,
    pub send: Vec<String>,
    pub pay: Vec<String>,
    pub publish: Vec<String>,
}

// A user may speak one language while the active application displays another.
pub fn lexicons() -> &'static [Lexicon] {
    static ALL: LazyLock<[Lexicon; 2]> = LazyLock::new(|| {
        [
            include_str!("../i18n/en.controls.json"),
            include_str!("../i18n/fr.controls.json"),
        ]
        .map(|raw| serde_json::from_str(&normalize(raw)).expect("bundled control vocabulary"))
    });
    &*ALL
}

#[test]
fn every_native_consequence_forces_review_in_both_languages() {
    use crate::confirmation::Observed;
    for locale in lexicons() {
        for label in &locale.delete {
            assert_eq!(Observed::from_label(label), Some(Observed::Delete));
        }
        for label in &locale.send {
            assert_eq!(Observed::from_label(label), Some(Observed::Send));
        }
        for label in &locale.pay {
            assert_eq!(Observed::from_label(label), Some(Observed::Pay), "{label}");
        }
        for label in &locale.publish {
            assert_eq!(Observed::from_label(label), Some(Observed::Publish));
        }
    }
    assert!(!FRENCH["Confirm deletion"].is_empty());
}
