//! Map native control labels to product approval policy.
#[cfg(target_os = "linux")]
use super::linux as inspect;
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
use super::preview as inspect;
#[cfg(target_os = "windows")]
use super::windows as inspect;
use crate::confirmation::Observed;
#[cfg(target_os = "macos")]
pub use inspect::{
    application_exited, close_owner, focused_pid, has_modal_dialog, menu_bar_item, panel_hit,
    quit_menu_item, sheet_button,
};
#[cfg(target_os = "macos")]
use roomkit_tools_computer_use::desktop::inspect;

/// The accessible names found at a proposed control.
pub(super) struct Labels {
    pub names: Vec<String>,
    /// False if an application was asked and did not finish answering.
    pub answered: bool,
}

impl From<Option<Vec<String>>> for Labels {
    fn from(names: Option<Vec<String>>) -> Self {
        Self {
            names: names.unwrap_or_default(),
            answered: true,
        }
    }
}

// Each platform answers with labels or with an optional list of names.
fn effect(labels: impl Into<Labels>) -> Option<Observed> {
    let Labels { names, answered } = labels.into();
    names
        .iter()
        .find_map(|s| Observed::from_label(s))
        .or((!answered).then_some(Observed::Unread))
}

pub fn button_effect(point: (u32, u32)) -> Option<Observed> {
    effect(inspect::button_labels(point))
}

pub fn focused_effect() -> Option<Observed> {
    effect(inspect::focused_labels())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_application_that_stays_silent_leaves_a_control_unread() {
        let labels = |names: &[&str], answered| Labels {
            names: names.iter().map(|s| (*s).to_owned()).collect(),
            answered,
        };
        assert_eq!(effect(labels(&[], true)), None);
        assert_eq!(effect(None), None);
        assert_eq!(effect(labels(&["Toolbar", "Save"], true)), None);
        // The container was named in time, but not the button inside it.
        assert_eq!(effect(labels(&["Toolbar"], false)), Some(Observed::Unread));
        for answered in [true, false] {
            assert_eq!(
                effect(labels(&["Toolbar", "Delete"], answered)),
                Some(Observed::Delete)
            );
        }
    }
}
