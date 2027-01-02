//! The desktop as OSKV uses it. `roomkit-tools-foreground` captures, inspects
//! and controls it on each system. This module gives it OSKV's name, labels
//! and log, and turns its errors into messages for the user.
use crate::{
    action::{Action, DisplayArea, STALE, Screen, Window},
    cause::note,
    config::{Profile, Result},
    confirmation::{Observed, SHOWN},
};
use eframe::egui::{Rect, pos2, vec2};
use roomkit_tools_foreground::{
    Capability, Error, Filling, ForegroundBackend, Host, LocalForeground, Log, Permit,
    raw_window_handle::HasWindowHandle,
};
use roomkit_tools_secrets::SecretValue;
use std::{cell::Cell, path::PathBuf, sync::LazyLock, time::Duration};

mod by_hand;
mod labels;
mod own_window;
mod shortcut;
#[cfg(all(test, target_os = "linux"))]
mod tests;

pub use by_hand::{pressed_since, typed_within};
pub use labels::{control, erased, focused_effect, focused_secret, focused_text};
pub use own_window::OwnWindow;
#[cfg(target_os = "macos")]
pub use own_window::panel;
pub use shortcut::{Binding, VoiceKey, shortcut_matches};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use tests::bar_window;

pub const DESKTOP_CONTROL: bool = roomkit_tools_foreground::SUPPORTED;

/// Whether OSKV can work on another screen than the main one.
pub const FOLLOWS_WINDOW: bool = cfg!(target_os = "windows");

pub const INTERRUPTED: &str = "Gesture interrupted by desktop activity.";

// Shared by the overlay, live predictions and regular dispatch. A fresh
// screen and the input checks are still required even if this time elapsed.
pub const AIM_TIME: Duration = Duration::from_millis(120);

static DESKTOP: LazyLock<LocalForeground> =
    LazyLock::new(|| LocalForeground::new(host()).expect("desktop runtime"));

fn host() -> Host {
    Host {
        name: "OSKV",
        reviewed: |label| Observed::from_label(label).is_some(),
        grant: saved_grant(),
        log: |line| match line {
            Log::Trace(line) => timing!("OSKV {line}"),
            Log::Failure { step, cause } => note(step, cause),
        },
    }
}

/// Lets the Linux portal share the same screen again without a dialog.
fn saved_grant() -> Option<PathBuf> {
    Some(Profile::directory().ok()?.join("desktop.restore"))
}

/// What the user can do about a failure. Its technical cause is in the log.
pub const NO_CAPTURE: &str = "Cannot capture the screen. Check Screen Recording permission.";

fn message(error: Error) -> &'static str {
    const MAC: bool = cfg!(target_os = "macos");
    match error {
        Error::Unsupported => "Desktop control is unavailable on this system.",
        Error::SharingUnavailable => {
            "Desktop sharing is unavailable. Check the Linux desktop portal."
        }
        Error::AccessDenied if MAC => "Allow OSKV to control the Mac in Accessibility settings.",
        Error::AccessDenied => "Allow screen sharing, keyboard and pointer access to continue.",
        Error::AccessTimeout => "Desktop sharing timed out.",
        Error::HostWindow => "Desktop control requires a local X11 or XWayland bar.",
        Error::Capture if MAC => NO_CAPTURE,
        Error::Capture => crate::frames::FAILED,
        Error::Keyboard => {
            "Keyboard input interrupted. Release any held keys and check the active field."
        }
        Error::PointerMoved => "Pointer movement interrupted.",
        Error::LocalInput => "Local input is active. Gesture stopped.",
        Error::Interrupted => INTERRUPTED,
        Error::Elevated => "This window runs as administrator. OSKV cannot control it.",
        Error::TextLayout => "This text cannot be typed with the active keyboard layout.",
        Error::ShortcutLayout => "This shortcut is not available with the active keyboard layout.",
        Error::Refused | Error::Unidentified => STALE,
        Error::NotHidden => SHOWN,
        // The driver can add errors. All of them stop the gesture.
        _ => "Input interrupted. Check desktop access.",
    }
}

/// The input driver, named in the debug log.
pub fn driver() -> &'static str {
    DESKTOP.driver()
}

