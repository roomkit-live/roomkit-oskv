//! OSKV's window among the desktops of a Mac. An application in full screen has
//! one of its own, where the window of another application never shows.
use super::HasWindowHandle;

#[cfg(target_os = "macos")]
pub use mac::{OwnWindow, panel};

#[cfg(target_os = "macos")]
mod mac {
    use super::HasWindowHandle;
    use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
    use objc2_app_kit::{
        NSBackingStoreType, NSColor, NSPanel, NSView, NSWindow, NSWindowCollectionBehavior,
        NSWindowOcclusionState, NSWindowOrderingMode, NSWindowStyleMask,
    };
    use objc2_foundation::{NSRect, NSSize};
    use roomkit_tools_foreground::raw_window_handle::RawWindowHandle;

    pub struct OwnWindow {
        window: Retained<NSWindow>,
        carrier: Option<Retained<NSPanel>>,
    }

    impl OwnWindow {
        /// None where the system leaves OSKV's window in front of the person.
        pub fn of(window: &impl HasWindowHandle) -> Option<Self> {
            let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            // SAFETY: the handle borrows a live view, and only the main thread
            // can have it.
            let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
            Some(Self {
                window: view.window()?,
                carrier: None,
            })
        }

        /// Whether to come to the desktop where the person is, or to stay on its
        /// own. It never takes the keyboard.
        pub fn follow(&mut self, follow: bool) {
            if !follow {
                if let Some(carrier) = self.carrier.take() {
                    carrier.removeChildWindow(&self.window);
                    carrier.orderOut(None);
                }
            } else if self.carrier.is_none() && !self.window.isOnActiveSpace() {
                let carrier = panel(
                    self.window.mtm(),
                    NSRect::new(self.window.frame().origin, NSSize::new(1., 1.)),
                );
                carrier.setLevel(self.window.level());
                carrier.orderFrontRegardless();
                // SAFETY: `follow` separates them before either one closes, and
                // neither is the parent of the other yet.
                unsafe {
                    carrier.addChildWindow_ordered(&self.window, NSWindowOrderingMode::Above);
                }
                self.window.orderFrontRegardless();
                self.carrier = Some(carrier);
            }
        }

        /// Whether a part of the window can be seen now. False on another
        /// desktop, under other windows and behind the lock screen.
        pub fn visible(&self) -> bool {
            self.window
                .occlusionState()
                .contains(NSWindowOcclusionState::Visible)
        }
    }

    /// A transparent window that lets clicks through and shows on every desktop.
    /// Only a panel that never activates its application can join the desktop of
    /// another one in full screen, and the windows attached to it follow.
    pub fn panel(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSPanel> {
        // SAFETY: own the window via Retained. Closing does not release it.
        let panel = unsafe {
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            panel.setReleasedWhenClosed(false);
            panel
        };
        // OSKV is almost never the active application.
        panel.setHidesOnDeactivate(false);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setIgnoresMouseEvents(true);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel
    }
}

/// Never made: OSKV's window is always in front of the person.
#[cfg(not(target_os = "macos"))]
pub enum OwnWindow {}

#[cfg(not(target_os = "macos"))]
impl OwnWindow {
    /// None where the system leaves OSKV's window in front of the person.
    pub fn of(_window: &impl HasWindowHandle) -> Option<Self> {
        None
    }

    pub fn follow(&mut self, _follow: bool) {
        match *self {}
    }

    pub fn visible(&self) -> bool {
        match *self {}
    }
}
