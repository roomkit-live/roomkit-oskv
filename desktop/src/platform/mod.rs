/// Only the native macOS backend supports the complete capture and input loop.
pub const DESKTOP_CONTROL: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "linux")]
pub fn configure_window_backend(builder: &mut eframe::EventLoopBuilder<eframe::UserEvent>) {
    use winit::platform::x11::EventLoopBuilderExtX11;

    // Native Wayland ignores both outer position and window level. Prefer a
    // local X display for the UI without changing the desktop seen by Cua.
    if std::env::var("DISPLAY").is_ok_and(|display| display.starts_with(':')) {
        builder.with_x11();
    }
}

// The shell and vault are portable. Do not dispatch on an unverified
// backend until capture, focus restoration and DPI mapping are tested.
#[cfg(not(target_os = "macos"))]
mod preview {
    pub struct PointerHold;
    impl PointerHold {
        pub fn poll(&mut self) -> Result<bool, ()> {
            Err(())
        }
    }
    pub struct Travel;
    impl Travel {
        pub fn advance(_: &mut Option<Self>, _: (u32, u32)) -> crate::config::Result<bool> {
            Err("Desktop control is unavailable on this system.")
        }
    }
    pub fn access() -> (bool, bool) {
        (false, false)
    }
    pub fn request(_: bool) {}
    pub fn front() -> Option<i32> {
        None
    }
    pub fn restore(_: Option<i32>) {}
    pub fn restore_desktop() -> bool {
        false
    }
    pub fn capture(_: i32) -> crate::config::Result<crate::action::Screen> {
        Err("Desktop control is unavailable on this system.")
    }
    pub(super) fn button_labels(_: (u32, u32)) -> Option<Vec<String>> {
        None
    }
    pub(super) fn focused_labels() -> Option<Vec<String>> {
        None
    }
}
#[cfg(not(target_os = "macos"))]
pub use preview::*;

#[cfg(target_os = "macos")]
mod cursor;
#[cfg(target_os = "macos")]
pub use cursor::{Cursor, reduce_motion};

// Shared by the overlay, live predictions and regular dispatch. A fresh
// screen and the input checks are still required even if this time elapsed.
pub const AIM_TIME: std::time::Duration = std::time::Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PointerPhase {
    Idle,
    Listening,
    Working,
    Approaching,
    Reviewing,
}

#[cfg(not(target_os = "macos"))]
pub fn reduce_motion() -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
pub struct Cursor;
#[cfg(not(target_os = "macos"))]
impl Cursor {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn aim(&mut self, _: (u32, u32), _: &'static str) {}
    pub fn mouse_point(&self) -> (u32, u32) {
        (0, 0)
    }
    pub fn pulse(&mut self, _: &'static str) {}
    pub fn caption_bounds(&self) -> Option<(f32, f32, f32, f32)> {
        None
    }
    pub fn tick(&mut self, _: PointerPhase, _: &crate::caption::Caption) {}
}

mod hit_test;
pub use hit_test::{button_effect, focused_effect};

#[cfg(target_os = "macos")]
pub use hit_test::{
    application_exited, close_owner, focused_pid, has_modal_dialog, menu_bar_item, quit_menu_item,
    sheet_button,
};
#[cfg(not(target_os = "macos"))]
pub fn menu_bar_item(_: (u32, u32)) -> Option<u64> {
    None
}
#[cfg(not(target_os = "macos"))]
pub fn focused_pid() -> Option<i32> {
    None
}
#[cfg(not(target_os = "macos"))]
pub fn sheet_button(
    _: (u32, u32),
    _: &[crate::action::Window],
) -> Option<(crate::action::Window, u64)> {
    None
}
#[cfg(not(target_os = "macos"))]
pub fn quit_menu_item(_: i32, _: (u32, u32)) -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn application_exited(_: i32) -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn has_modal_dialog(_: i32) -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn close_owner(_: (u32, u32)) -> Option<i32> {
    None
}
mod shortcut;
pub use shortcut::Binding;

#[cfg(target_os = "macos")]
pub use hit_test::panel_hit;
#[cfg(not(target_os = "macos"))]
pub fn panel_hit(_: (u32, u32)) -> Option<(i32, Option<u64>)> {
    None
}
