//! Map native control labels to product approval policy.
use super::DESKTOP;
use crate::confirmation::Observed;
use roomkit_tools_foreground::{ForegroundBackend, Labels};

fn effect(Labels { names, answered }: &Labels) -> Option<Observed> {
    names
        .iter()
        .find_map(|s| Observed::from_label(s))
        .or((!answered).then_some(Observed::Unread))
}

pub fn button_effect(point: (u32, u32)) -> Option<Observed> {
    effect(&DESKTOP.labels_at(point))
}

pub fn focused_effect() -> Option<Observed> {
    effect(&DESKTOP.focused_labels())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_application_that_stays_silent_leaves_a_control_unread() {
        let effect = |names: &[&str], answered| {
            let names = names.iter().map(|s| (*s).to_owned()).collect();
            effect(&Labels { names, answered })
        };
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
