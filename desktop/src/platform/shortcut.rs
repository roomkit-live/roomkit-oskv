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
        // On macOS too, this fails if another application holds the chord.
        manager.register(key).ok()?;
        Some(Self { key, manager })
    }
}
impl Drop for Binding {
    fn drop(&mut self) {
        let _ = self.manager.unregister(self.key);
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
