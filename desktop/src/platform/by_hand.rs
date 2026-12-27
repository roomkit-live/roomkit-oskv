//! Whether a person acted, to tell a switch of application by hand from a
//! program that opens by itself, and an answer from a text being typed.
use std::time::{Duration, Instant};

/// Whether a key or a button went down since `at`, which must not be before the
/// last input of OSKV: its own events count too. The pointer alone does not.
/// True where the system does not tell.
#[cfg(not(target_os = "macos"))]
pub fn pressed_since(_at: Instant) -> bool {
    true
}

#[cfg(target_os = "macos")]
pub fn pressed_since(at: Instant) -> bool {
    mac::since_last_press() < at.elapsed()
}

/// Whether a key went down in the last moments, in any application. False where
/// the system does not tell.
#[cfg(not(target_os = "macos"))]
pub fn typed_within(_time: Duration) -> bool {
    false
}

#[cfg(target_os = "macos")]
pub fn typed_within(time: Duration) -> bool {
    mac::since_last_key() < time
}

#[cfg(target_os = "macos")]
mod mac {
    use std::time::Duration;

    // kCGEventSourceStateCombinedSessionState. The state of the hardware misses
    // a person who controls this Mac from another computer.
    const SESSION: i32 = 0;
    const KEY: u32 = 10;
    // The left, right and other buttons of CGEventType, and a key.
    const PRESSES: [u32; 4] = [1, 3, 25, KEY];

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    }

    pub(super) fn since_last_press() -> Duration {
        since_last(&PRESSES)
    }

    pub(super) fn since_last_key() -> Duration {
        since_last(&[KEY])
    }

    fn since_last(events: &[u32]) -> Duration {
        let seconds = events
            .iter()
            // SAFETY: both arguments are constants of the framework, and the
            // function only reads a counter.
            .map(|event| unsafe { CGEventSourceSecondsSinceLastEventType(SESSION, *event) })
            .fold(f64::MAX, f64::min);
        Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
    }
}
