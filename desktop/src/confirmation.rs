//! Consequences belong to a single proposed input. Nothing in the model
//! response, a transcript, or a previous turn can provide the user's consent.
use crate::{
    action::{Action, ActionExt, STALE, Screen, Window},
    config::Result,
    i18n::{Lexicon, lexicons, normalize, tr},
    platform,
};
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Normal,
    Delete,
    Discard,
    SendMessage,
    SendEmail,
}

pub struct Confirmation {
    effect: Effect,
    pub target: String,
}

impl Confirmation {
    pub fn parse(effect: Effect, target: &str) -> Result<Option<Self>> {
        const BAD: &str = "Invalid approval target. Gesture cancelled.";
        if effect == Effect::Normal {
            return if target.is_empty() {
                Ok(None)
            } else {
                Err(BAD)
            };
        }
        if target.trim().is_empty()
            || target.chars().count() > 120
            || target.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(BAD);
        }
        Ok(Some(Self {
            effect,
            target: target.trim().to_owned(),
        }))
    }

    fn label(&self) -> String {
        let verb = match self.effect {
            Effect::Delete => tr("Delete ·"),
            Effect::Discard => tr("Close without saving ·"),
            Effect::SendMessage => tr("Send a message to"),
            Effect::SendEmail => tr("Send an email to"),
            Effect::Normal => unreachable!(),
        };
        format!("{verb} {}", self.target)
    }

    fn conflicts(&self, observed: Option<Observed>) -> bool {
        use Observed::{Delete, Pay, Publish, Send};
        match self.effect {
            Effect::Delete | Effect::Discard => matches!(observed, Some(Send | Pay | Publish)),
            // Some applications publish a message.
            _ => matches!(observed, Some(Delete | Pay)),
        }
    }
}

/// Only the person types a password.
pub const SECURE: &str = "This field hides what is typed, like a password. Fill it in yourself, then ask me to continue.";

/// A secret never goes where it could be read.
pub const SHOWN: &str = "This field does not hide what is typed. No secret was filled in.";

// Independent backstop for a control the model misclassified. Read only
// the control at the proposed pixel, never search for another destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    Delete,
    Send,
    /// The planner must not buy anything. If it tries, the person decides.
    Pay,
    Publish,
    Shortcut,
    /// The keyboard is in a field that hides what is typed. No approval can send
    /// a text there.
    Secure,
    /// The keyboard is not in such a field. No approval can fill in a secret
    /// there.
    Shown,
    /// The application did not name the control in time. It could be any of
    /// the above, so nothing is sent without approval.
    Unread,
}

// Only the native sheet that was actually clicked can provide this evidence.
// Track visibility across focus changes. A disappearance is not proof of a
// filesystem operation or an acknowledgement from a remote service.
pub struct SheetWatch {
    sheet: u32,
    document: Option<u32>,
    previous: Option<SheetResult>,
    extended: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetResult {
    WindowGone,
    SheetGone,
    StillVisible,
    Unsettled,
}

impl SheetResult {
    pub fn event(self) -> &'static str {
        match self {
            Self::WindowGone => "approval.window_gone",
            Self::SheetGone => "approval.sheet_gone",
            Self::StillVisible => "approval.still_visible",
            Self::Unsettled => "approval.unsettled",
        }
    }
}

impl SheetWatch {
    pub fn new(screen: &Screen, sheet: Window) -> Self {
        // Only attribute a second disappearance to the document when
        // exactly one other window of this app was behind the sheet.
        let mut candidates = screen.windows.iter().filter(|w| {
            w.owner == sheet.owner
                && w.id != sheet.id
                && w.left < sheet.right
                && sheet.left < w.right
                && w.top < sheet.bottom
                && sheet.top < w.bottom
        });
        let document = candidates
            .next()
            .map(|w| w.id)
            .filter(|_| candidates.next().is_none());
        Self {
            sheet: sheet.id,
            document,
            previous: None,
            extended: false,
        }
    }

