//! Desktop access prompts and focus restoration for the app shell.
use crate::{action::Screen, config::Result};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSRunningApplication};
use objc2_core_graphics::*;
pub use roomkit_tools_computer_use::PointerHold;
use roomkit_tools_computer_use::desktop;

const CAPTURE: &str = "Cannot capture the screen. Check Screen Recording permission.";
pub fn access() -> (bool, bool) {
    (
        CGPreflightScreenCaptureAccess(),
        CGPreflightPostEventAccess(),
    )
}
pub fn request(screen: bool) {
    let (allowed, pane) = if screen {
        (CGRequestScreenCaptureAccess(), "Privacy_ScreenCapture")
    } else {
        (CGRequestPostEventAccess(), "Privacy_Accessibility")
    };
    if !allowed {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(format!(
                "x-apple.systempreferences:com.apple.preference.security?{pane}"
            ))
            .env_clear()
            .status();
    }
}
pub fn front() -> Option<i32> {
    roomkit_tools_computer_use::ForegroundInput::foreground_pid()
}
pub fn restore(pid: Option<i32>) {
    if let Some(target) =
        pid.and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
    {
        activate(&target);
    }
}

// Ask the running desktop to take focus without opening a window, launching
// another process, or guessing which background document to bring forward.
pub fn restore_desktop() -> bool {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(
        objc2_foundation::ns_string!("com.apple.finder"),
    );
    apps.count() == 1 && activate(&apps.objectAtIndex(0))
}

fn activate(target: &NSRunningApplication) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    if target.isTerminated() || front().is_some() {
        return false;
    }
    NSApplication::sharedApplication(mtm).yieldActivationToApplication(target);
    target.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty())
}
pub struct Travel(roomkit_tools_computer_use::PointerTravel);
impl Travel {
    pub fn advance(travel: &mut Option<Self>, point: (u32, u32)) -> Result<bool> {
        if super::reduce_motion() {
            return Ok(true);
        }
        let mut route = travel.take().map(|t| t.0);
        let done = roomkit_tools_computer_use::PointerTravel::advance(&mut route, point)
            .map_err(|_| "Pointer movement interrupted.")?;
        *travel = route.map(Self);
        Ok(done)
    }
}

pub fn capture(pid: i32) -> Result<Screen> {
    let frame = desktop::capture(pid).map_err(|_| CAPTURE)?;
    Ok(Screen {
        keyboard_owner: frame.keyboard_owner,
        pixels: frame.pixels,
        surfaces: crate::action::Surfaces::Listed,
        windows: frame.windows,
        background: frame.background,
        panels: frame.panels,
    })
}

#[test]
#[ignore = "reads one frame locally, no provider or input"]
fn local_display_geometry() {
    let image = capture(front().unwrap_or_default())
        .expect("Screen Recording permission")
        .pixels;
    let screen = CGDisplayBounds(CGMainDisplayID());
    assert_eq!(
        image.dimensions(),
        (screen.size.width as u32, screen.size.height as u32)
    );
    assert!(image.pixels().any(|p| p.0 != [0; 3]));
}
