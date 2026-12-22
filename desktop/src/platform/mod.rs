pub const DESKTOP_CONTROL: bool = cfg!(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "windows"
));

pub const INTERRUPTED: &str = "Gesture interrupted by desktop activity.";

// macOS types a whole text in one call.
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod typing;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use linux::bar_window;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "windows")]
mod windows;
// `self::` keeps the module distinct from the `windows` crate.
#[cfg(target_os = "windows")]
pub use self::windows::*;

/// The platform named in local telemetry: no version, host or user detail.
#[cfg(target_os = "linux")]
pub fn telemetry_name() -> &'static str {
    if linux::gnome() {
        "linux-gnome"
    } else {
        "linux"
    }
}
#[cfg(not(target_os = "linux"))]
pub fn telemetry_name() -> &'static str {
    std::env::consts::OS
}

#[cfg(target_os = "linux")]
pub fn local_x11() -> bool {
    std::env::var("DISPLAY").is_ok_and(|display| display.starts_with(':'))
}

#[cfg(target_os = "linux")]
pub fn configure_window_backend(builder: &mut eframe::EventLoopBuilder<eframe::UserEvent>) {
    use winit::platform::x11::EventLoopBuilderExtX11;

    // Native Wayland ignores both outer position and window level. Prefer a
    // local X display for the UI without changing the desktop seen by Cua.
    if local_x11() {
        builder.with_x11();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod preview {
    use crate::config::Result;

    const UNAVAILABLE: &str = "Desktop control is unavailable on this system.";

    pub struct Ongoing;
    impl Ongoing {
        pub fn poll(&mut self, _: impl Fn(bool) -> Result<bool>) -> Result<bool> {
            Err(UNAVAILABLE)
        }
    }
    pub struct Travel;
    impl Travel {
        pub fn advance(_: &mut Option<Self>, _: (u32, u32)) -> Result<bool> {
            Err(UNAVAILABLE)
        }
    }
    pub fn send(
        _: &crate::action::Action,
        _: i32,
        check: impl Fn() -> Result<()>,
    ) -> Result<Option<Ongoing>> {
        check().and(Err(UNAVAILABLE))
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
    pub fn capture(_: i32) -> Result<crate::action::Screen> {
        Err(UNAVAILABLE)
    }
    pub(super) fn button_labels(_: (u32, u32)) -> Option<Vec<String>> {
        None
    }
    pub(super) fn focused_labels() -> Option<Vec<String>> {
        None
    }
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub use preview::*;

#[cfg(target_os = "macos")]
pub fn reduce_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(target_os = "linux")]
pub fn reduce_motion() -> bool {
    // Query the session preference once. Missing schemas or tools use the
    // default cadence, including on minimal X11 desktops.
    static REDUCED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
            .is_ok_and(|output| output.status.success() && output.stdout.trim_ascii() == b"false")
    });
    *REDUCED
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn reduce_motion() -> bool {
    true
}

// Shared by the overlay, live predictions and regular dispatch. A fresh
// screen and the input checks are still required even if this time elapsed.
pub const AIM_TIME: std::time::Duration = std::time::Duration::from_millis(120);

mod hit_test;
pub use hit_test::{button_effect, focused_effect};

#[cfg(target_os = "macos")]
pub use hit_test::{
    application_exited, close_owner, focused_pid, has_modal_dialog, menu_bar_item as system_item,
    quit_menu_item, sheet_button,
};
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn system_item(_: (u32, u32)) -> Option<u64> {
    None
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn focused_pid() -> Option<i32> {
    None
}
/// Ask the window manager for the keyboard. False if eframe has to do it.
#[cfg(not(target_os = "linux"))]
pub fn take_focus() -> bool {
    false
}
/// None if eframe knows whether OSKV has the keyboard.
#[cfg(not(target_os = "linux"))]
pub fn has_keyboard() -> Option<bool> {
    None
}
/// Bounds of the controlled monitor on the desktop that holds OSKV's windows,
/// and the size of one screenshot pixel there. None for the main monitor.
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn shared_display() -> Option<(eframe::egui::Rect, f32)> {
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
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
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
pub fn shortcuts_require_focus() -> bool {
    cfg!(target_os = "linux")
        && (std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland"))
}

mod shortcut;
pub use shortcut::{Binding, VoiceKey, shortcut_matches};

#[cfg(target_os = "macos")]
pub use hit_test::panel_hit;
#[cfg(not(target_os = "macos"))]
pub fn panel_hit(_: (u32, u32)) -> Option<(i32, Option<u64>)> {
    None
}

/// Construct the reader on the frame thread. PipeWire callbacks and their
/// event loop must stay on that thread for the duration of the request. On
/// Windows the reader hides OSKV from captures until the request ends.
pub fn capture_source() -> impl FnMut(i32) -> crate::config::Result<crate::action::Screen> {
    #[cfg(target_os = "linux")]
    {
        let mut reader = linux::Capture::default();
        move |pid| reader.capture(pid)
    }
    #[cfg(target_os = "windows")]
    {
        let mut reader = self::windows::Capture::default();
        move |pid| reader.capture(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        capture
    }
}