    pub fn observe(&mut self, screen: &Screen, expired: bool) -> Option<SheetResult> {
        use SheetResult::*;
        let visible = |id| screen.contains(id) || screen.panels.iter().any(|w| w.id == id);
        let state = if visible(self.sheet) {
            StillVisible
        } else if self.document.is_some_and(|id| !visible(id)) {
            WindowGone
        } else {
            SheetGone
        };
        // The sheet can slide away several frames before the document.
        // Require two consecutive frames, including at the deadline.
        let stable = self.previous.replace(state) == Some(state);
        if stable
            && (expired || state == WindowGone || (state == SheetGone && self.document.is_none()))
        {
            Some(state)
        } else if expired && std::mem::replace(&mut self.extended, true) {
            // A transition on the deadline frame gets one more frame.
            Some(Unsettled)
        } else {
            None
        }
    }
}

impl Observed {
    pub fn from_label(label: &str) -> Option<Self> {
        // Match complete commands. "Delete…" and "Delete the last digit"
        // have different consequences even though they share a verb.
        let label = command(label);
        let any =
            |found: fn(&Lexicon, &String) -> bool| lexicons().iter().any(|l| found(l, &label));
        if any(|l, label| l.delete.contains(label) || deletes_thing(l, label)) {
            Some(Self::Delete)
        } else if any(|l, label| l.send.contains(label)) {
            Some(Self::Send)
        } else if any(|l, label| l.pay.contains(label)) {
            Some(Self::Pay)
        } else if any(|l, label| l.publish.contains(label)) {
            Some(Self::Publish)
        } else {
            None
        }
    }

    /// Fails if the control no longer matches what was cleared for dispatch.
    pub fn still_cleared(cleared: Option<Self>, action: &Action) -> Result<()> {
        Self::covers(cleared, Self::settle(action))
    }

    /// Like `still_cleared`, without waiting for a busy application. False if it
    /// did not answer.
    pub fn recheck(cleared: Option<Self>, action: &Action) -> Result<bool> {
        let now = Self::detect(action);
        let silent = now == Some(Self::Unread) && cleared != now;
        if !silent {
            Self::covers(cleared, now)?;
        }
        Ok(!silent)
    }

    // Approving an unread control also covers one that turns out to have no
    // consequential name. It never covers a button that says “Delete”, nor a
    // password field.
    fn covers(cleared: Option<Self>, now: Option<Self>) -> Result<()> {
        match now {
            Some(Self::Secure) => Err(SECURE),
            Some(Self::Shown) => Err(SHOWN),
            None if cleared == Some(Self::Unread) => Ok(()),
            _ if now == cleared => Ok(()),
            _ => Err(STALE),
        }
    }

    /// Ask again while the application is busy, typically just after a click.
    pub fn settle(action: &Action) -> Option<Self> {
        Self::settle_named(action).0
    }