/// The platform named in local telemetry: no version, host or user detail.
pub fn telemetry_name() -> &'static str {
    DESKTOP.platform()
}

/// Whether the screen can be read, and whether input can be sent.
pub fn access() -> (bool, bool) {
    let access = DESKTOP.access();
    (access.screen, access.input)
}

/// Whether the system is still asking the user, or restoring an earlier grant.
pub fn access_pending() -> bool {
    DESKTOP.access().pending
}

/// What to do in the dialog that shares the screen on Linux.
#[cfg(target_os = "linux")]
pub fn access_hint() -> &'static str {
    let access = DESKTOP.access();
    match access.failure {
        _ if access.pending => "Confirm sharing in the system dialog.",
        Some(error) => message(error),
        None => "Turn on Allow Remote Interaction before sharing the screen.",
    }
}

pub fn request(screen: bool) {
    DESKTOP.request_access(if screen {
        Capability::Screen
    } else {
        Capability::Input
    });
}

/// Use the access granted in an earlier run, without a dialog.
pub fn resume() {
    DESKTOP.resume_access();
}

/// Tell the desktop which window is OSKV's. The bar opens without taking the
/// keyboard, so the first click needs no handoff.
pub fn register(window: &impl HasWindowHandle, bar: bool) {
    if let Ok(window) = window.window_handle() {
        DESKTOP.attach_window(window.as_raw(), bar);
    }
}

/// Leave the keyboard to the application while the user clicks on the bar.
pub fn voice_panel(enabled: bool) {
    DESKTOP.set_passive(enabled);
}

/// Ask the window manager for the keyboard. False if eframe has to do it.
pub fn take_focus() -> bool {
    DESKTOP.take_keyboard()
}

/// None if eframe knows whether OSKV has the keyboard.
pub fn has_keyboard() -> Option<bool> {
    DESKTOP.has_keyboard()
}

/// Whether Tab is physically down, even if OSKV did not see it go down.
pub fn tab_held() -> bool {
    DESKTOP.tab_held()
}

pub fn front() -> Option<i32> {
    DESKTOP.foreground()
}

/// The name of the application in front, for the journal of an agent.
pub fn application_name(pid: i32) -> Option<String> {
    DESKTOP.application_name(pid)
}

pub fn focused_pid() -> Option<i32> {
    DESKTOP.keyboard_owner()
}

pub fn restore(target: Option<i32>) {
    DESKTOP.restore(target);
}

pub fn restore_desktop() -> bool {
    DESKTOP.restore_desktop()
}

pub fn application_exited(pid: i32) -> bool {
    DESKTOP.exited(pid)
}

pub fn has_modal_dialog(pid: i32) -> bool {
    DESKTOP.has_modal_dialog(pid)
}

pub fn system_item(point: (u32, u32)) -> Option<u64> {
    DESKTOP.system_item(point)
}

pub fn panel_hit(point: (u32, u32)) -> Option<(i32, Option<u64>)> {
    DESKTOP.panel_hit(point)
}

pub fn close_owner(point: (u32, u32)) -> Option<i32> {
    DESKTOP.close_owner(point)
}

pub fn sheet_button(point: (u32, u32), windows: &[Window]) -> Option<(Window, u64)> {
    DESKTOP.sheet_button(point, windows)
}

pub fn quit_menu_item(pid: i32, point: (u32, u32)) -> bool {
    DESKTOP.quit_menu_item(pid, point)
}

pub fn reduce_motion() -> bool {
    DESKTOP.reduced_motion()
}

/// Bounds of the controlled monitor on the desktop that holds OSKV's windows,
/// and the size of one screenshot pixel there. None for the main monitor.
pub fn shared_display() -> Option<(Rect, f32)> {
    let area = DESKTOP.display()?;
    let size = vec2(area.width as f32, area.height as f32);
    let origin = pos2(area.left as f32, area.top as f32);
    Some((Rect::from_min_size(origin, size), area.scale as f32))
}

/// Work on the screen of the active window, or only on the main one.
pub fn follow_window(follow: bool) {
    DESKTOP.follow_foreground(follow);
}

/// Whether the display of an image is still the controlled one.
pub fn still_controls(display: Option<DisplayArea>) -> bool {
    display.is_none() || display == DESKTOP.display()
}

