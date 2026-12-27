//! Map native control labels to product approval policy.
use super::DESKTOP;
use crate::confirmation::Observed;
use roomkit_tools_foreground::{ForegroundBackend, Labels};

fn effect(
    Labels {
        names, answered, ..
    }: &Labels,
) -> Option<Observed> {
    names
        .iter()
        .find_map(|s| Observed::from_label(s))
        .or((!answered).then_some(Observed::Unread))
}

// The label that decided the effect, or else the innermost one. A container can
// answer before the control inside it: that name would be a wrong one.
fn name(
    Labels {
        names, answered, ..
    }: Labels,
) -> Option<String> {
    let decisive = names.iter().position(|s| Observed::from_label(s).is_some());
    let shown = decisive.or(answered.then_some(0))?;
    names.into_iter().nth(shown)
}

/// The effect of the control at a point, and its name.
pub fn control(point: (u32, u32)) -> (Option<Observed>, Option<String>) {
    let labels = DESKTOP.labels_at(point);
    (effect(&labels), name(labels))
}

pub fn focused_effect() -> Option<Observed> {
    effect(&DESKTOP.focused_labels())
}

/// What a text meets in the control that has the keyboard. `activates` tells
/// whether it holds a space, which presses a button.
pub fn focused_text(activates: bool) -> Option<Observed> {
    written(&DESKTOP.focused_labels(), activates)
}

/// What keeps a secret out of the control that has the keyboard.
pub fn focused_secret() -> Option<Observed> {
    match DESKTOP.focused_labels() {
        Labels { secure: true, .. } => None,
        Labels { answered: true, .. } => Some(Observed::Shown),
        _ => Some(Observed::Unread),
    }
}

/// What the key that erases a character does to the control that has the
/// keyboard. None where it edits a text, or if the system does not tell.
pub fn erased() -> Option<Observed> {
    deleted(DESKTOP.focused_text(), cfg!(target_os = "macos"))
}

// In a list or on a canvas, the key deletes what is selected.
fn deleted(text: Option<bool>, told: bool) -> Option<Observed> {
    match text {
        Some(true) => None,
        Some(false) => Some(Observed::Delete),
        None => told.then_some(Observed::Unread),
    }
}

// An application that stays silent can hide a password field.
fn written(labels: &Labels, activates: bool) -> Option<Observed> {
    if labels.secure {
        return Some(Observed::Secure);
    }
    effect(labels).filter(|found| activates || *found == Observed::Unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(names: &[&str], answered: bool) -> Labels {
        Labels {
            answered,
            ..Labels::known(names.iter().map(|s| (*s).to_owned()).collect())
        }
    }

    #[test]
    fn a_text_never_goes_to_a_field_that_hides_it() {
        for activates in [true, false] {
            for answered in [true, false] {
                let field = Labels {
                    secure: true,
                    ..labels(&["Delete"], answered)
                };
                assert_eq!(written(&field, activates), Some(Observed::Secure));
            }
            assert_eq!(written(&labels(&["Name"], true), activates), None);
            let silent = written(&labels(&[], false), activates);
            assert_eq!(silent, Some(Observed::Unread));
        }
        // Only a space presses the button that has the keyboard.
        let button = labels(&["Delete"], true);
        assert_eq!(written(&button, true), Some(Observed::Delete));
        assert_eq!(written(&button, false), None);
    }

    #[test]
    fn the_key_that_erases_a_character_needs_approval_outside_a_text() {
        assert_eq!(deleted(Some(true), true), None);
        assert_eq!(deleted(Some(false), true), Some(Observed::Delete));
        // A busy application, then a system that never tells.
        assert_eq!(deleted(None, true), Some(Observed::Unread));
        assert_eq!(deleted(None, false), None);
    }

    #[test]
    fn a_control_is_named_by_its_effect_or_its_innermost_label() {
        let name = |names: &[&str], answered| name(labels(names, answered));
        assert_eq!(name(&["Save", "Toolbar"], true).as_deref(), Some("Save"));
        assert_eq!(name(&["Trash", "Delete"], true).as_deref(), Some("Delete"));
        assert_eq!(name(&["Trash", "Delete"], false).as_deref(), Some("Delete"));
        assert_eq!(name(&["Toolbar"], false), None);
        assert_eq!(name(&[], true), None);
    }

    #[test]
    fn only_an_application_that_stays_silent_leaves_a_control_unread() {
        let effect = |names: &[&str], answered| effect(&labels(names, answered));
        assert_eq!(effect(&[], true), None);
        assert_eq!(effect(&["Toolbar", "Save"], true), None);
        // The container was named in time, but not the button inside it.
        assert_eq!(effect(&["Toolbar"], false), Some(Observed::Unread));
        for answered in [true, false] {
            assert_eq!(
                effect(&["Toolbar", "Delete"], answered),
                Some(Observed::Delete)
            );
        }
    }
}