    /// Like `settle`, with the name of the control under a click.
    pub fn settle_named(action: &Action) -> (Option<Self>, Option<String>) {
        const PATIENCE: Duration = Duration::from_millis(250);
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (observed, name) = Self::detect_named(action);
            if observed != Some(Self::Unread) {
                return (observed, name);
            }
            if Instant::now() >= deadline {
                timing!("OSKV control · not identified kind={}", action.kind());
                return (observed, name);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn detect(action: &Action) -> Option<Self> {
        Self::detect_named(action).0
    }

    fn detect_named(action: &Action) -> (Option<Self>, Option<String>) {
        match action {
            Action::Click { x, y } | Action::DoubleClick { x, y } | Action::LongPress { x, y } => {
                platform::control((*x, *y))
            }
            // The button goes down on the first point and up on the last one.
            Action::Draw { points, .. } => {
                let mut ends = [points.last(), points.first()]
                    .into_iter()
                    .flatten()
                    .map(|point| platform::control(*point));
                let end = ends.next().unwrap_or_default();
                if end.0.is_some() {
                    end
                } else {
                    ends.next().unwrap_or(end)
                }
            }
            _ => (Self::detect_key(action), None),
        }
    }

    fn detect_key(action: &Action) -> Option<Self> {
        match action {
            Action::Press { key } => {
                let key = key.to_ascii_lowercase();
                let cmd = key.split('+').any(|k| k == "cmd");
                match key.rsplit('+').next()? {
                    "backspace" if cmd => Some(Self::Delete),
                    "backspace" => platform::erased(),
                    "return" if cmd => Some(Self::Shortcut),
                    "d" if cmd && key.contains("shift+") => Some(Self::Shortcut),
                    "v" if cmd => platform::focused_text(false),
                    "return" => platform::focused_effect(),
                    "space" if cmd => platform::focused_effect(),
                    "space" => platform::focused_text(true),
                    // One character, as if it was typed.
                    main if !cmd && main.len() == 1 => platform::focused_text(false),
                    _ => None,
                }
            }
            // A space activates a button that has the keyboard.
            Action::Type { text } => platform::focused_text(text.contains(' ')),
            Action::Fill { .. } => platform::focused_secret(),
            _ => None,
        }
    }
}

// Marks that change nothing for the eye, such as those around the shortcut in
// the name of a web button.
fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// The words of a command, without what an application adds to them: a
/// shortcut, a count or an amount.
fn command(label: &str) -> String {
    let label: String = label.chars().filter(|c| !invisible(*c)).collect();
    // A menu can put the shortcut after a tab.
    let label = label.trim().split('\t').next().unwrap_or_default();
    let label = normalize(label).replace('’', "'");
    let label = match label.rsplit_once('(') {
        Some((words, _)) if label.ends_with(')') && !words.trim().is_empty() => words,
        _ => &label,
    };
    let mut words: Vec<_> = label.split_whitespace().filter(|w| !amount(w)).collect();
    while words.last().is_some_and(|w| shortcut(w)) {
        words.pop();
    }
    let words = words.join(" ");
    words.trim_end_matches(['.', '…', '?', '!', ' ']).to_owned()
}

fn amount(word: &str) -> bool {
    const CURRENCIES: [&str; 7] = ["usd", "cad", "ca", "eur", "gbp", "aud", "chf"];
    word.contains(['$', '€', '£', '¥'])
        || CURRENCIES.contains(&word)
        || word.contains(|c: char| c.is_ascii_digit())
            && word
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '\''))
}

fn shortcut(word: &str) -> bool {
    word.contains(['⌘', '⌥', '⇧', '⌃', '⌫', '⌦', '⏎', '↩', '↵'])
        || ["ctrl+", "cmd+", "alt+", "shift+"]
            .iter()
            .any(|key| word.starts_with(key))
}

// "Delete 3 messages" or "Remove this account", but not "Delete the last digit".
fn deletes_thing(l: &Lexicon, label: &str) -> bool {
    let after = |text: &str, starts: &[String]| {
        starts.iter().find_map(|start| {
            let rest = text.strip_prefix(start.as_str())?;
            let rest = if start.ends_with('\'') {
                rest
            } else {
                rest.strip_prefix(' ')?
            };
            Some(rest.to_owned())
        })
    };
    after(label, &l.delete_verb).is_some_and(|object| {
        let thing = after(&object, &l.determiner).unwrap_or(object);
        l.thing.contains(&thing)
    })
}

/// A name that an application or a page chose, short and on one line, so that it
/// cannot pass for something else.
pub fn legible(name: &str, most: usize) -> Option<String> {
    let plain = |c: char| match c {
        '"' | '“' | '”' | '«' | '»' => '\'',
        c if c.is_control() || invisible(c) => ' ',
        c => c,
    };
    let name: String = name.chars().map(plain).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = name.chars().take(most).collect();
    if short.len() < name.len() {
        short.push('…');
    }
    (!short.is_empty()).then_some(short)
}

