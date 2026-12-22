//! Windows desktop control through Win32 and UI Automation.
//!
//! OSKV controls the primary monitor. Screenshots use its logical pixels,
//! like macOS points, and exclude OSKV's own windows. Window bounds, the
//! pointer and input use physical pixels and are converted at this boundary.
//! Windows asks for no permission, so consent stays in OSKV's review policy.
mod capture;
mod display;
mod focus;
mod input;
mod inspect;

pub use capture::Capture;
pub use display::shared_display;
pub use focus::{application_exited, focused_pid, front, restore, restore_desktop};
pub use input::{Ongoing, Travel, send};
pub(crate) use inspect::system_item;
pub(super) use inspect::{button_labels, focused_labels};

/// Windows grants screen capture and input to every desktop application.
pub fn access() -> (bool, bool) {
    (true, true)
}

pub fn request(_: bool) {}

/// Whether the key is physically down, for the approval prompt's Tab check.
pub fn key_held(virtual_key: u16) -> bool {
    input::down(virtual_key)
}

/// The system "Show animations in Windows" preference.
pub fn reduce_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the pointer.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && !enabled.as_bool()
}