/// Construct the reader on the frame thread and keep it there. On Windows it
/// hides OSKV from captures until the request ends.
pub fn capture_source() -> impl FnMut(i32) -> Result<Screen> {
    let mut reader = DESKTOP.reader();
    move |pid| reader.capture(pid).map(Screen::from).map_err(message)
}

/// The real pointer on its way to a target.
pub struct Travel(Box<dyn roomkit_tools_foreground::Travel>);

impl Travel {
    pub fn to(point: (u32, u32)) -> Self {
        Self(DESKTOP.travel(point))
    }

    /// Move for one frame. True when the gesture can begin.
    pub fn advance(&mut self) -> Result<bool> {
        self.0.advance().map_err(message)
    }
}

/// A long press or a text on its way.
pub struct Ongoing(Box<dyn roomkit_tools_foreground::Ongoing>);

impl Ongoing {
    /// True when it is complete. `ready` tells whether the next part of a text
    /// can be sent now.
    pub fn poll(&mut self, ready: impl Fn() -> Result<bool>) -> Result<bool> {
        let refusal = Cell::new(None);
        let permit = |_| match ready() {
            Ok(true) => Permit::Send,
            Ok(false) => Permit::Wait,
            Err(reason) => {
                refusal.set(Some(reason));
                Permit::Stop
            }
        };
        self.0
            .poll(&permit)
            .map_err(|error| explain(error, refusal.get()))
    }
}

/// Start an input. `check` tells whether the target is still the right one.
pub fn send(action: &Action, pid: i32, check: impl Fn() -> Result<()>) -> Result<Option<Ongoing>> {
    checked(check, |still_target| {
        DESKTOP.begin(action, pid, still_target)
    })
}

/// Type a secret, only while the keyboard is in a field that hides it.
pub fn fill(
    secret: &SecretValue,
    pid: i32,
    check: impl Fn() -> Result<()>,
) -> Result<Option<Ongoing>> {
    checked(check, |still_target| {
        let filling = Filling::begin(&*DESKTOP, secret.expose(), pid, still_target)?;
        Ok(Some(Box::new(filling)))
    })
}

type Started = Option<Box<dyn roomkit_tools_foreground::Ongoing>>;

fn checked(
    check: impl Fn() -> Result<()>,
    begin: impl FnOnce(&dyn Fn() -> bool) -> roomkit_tools_foreground::Result<Started>,
) -> Result<Option<Ongoing>> {
    let refusal = Cell::new(None);
    let still_target = || {
        refusal.set(check().err());
        refusal.get().is_none()
    };
    begin(&still_target)
        .map(|input| input.map(Ongoing))
        .map_err(|error| explain(error, refusal.get()))
}

// OSKV's own check has the more useful reason.
fn explain(error: Error, refusal: Option<&'static str>) -> &'static str {
    match (error, refusal) {
        (Error::Refused, Some(reason)) => reason,
        _ => message(error),
    }
}

#[cfg(target_os = "linux")]
pub fn local_x11() -> bool {
    std::env::var("DISPLAY").is_ok_and(|display| display.starts_with(':'))
}

#[cfg(target_os = "linux")]
pub fn configure_window_backend(builder: &mut eframe::EventLoopBuilder<eframe::UserEvent>) {
    use winit::platform::x11::EventLoopBuilderExtX11;

    // Native Wayland ignores both outer position and window level. Prefer a
    // local X display for the UI without changing the desktop under control.
    if local_x11() {
        builder.with_x11();
    }
}

/// Leave the keyboard to the application in front when an agent opens the bar.
/// macOS would activate OSKV after its first command has started, and that
/// command would then find no application to look at.
#[cfg(target_os = "macos")]
pub fn open_in_background(builder: &mut eframe::EventLoopBuilder<eframe::UserEvent>) {
    use winit::platform::macos::EventLoopBuilderExtMacOS;

    builder.with_activate_ignoring_other_apps(false);
}

pub fn shortcuts_require_focus() -> bool {
    wayland()
        || cfg!(target_os = "linux")
            && std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland")
}

/// Wayland lets no application capture a window of another.
pub fn wayland() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
}