/// Where a gesture goes, as the desktop names it.
#[derive(Default)]
pub struct Place {
    pub control: Option<String>,
    pub application: Option<String>,
}

/// What an approval prompt says.
#[derive(Debug, PartialEq, Eq)]
pub struct Review {
    // What OSKV is about to do, never in the words of the model.
    gesture: String,
    // What it leads to, according to the model or to the name of the control.
    consequence: Option<String>,
}

impl Review {
    pub fn of(gesture: String) -> Self {
        Self {
            gesture,
            consequence: None,
        }
    }

    /// The same prompt for a drawing of several strokes.
    pub fn for_strokes(mut self, count: usize) -> Self {
        if count > 1 {
            self.gesture += &format!(" · {count} {}", tr("strokes"));
        }
        self
    }

    /// The gesture comes first: a long target must not push it out of sight.
    pub fn text(&self) -> String {
        match &self.consequence {
            Some(consequence) => format!("{}\n{consequence}", self.gesture),
            None => self.gesture.clone(),
        }
    }

    /// What the model hears of it. It does not include the name of the control,
    /// which any page can choose.
    pub fn approved(&self) -> &str {
        self.consequence.as_ref().unwrap_or(&self.gesture)
    }
}

fn describe(action: &Action, place: Place, unread: bool) -> String {
    const NAME: usize = 40;
    // A line break in a text to type must not look like the next line.
    let mut text = action
        .description()
        .replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ↵ ");
    if let Some(name) = place.control.and_then(|name| legible(&name, NAME)) {
        text += &format!(" {} “{name}”", tr("on"));
    }
    if let Some(name) = place.application.and_then(|name| legible(&name, NAME)) {
        text += &format!(" {} {name}", tr("in"));
    }
    if unread {
        text += &format!(" · {}", tr("Unidentified control"));
    }
    text
}

