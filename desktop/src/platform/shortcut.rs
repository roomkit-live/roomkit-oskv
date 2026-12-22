//! Keep one event handler alive while swapping global shortcuts.
use global_hotkey::{
    GlobalHotKeyManager,
    hotkey::{Code, HotKey},
};
use std::rc::Rc;

pub fn shortcut_matches(key: &str, shortcut: HotKey) -> bool {
    // RoomKit's primary shortcut modifier is Control on Linux and Windows.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let key = key.to_ascii_lowercase().replace("cmd+", "control+");
    key.parse::<HotKey>().ok() == Some(shortcut)
}

// Moving focus to a native Wayland application during a shortcut can
// prevent XWayland from seeing key-up. Wait for release before starting
// voice there. Stopping always acts on the first key-down.
#[derive(Default)]
pub enum VoiceKey {
    #[default]
    Idle,
    Pending,
    Handled,
}

impl VoiceKey {
    pub fn trigger(&mut self, down: bool, defer: bool) -> bool {
        if !down {
            return matches!(std::mem::take(self), Self::Pending) && defer;
        }
        if !matches!(self, Self::Idle) {
            return false;
        }
        *self = if defer { Self::Pending } else { Self::Handled };
        !defer
    }
}

pub struct Binding {
    pub key: HotKey,
    manager: Rc<GlobalHotKeyManager>,
    #[cfg(target_os = "macos")]
    _registration: mac::Registration,
}

impl Binding {
    // Use a fresh ID for each registration. A queued release from an old
    // prompt must never be delivered to a new one using the same key.
    pub fn temporary(code: Code, current: Option<&Self>) -> Option<Self> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0x8000_0000);
        let mut key = HotKey::new(None, code);
        key.id = NEXT.fetch_add(1, Ordering::Relaxed);
        Self::register(key, current)
    }

    pub fn held(code: Code) -> bool {
        #[cfg(target_os = "macos")]
        {
            use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
            mac::scan_code(code).is_some_and(|key| {
                CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, key as u16)
            })
        }
        #[cfg(target_os = "linux")]
        {
            const TAB: u32 = 0xff09;
            code == Code::Tab && super::key_held(TAB) == Some(true)
        }
        #[cfg(target_os = "windows")]
        {
            const TAB: u16 = 0x09;
            code == Code::Tab && super::key_held(TAB)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let _ = code;
            false
        }
    }

    pub fn register(key: HotKey, current: Option<&Self>) -> Option<Self> {
        // The Linux implementation uses X11 even when the window runs on Wayland.
        #[cfg(target_os = "linux")]
        if std::env::var_os("DISPLAY").is_none_or(|d| d.is_empty()) {
            return None;
        }
        let manager = match current {
            Some(old) => old.manager.clone(),
            None => Rc::new(GlobalHotKeyManager::new().ok()?),
        };
        // global-hotkey installs the Carbon press/release handler, but
        // its default macOS registration silently shares occupied chords.
        #[cfg(target_os = "macos")]
        let registration = mac::Registration::exclusive(key)?;
        #[cfg(not(target_os = "macos"))]
        manager.register(key).ok()?;
        Some(Self {
            key,
            manager,
            #[cfg(target_os = "macos")]
            _registration: registration,
        })
    }
}
#[cfg(not(target_os = "macos"))]
impl Drop for Binding {
    fn drop(&mut self) {
        let _ = self.manager.unregister(self.key);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use global_hotkey::hotkey::Modifiers;
    use std::ffi::c_void;

    #[repr(C)]
    struct HotKeyId {
        signature: u32,
        id: u32,
    }
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn RegisterEventHotKey(
            key: u32,
            modifiers: u32,
            id: HotKeyId,
            target: *mut c_void,
            flags: u32,
            out: *mut *mut c_void,
        ) -> i32;
        fn UnregisterEventHotKey(handle: *mut c_void) -> i32;
    }

    // HIToolbox/Events.h virtual keys in A-Z, 0-9 and F1-F12 order.
    pub(super) fn scan_code(key: Code) -> Option<u32> {
        let name = key.to_string();
        match name.as_bytes() {
            b"Tab" => Some(48),
            b"Space" => Some(49),
            b"Escape" => Some(53),
            [b'K', b'e', b'y', letter @ b'A'..=b'Z'] => Some(
                [
                    0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9,
                    13, 7, 16, 6,
                ][usize::from(letter - b'A')],
            ),
            [b'D', b'i', b'g', b'i', b't', digit @ b'0'..=b'9'] => {
                Some([29, 18, 19, 20, 21, 23, 22, 26, 28, 25][usize::from(digit - b'0')])
            }
            _ => {
                let n = name.strip_prefix('F')?.parse::<usize>().ok()?;
                [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111]
                    .get(n.checked_sub(1)?)
                    .copied()
            }
        }
    }

    pub(super) struct Registration(*mut c_void);
    impl Registration {
        pub(super) fn exclusive(key: HotKey) -> Option<Self> {
            let code = scan_code(key.key)?;
            let mut flags = 0;
            for (flag, bit) in [
                (Modifiers::SUPER, 8),
                (Modifiers::SHIFT, 9),
                (Modifiers::ALT, 11),
                (Modifiers::CONTROL, 12),
            ] {
                if key.mods.contains(flag) {
                    flags |= 1 << bit;
                }
            }
            let id = HotKeyId {
                signature: u32::from_be_bytes(*b"OSKV"),
                id: key.id(),
            };
            let mut handle = std::ptr::null_mut();
            // UI thread only. kEventHotKeyExclusive fails if another
            // application has already registered this combination.
            let status = unsafe {
                RegisterEventHotKey(code, flags, id, GetApplicationEventTarget(), 1, &mut handle)
            };
            if status != 0 || handle.is_null() {
                return None;
            }
            Some(Self(handle))
        }
    }
    impl Drop for Registration {
        fn drop(&mut self) {
            // The handle is returned only on success and has a single owner.
            unsafe {
                UnregisterEventHotKey(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::VoiceKey;

    #[test]
    fn voice_start_waits_for_release_when_focus_will_move() {
        let mut key = VoiceKey::default();
        for _ in 0..2 {
            assert!(!key.trigger(true, true));
            assert!(!key.trigger(true, true));
            assert!(key.trigger(false, true));
            assert!(!key.trigger(false, true));

            // Stopping must not start a new call on repeat or release.
            assert!(key.trigger(true, false));
            assert!(!key.trigger(true, true));
            assert!(!key.trigger(false, true));
        }
    }

    #[test]
    fn leaving_the_bar_cancels_a_pending_voice_start() {
        let mut key = VoiceKey::default();
        assert!(!key.trigger(true, true));
        assert!(!key.trigger(false, false));
        assert!(key.trigger(true, false));
        assert!(!key.trigger(false, false));
    }
}
