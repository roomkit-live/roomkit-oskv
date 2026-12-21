//! Map native control labels to product approval policy.
#[cfg(not(target_os = "macos"))]
use super::preview as inspect;
use crate::confirmation::Observed;
#[cfg(target_os = "macos")]
pub use inspect::{
    application_exited, close_owner, focused_pid, has_modal_dialog, menu_bar_item, panel_hit,
    quit_menu_item, sheet_button,
};
#[cfg(target_os = "macos")]
use roomkit_tools_computer_use::desktop::inspect;

pub fn button_effect(point: (u32, u32)) -> Option<Observed> {
    inspect::button_labels(point)?
        .iter()
        .find_map(|s| Observed::from_label(s))
}

pub fn focused_effect() -> Option<Observed> {
    inspect::focused_labels()?
        .iter()
        .find_map(|s| Observed::from_label(s))
}