/// What the person must approve before this gesture, if anything. `place` is
/// only read for a gesture that needs it.
pub fn review(
    action: &Action,
    all: bool,
    requested: Option<&Confirmation>,
    observed: Option<Observed>,
    place: impl FnOnce() -> Place,
) -> Result<Option<Review>> {
    let seen = match observed {
        Some(Observed::Secure) => return Err(SECURE),
        Some(Observed::Shown) => return Err(SHOWN),
        Some(Observed::Delete) => Some(tr("Confirm deletion")),
        Some(Observed::Send) => Some(tr("Confirm sending")),
        Some(Observed::Pay) => Some(tr("Confirm payment")),
        Some(Observed::Publish) => Some(tr("Confirm publication")),
        Some(Observed::Shortcut | Observed::Unread) | None => None,
    };
    if requested.is_some_and(|request| request.conflicts(observed)) {
        return Err("The visible command conflicts with the request. Gesture cancelled.");
    }
    if !all && requested.is_none() && observed.is_none() {
        return Ok(None);
    }
    Ok(Some(Review {
        gesture: describe(action, place(), observed == Some(Observed::Unread)),
        consequence: requested
            .map(Confirmation::label)
            .or(seen.map(str::to_owned)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review_label(
        action: &Action,
        all: bool,
        requested: Option<&Confirmation>,
        observed: Option<Observed>,
    ) -> Result<Option<String>> {
        let review = review(action, all, requested, observed, Place::default)?;
        Ok(review.map(|review| review.text()))
    }

    fn sheet_fixture() -> (Window, Window, Screen) {
        let document = Window {
            owner: 1,
            id: 12,
            left: 0,
            top: 0,
            right: 200,
            bottom: 150,
        };
        let sheet = Window {
            id: 16,
            left: 20,
            top: 10,
            right: 150,
            bottom: 90,
            ..document
        };
        let screen = Screen {
            display: None,
            keyboard_owner: None,
            surfaces: crate::action::Surfaces::Listed,
            windows: vec![sheet, document],
            background: vec![],
            panels: vec![],
            pixels: image::RgbImage::new(200, 150),
        };
        (sheet, document, screen)
    }

    #[test]
    fn follow_the_document_through_the_sheet_animation() {
        let (sheet, document, mut screen) = sheet_fixture();
        let mut watch = SheetWatch::new(&screen, sheet);
        assert_eq!(watch.observe(&screen, false), None);
        screen.windows = vec![document];
        for _ in 0..2 {
            assert_eq!(watch.observe(&screen, false), None);
        }
        screen.windows.clear();
        assert_eq!(watch.observe(&screen, false), None);
        assert_eq!(watch.observe(&screen, false), Some(SheetResult::WindowGone));
    }

    #[test]
    fn a_window_disappearing_at_the_deadline_gets_one_more_frame() {
        let (sheet, document, mut screen) = sheet_fixture();
        let mut watch = SheetWatch::new(&screen, sheet);
        screen.windows = vec![document];
        assert_eq!(watch.observe(&screen, false), None);
        screen.windows.clear();
        assert_eq!(watch.observe(&screen, true), None);
        assert_eq!(watch.observe(&screen, true), Some(SheetResult::WindowGone));

        let (sheet, _, mut screen) = sheet_fixture();
        let mut watch = SheetWatch::new(&screen, sheet);
        assert_eq!(watch.observe(&screen, false), None);
        screen.windows.clear();
        assert_eq!(watch.observe(&screen, true), None);
        screen.windows.push(sheet);
        assert_eq!(watch.observe(&screen, true), Some(SheetResult::Unsettled));
    }

    #[test]
    fn hidden_or_moving_windows_do_not_prove_a_close() {
        let (sheet, document, mut screen) = sheet_fixture();
        let mut watch = SheetWatch::new(&screen, sheet);
        screen.background = vec![document];
        screen.windows.clear();
        screen.panels.push(sheet);
        assert_eq!(watch.observe(&screen, false), None);
        assert_eq!(
            watch.observe(&screen, true),
            Some(SheetResult::StillVisible)
        );
        screen.panels.clear();
        assert_eq!(watch.observe(&screen, true), None);
        assert_eq!(watch.observe(&screen, true), Some(SheetResult::SheetGone));
    }

    #[test]
    fn ambiguous_parent_never_produces_a_document_receipt() {
        let (sheet, document, mut screen) = sheet_fixture();
        screen.windows.push(Window { id: 14, ..document });
        let mut watch = SheetWatch::new(&screen, sheet);
        screen.windows.clear();
        assert_eq!(watch.observe(&screen, false), None);
        assert_eq!(watch.observe(&screen, false), Some(SheetResult::SheetGone));
    }

    #[test]
    fn native_controls_force_review_even_in_automatic_mode() {
        let click = Action::Click { x: 1, y: 2 };
        assert_eq!(review_label(&click, false, None, None).unwrap(), None);
        let stroke = Action::Draw {
            points: vec![(1, 2), (5, 5)],
            curved: true,
        };
        let prompt = |count| {
            let review = review(&stroke, true, None, None, Place::default).unwrap();
            review.unwrap().for_strokes(count).text()
        };
        assert_eq!(prompt(1), stroke.description());
        let whole = format!("{} · 8 {}", stroke.description(), tr("strokes"));
        assert_eq!(prompt(8), whole);
        assert_eq!(
            review_label(&click, true, None, None).unwrap(),
            Some(click.description())
        );
        for (label, effect) in [
            ("Delete…", Observed::Delete),
            ("Empty…", Observed::Delete),
            ("Empty...", Observed::Delete),
            ("Empty Bin", Observed::Delete),
            ("  DISCARD CHANGES... ", Observed::Delete),
            ("Clear History", Observed::Delete),
            ("Don’t Save", Observed::Delete),
            ("Do not save", Observed::Delete),
            ("Send message", Observed::Send),
            ("Send", Observed::Send),
            ("Delete", Observed::Delete),
            ("Move to Bin", Observed::Delete),
            ("Erase…", Observed::Delete),
            ("Yes, delete", Observed::Delete),
            ("Delete chat", Observed::Delete),
            ("Delete 3 items", Observed::Delete),
            ("Delete all 12 messages?", Observed::Delete),
            ("Remove this account", Observed::Delete),
            ("Supprimer l’élément", Observed::Delete),
            ("Effacer les 4 photos", Observed::Delete),
            ("Delete ⌫", Observed::Delete),
            ("Delete\tDel", Observed::Delete),
            ("Send (Ctrl+Enter)", Observed::Send),
            ("Send \u{202a}(⌘Enter)\u{202c}", Observed::Send),
            ("Envoyer \u{202a}(Ctrl-Entrée)\u{202c}", Observed::Send),
            ("Send ⌘⏎", Observed::Send),
            ("Pay now", Observed::Pay),
            ("Pay $12.99", Observed::Pay),
            ("Payer 1 012,99 $ CA", Observed::Pay),
            ("Place your order", Observed::Pay),
            ("Commander", Observed::Pay),
            ("Buy now with 1-Click", Observed::Pay),
            ("Publish", Observed::Publish),
            ("Post", Observed::Publish),
            ("Publier", Observed::Publish),
        ] {
            let detected = Observed::from_label(label);
            assert_eq!(detected, Some(effect), "{label}");
            assert!(
                review_label(&click, false, None, detected)
                    .unwrap()
                    .is_some()
            );
        }
        for other in [
            "Clear",
            "Clear (or press Escape)",
            "Empty the search field",
            "Delete the last digit or operation entered (long press to delete all)",
            "Send feedback settings",
            "Sender",
            "Do not send",
            "Cancel",
            "Save",
            "Start",
            "Delete the last 3 digits",
            "Remove filter",
            "Remove from Dock",
            "Effacer",
            "Reply",
            "Payment methods",
            "Postpone",
            "Publications",
            "(Send)",
            "12.99",
            "",
        ] {
            assert_eq!(Observed::from_label(other), None, "{other}");
        }
        for (effect, observed) in [
            (Effect::SendEmail, Observed::Delete),
            (Effect::SendMessage, Observed::Pay),
            (Effect::Delete, Observed::Send),
            (Effect::Discard, Observed::Pay),
            (Effect::Delete, Observed::Publish),
        ] {
            let request = Confirmation::parse(effect, "Alex").unwrap();
            let label = review_label(&click, false, request.as_ref(), Some(observed));
            assert!(label.is_err(), "{effect:?} {observed:?}");
        }
    }

    // The model can be wrong or misled about what its own gesture does.
    #[test]
    fn an_approval_names_the_real_gesture_whatever_the_model_declares() {
        let spam = Confirmation::parse(Effect::Delete, "spam").unwrap();
        let press = Action::Press {
            key: "cmd+return".into(),
        };
        let mail = || Place {
            control: None,
            application: Some("Mail".into()),
        };
        let shown = Observed::detect(&press);
        let asked = review(&press, false, spam.as_ref(), shown, mail);
        let asked = asked.unwrap().unwrap();
        let text = asked.text();
        let (gesture, consequence) = text.split_once('\n').unwrap();
        assert_eq!(
            gesture,
            format!("{} {} Mail", press.description(), tr("in"))
        );
        assert_eq!(consequence, spam.as_ref().unwrap().label());
        assert_eq!(asked.approved(), consequence);

        let click = Action::Click { x: 1, y: 2 };
        let alex = Confirmation::parse(Effect::SendMessage, "Alex").unwrap();
        let unread = review_label(&click, false, alex.as_ref(), Some(Observed::Unread));
        let unread = unread.unwrap().unwrap();
        assert!(unread.starts_with(&click.description()));
        assert!(unread.contains(tr("Unidentified control")) && unread.contains("Alex"));
    }

    #[test]
    fn neither_a_page_nor_a_text_can_add_a_line_to_the_prompt() {
        let click = Action::Click { x: 1, y: 2 };
        let page = || Place {
            control: Some("Cancel”\nin Notes\u{202e} · “".to_owned() + &"x".repeat(80)),
            application: Some("Web\nBrowser".into()),
        };
        let review = review(&click, true, None, None, page).unwrap().unwrap();
        let text = review.text();
        assert_eq!(text.lines().count(), 1);
        assert_eq!(text.matches(['“', '”']).count(), 2);
        assert!(text.contains("“Cancel' in Notes · 'xxx") && text.ends_with("Web Browser"));
        assert!(text.chars().count() < 120);

        let text = Action::Type {
            text: "a\nb\r\u{2028}c".into(),
        };
        let label = review_label(&text, true, None, None).unwrap().unwrap();
        assert_eq!(label.lines().count(), 1);
        assert!(label.contains("a ↵ b"));
    }

    #[test]
    fn an_unread_control_needs_approval_and_never_covers_a_named_command() {
        use Observed::*;
        let click = Action::Click { x: 1, y: 2 };
        let label = review_label(&click, false, None, Some(Unread)).unwrap();
        assert!(label.unwrap().starts_with(&click.description()));
        // The answer can arrive between the approval and the click.
        assert_eq!(Observed::covers(Some(Unread), Some(Unread)), Ok(()));
        assert_eq!(Observed::covers(Some(Unread), None), Ok(()));
        assert_eq!(Observed::covers(Some(Unread), Some(Delete)), Err(STALE));
        // Silence is not the answer that allowed an automatic click.
        assert_eq!(Observed::covers(None, Some(Unread)), Err(STALE));
        assert_eq!(Observed::covers(Some(Delete), Some(Unread)), Err(STALE));
        assert_eq!(Observed::covers(Some(Delete), None), Err(STALE));
    }

    #[test]
    fn no_approval_fills_in_a_secret_where_it_could_be_read() {
        use Observed::*;
        let fill = Action::Fill {
            secret: "secret://portal/password".into(),
        };
        for all in [true, false] {
            assert_eq!(review_label(&fill, all, None, Some(Shown)), Err(SHOWN));
        }
        assert_eq!(Observed::covers(None, None), Ok(()));
        // The keyboard can leave the field after the approval.
        assert_eq!(Observed::covers(None, Some(Shown)), Err(SHOWN));
        assert_eq!(Observed::covers(None, Some(Unread)), Err(STALE));
    }

    #[test]
    fn no_approval_sends_a_text_to_a_password_field() {
        use Observed::*;
        let text = Action::Type { text: "x".into() };
        let request = Confirmation::parse(Effect::SendMessage, "Alex").unwrap();
        for all in [true, false] {
            for request in [None, request.as_ref()] {
                let label = review_label(&text, all, request, Some(Secure));
                assert_eq!(label, Err(SECURE));
            }
        }
        // The keyboard can reach the field after the approval.
        for cleared in [None, Some(Unread), Some(Send), Some(Secure)] {
            assert_eq!(Observed::covers(cleared, Some(Secure)), Err(SECURE));
        }
    }

    #[test]
    fn consequential_shortcuts_require_review_but_navigation_stays_automatic() {
        let key = |k: &str| Action::Press { key: k.into() };
        for k in [
            "cmd+backspace",
            "alt+cmd+backspace",
            "Cmd+Return",
            "shift+cmd+d",
        ] {
            let press = key(k);
            assert!(
                review_label(&press, false, None, Observed::detect(&press))
                    .unwrap()
                    .is_some()
            );
        }
        for k in ["cmd+w", "cmd+t", "cmd+l", "tab", "left"] {
            assert!(Observed::detect(&key(k)).is_none());
        }
    }
}
