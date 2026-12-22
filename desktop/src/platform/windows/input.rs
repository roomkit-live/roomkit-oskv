//! Supervised foreground input through SendInput.
//!
//! Like the macOS driver, every gesture stops when local input is active:
//! a held modifier, Escape or mouse button, or a pointer moved by hand.
//! Windows silently drops input to an elevated window (UIPI), so the writer
//! refuses those windows instead of reporting a gesture that never arrived.
use super::{
    display::{self, Monitor},
    focus, inspect,
};
use crate::{
    action::{Action, STALE},
    cause::report,
    config::Result,
    platform::INTERRUPTED,
};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, POINT},
    Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY, TokenIntegrityLevel,
    },
    System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
            KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
            KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN,
            MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
            MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DOWN,
            VK_ESCAPE, VK_LBUTTON, VK_LEFT, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RETURN,
            VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VK_XBUTTON1, VK_XBUTTON2,
            VkKeyScanExW,
        },
        WindowsAndMessaging::{
            GetCursorPos, GetWindowThreadProcessId, SPI_GETWHEELSCROLLLINES,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetCursorPos, SystemParametersInfoW, WHEEL_DELTA,
            WindowFromPoint,
        },
    },
};

const FAILED: &str = "Input interrupted. Check desktop access.";
const LOCAL: &str = "Local input is active. Gesture stopped.";
const ELEVATED: &str = "This window runs as administrator. OSKV cannot control it.";
const LAYOUT: &str = "This shortcut is not available with the active keyboard layout.";
const TRAVEL: Duration = Duration::from_millis(120);
const HOLD: Duration = Duration::from_millis(650);

pub(super) fn down(key: u16) -> bool {
    // SAFETY: GetAsyncKeyState accepts any virtual-key code.
    let state = unsafe { GetAsyncKeyState(i32::from(key)) };
    state < 0
}

fn modifiers_or_escape() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_ESCAPE]
        .into_iter()
        .any(|k| down(k.0))
}

// The left button is tracked separately while a long press holds it.
fn other_buttons() -> bool {
    [VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
        .into_iter()
        .any(|k| down(k.0))
}

fn idle() -> Result<()> {
    if modifiers_or_escape() || other_buttons() || down(VK_LBUTTON.0) {
        return Err(LOCAL);
    }
    Ok(())
}

fn pointer() -> Result<POINT> {
    let mut point = POINT::default();
    // SAFETY: the pointer refers to a local POINT during the call.
    unsafe { GetCursorPos(&raw mut point) }
        .map_err(|error| report("input · GetCursorPos", error.code(), FAILED))?;
    Ok(point)
}

fn near(a: POINT, b: POINT, tolerance: f64) -> bool {
    f64::from(a.x - b.x).hypot(f64::from(a.y - b.y)) <= tolerance
}

fn place(point: POINT) -> Result<()> {
    // SAFETY: SetCursorPos takes physical coordinates by value.
    unsafe { SetCursorPos(point.x, point.y) }
        .map_err(|error| report("input · SetCursorPos", error.code(), FAILED))
}

fn monitor() -> Result<Monitor> {
    display::primary().ok_or_else(|| report("input", "no primary monitor", FAILED))
}

fn send_inputs(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: every INPUT is fully initialized and the slice outlives the call.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    inspect::forget();
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        let cause = format_args!("{sent} of {} events accepted", inputs.len());
        Err(report("input · SendInput", cause, FAILED))
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: data as u32,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn key(key: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if extended(key) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(key),
                // SAFETY: MapVirtualKeyW only converts the code.
                wScan: unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn unicode(unit: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: unit,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

// The arrows share scan codes with the numeric keypad.
fn extended(key: u16) -> bool {
    [VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN]
        .iter()
        .any(|k| k.0 == key)
}

/// Virtual keys for a RoomKit shortcut. Its primary modifier is Control on
/// Windows. `layout` resolves a character to a key without modifiers.
fn keys(shortcut: &str, layout: impl Fn(char) -> Option<u16>) -> Result<Vec<u16>> {
    let (modifiers, main) =
        roomkit_tools_cua::gestures::parse_shortcut(shortcut).map_err(|_| FAILED)?;
    modifiers
        .iter()
        .chain([&main])
        .map(|name| {
            Ok(match name.as_str() {
                "cmd" => VK_CONTROL.0,
                "shift" => VK_SHIFT.0,
                "alt" => VK_MENU.0,
                "return" => VK_RETURN.0,
                "escape" => VK_ESCAPE.0,
                "tab" => VK_TAB.0,
                "backspace" => VK_BACK.0,
                "space" => VK_SPACE.0,
                "left" => VK_LEFT.0,
                "up" => VK_UP.0,
                "right" => VK_RIGHT.0,
                "down" => VK_DOWN.0,
                // Letter and digit virtual keys do not depend on the layout.
                single => match single.as_bytes() {
                    [c] if c.is_ascii_alphanumeric() => u16::from(c.to_ascii_uppercase()),
                    [c] => layout(char::from(*c)).ok_or(LAYOUT)?,
                    _ => return Err(FAILED),
                },
            })
        })
        .collect()
}

// A key on the foreground window's layout that needs no modifier.
fn layout_key(c: char) -> Option<u16> {
    let window = focus::foreground()?;
    // SAFETY: both calls accept any value and only read the layout.
    let scanned = unsafe {
        let thread = GetWindowThreadProcessId(window, None);
        VkKeyScanExW(u16::try_from(u32::from(c)).ok()?, GetKeyboardLayout(thread))
    };
    let [code, shift] = scanned.to_le_bytes();
    (scanned != -1 && shift == 0).then_some(u16::from(code))
}

fn chord(keys: &[u16]) -> Vec<INPUT> {
    let downs = keys.iter().map(|&k| key(k, false));
    let ups = keys.iter().rev().map(|&k| key(k, true));
    downs.chain(ups).collect()
}

fn text(chunk: &str) -> Vec<INPUT> {
    chunk
        .encode_utf16()
        .flat_map(|unit| [unicode(unit, false), unicode(unit, true)])
        .collect()
}

// Wheel notches for the requested lines, at the user's lines per notch.
fn wheel(lines: i32, per_notch: u32) -> i32 {
    let per_notch = match per_notch {
        0 | u32::MAX => 3,
        n => n.min(100) as i32,
    };
    let delta = lines.saturating_mul(WHEEL_DELTA as i32) / per_notch;
    // Positive lines scroll down, which is a negative wheel rotation.
    -if delta == 0 { lines.signum() } else { delta }
}

fn wheel_lines() -> u32 {
    let mut lines = 3u32;
    // SAFETY: SPI_GETWHEELSCROLLLINES writes one u32 to the pointer.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&raw mut lines).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    lines
}

// Windows integrity levels, as the last sub-authority of the label SID.
fn integrity(process: HANDLE) -> Option<u32> {
    // SAFETY: the token handle is closed below. The buffer is sized by the
    // first call and holds a TOKEN_MANDATORY_LABEL with its trailing SID.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &raw mut token).ok()?;
        let mut size = 0;
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &raw mut size);
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let read = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            size,
            &raw mut size,
        );
        let _ = CloseHandle(token);
        read.ok()?;
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let sid = label.Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        Some(*GetSidSubAuthority(sid, u32::from(count.checked_sub(1)?)))
    }
}

// Refuse a window with a higher integrity level, or one that cannot be read.
fn controllable(window: HWND) -> Result<()> {
    let process = focus::process(window);
    // SAFETY: the process handle is closed before returning.
    let target = unsafe {
        let handle =
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).map_err(|_| ELEVATED)?;
        let level = integrity(handle);
        let _ = CloseHandle(handle);
        level
    };
    // SAFETY: the pseudo handle of the current process needs no closing.
    let own = integrity(unsafe { GetCurrentProcess() }).ok_or(FAILED)?;
    match target {
        Some(level) if level <= own => Ok(()),
        _ => Err(ELEVATED),
    }
}

/// Glide the real pointer to the target so the user sees where it acts.
pub struct Travel {
    start: POINT,
    end: POINT,
    last: POINT,
    began: Instant,
}

impl Travel {
    pub fn advance(travel: &mut Option<Self>, point: (u32, u32)) -> Result<bool> {
        if super::reduce_motion() {
            // The writer moves the pointer before the gesture.
            return Ok(true);
        }
        let monitor = monitor()?;
        let end = monitor.to_physical(point);
        let Some(route) = travel.as_mut().filter(|t| t.end == end) else {
            let start = pointer()?;
            *travel = Some(Self {
                start,
                end,
                last: start,
                began: Instant::now(),
            });
            return Ok(false);
        };
        if !near(pointer()?, route.last, monitor.tolerance()) {
            return Err("Pointer movement interrupted.");
        }
        let progress = (route.began.elapsed().as_secs_f64() / TRAVEL.as_secs_f64()).min(1.);
        let eased = 1. - (1. - progress).powi(3);
        let along = |a: i32, b: i32| a + (f64::from(b - a) * eased).round() as i32;
        let next = POINT {
            x: along(route.start.x, route.end.x),
            y: along(route.start.y, route.end.y),
        };
        place(next)?;
        route.last = next;
        Ok(progress >= 1.)
    }
}

/// A primary press held for a long press. Dropping it releases the button.
pub struct PointerHold {
    point: POINT,
    tolerance: f64,
    owner: Option<i32>,
    started: Instant,
    pressed: bool,
}

impl PointerHold {
    fn release(&mut self) -> Result<()> {
        self.pressed = false;
        send_inputs(&[mouse(MOUSEEVENTF_LEFTUP, 0)])
    }

    /// Releases after 650 ms, or early on local input or a focus change.
    pub fn poll(&mut self) -> std::result::Result<bool, ()> {
        if !self.pressed {
            return Ok(true);
        }
        let active = !modifiers_or_escape()
            && !other_buttons()
            && pointer().is_ok_and(|p| near(p, self.point, self.tolerance))
            && focus::front() == self.owner;
        if active && self.started.elapsed() < HOLD {
            return Ok(false);
        }
        self.release().map_err(|_| ())?;
        if active { Ok(true) } else { Err(()) }
    }
}

impl Drop for PointerHold {
    fn drop(&mut self) {
        if self.pressed {
            let _ = self.release();
        }
    }
}

/// Text typed in short steps, so stopping the task ends it between two keys.
pub struct Typing {
    chars: std::vec::IntoIter<char>,
    last: Instant,
    // Since when the application does not name the control of the next key.
    unanswered: Option<Instant>,
}

impl Typing {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect::<Vec<_>>().into_iter(),
            last: Instant::now(),
            unanswered: None,
        }
    }

    fn poll(
        &mut self,
        ready: impl Fn(bool) -> Result<bool>,
        mut send: impl FnMut(char) -> Result<()>,
    ) -> Result<bool> {
        // The UI draws and listens between two steps.
        const STEP: Duration = Duration::from_millis(16);
        // The last character can move the keyboard to a button. Give the
        // application some time to tell before a space activates it.
        const SETTLE: Duration = Duration::from_millis(10);
        const PATIENCE: Duration = Duration::from_secs(2);
        let start = Instant::now();
        while start.elapsed() < STEP {
            let Some(&next) = self.chars.as_slice().first() else {
                break;
            };
            // A line break can act as Enter in some applications.
            let effect = matches!(next, ' ' | '\n' | '\r');
            if effect {
                std::thread::sleep(SETTLE.saturating_sub(self.last.elapsed()));
            }
            if !ready(effect)? {
                let since = self.unanswered.get_or_insert_with(Instant::now);
                if since.elapsed() > PATIENCE {
                    return Err(STALE);
                }
                break;
            }
            self.unanswered = None;
            self.chars.next();
            send(next)?;
            self.last = Instant::now();
        }
        Ok(self.chars.as_slice().is_empty())
    }
}

/// An input that takes several steps. Dropping it leaves nothing held down.
pub enum Ongoing {
    Hold(PointerHold),
    Typing(Typing),
}

impl Ongoing {
    /// Do the next part. True when the input is complete. `ready` tells whether
    /// the next key can be sent to the target. With true, the key can activate
    /// the control that has the keyboard, which must be read first.
    pub fn poll(&mut self, ready: impl Fn(bool) -> Result<bool>) -> Result<bool> {
        match self {
            Self::Hold(hold) => hold.poll().map_err(|()| INTERRUPTED),
            Self::Typing(typing) => {
                idle()?;
                typing.poll(ready, |c| send_inputs(&text(c.encode_utf8(&mut [0; 4]))))
            }
        }
    }
}

/// Start an input. `check` tells whether the target is still the right one.
pub fn send(action: &Action, _: i32, check: impl Fn() -> Result<()>) -> Result<Option<Ongoing>> {
    let monitor = monitor()?;
    check()?;
    action.validate(monitor.size).map_err(|_| FAILED)?;
    let target = action.point().map(|point| monitor.to_physical(point));
    // The pointer acts on the window under it, even behind the foreground.
    let receiver = match target {
        // SAFETY: WindowFromPoint takes a point by value and may return null.
        Some(point) => Some(unsafe { WindowFromPoint(point) }).filter(|w| !w.is_invalid()),
        None => focus::foreground(),
    };
    controllable(receiver.ok_or(FAILED)?)?;
    idle()?;
    if let Some(target) = target {
        place(target)?;
        check()?;
        if !near(pointer()?, target, monitor.tolerance()) {
            return Err(LOCAL);
        }
    }
    match action {
        Action::Click { .. } => {
            send_inputs(&[mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_LEFTUP, 0)])?;
        }
        Action::DoubleClick { .. } => {
            let click = [mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_LEFTUP, 0)];
            send_inputs(&[click, click].concat())?;
        }
        Action::RightClick { .. } => {
            send_inputs(&[
                mouse(MOUSEEVENTF_RIGHTDOWN, 0),
                mouse(MOUSEEVENTF_RIGHTUP, 0),
            ])?;
        }
        Action::Move { .. } => {}
        Action::Scroll { lines, .. } => {
            send_inputs(&[mouse(MOUSEEVENTF_WHEEL, wheel(*lines, wheel_lines()))])?;
        }
        Action::LongPress { x, y } => {
            send_inputs(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)])?;
            return Ok(Some(Ongoing::Hold(PointerHold {
                point: monitor.to_physical((*x, *y)),
                tolerance: monitor.tolerance(),
                owner: focus::front(),
                started: Instant::now(),
                pressed: true,
            })));
        }
        Action::Press { key } => send_inputs(&chord(&keys(key, layout_key)?))?,
        Action::Type { text } => {
            return Ok(Some(Ongoing::Typing(Typing::new(text))));
        }
        Action::Observe => return Err(FAILED),
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_use_control_as_the_primary_modifier() {
        let us = |c| (c == '[').then_some(0xdb).or((c == ']').then_some(0xdd));
        assert_eq!(keys("cmd+shift+l", us).unwrap(), [0x11, 0x10, 0x4c]);
        assert_eq!(keys("alt+tab", us).unwrap(), [0x12, 0x09]);
        assert_eq!(keys("return", us).unwrap(), [0x0d]);
        assert_eq!(keys("cmd+1", us).unwrap(), [0x11, 0x31]);
        assert_eq!(keys("cmd+[", us).unwrap(), [0x11, 0xdb]);
        assert!(keys("cmd+cmd+l", us).is_err());
        // A French layout types [ with AltGr only. Never guess another key.
        assert_eq!(keys("cmd+[", |_| None), Err(LAYOUT));
    }

    #[test]
    fn chords_release_in_reverse_order_and_arrows_are_extended() {
        let sent: Vec<_> = chord(&[VK_CONTROL.0, VK_LEFT.0])
            .iter()
            // SAFETY: `chord` only builds keyboard inputs.
            .map(|i| unsafe { (i.Anonymous.ki.wVk.0, i.Anonymous.ki.dwFlags) })
            .collect();
        assert_eq!(
            sent,
            [
                (VK_CONTROL.0, KEYBD_EVENT_FLAGS(0)),
                (VK_LEFT.0, KEYEVENTF_EXTENDEDKEY),
                (VK_LEFT.0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
                (VK_CONTROL.0, KEYEVENTF_KEYUP),
            ]
        );
    }

    #[test]
    fn text_is_sent_as_utf16_units_without_the_keyboard_layout() {
        let units: Vec<_> = text("é€😀")
            .iter()
            // SAFETY: `text` only builds keyboard inputs.
            .map(|i| unsafe { (i.Anonymous.ki.wScan, i.Anonymous.ki.dwFlags) })
            .collect();
        let down = KEYEVENTF_UNICODE;
        let up = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
        assert_eq!(
            units,
            [
                (0xe9, down),
                (0xe9, up),
                (0x20ac, down),
                (0x20ac, up),
                (0xd83d, down),
                (0xd83d, up),
                (0xde00, down),
                (0xde00, up),
            ]
        );
    }

    #[test]
    fn only_a_key_that_can_activate_a_button_waits_for_its_name() {
        let effects = std::cell::RefCell::new(vec![]);
        let mut sent = String::new();
        let mut typing = Typing::new("a b\n");
        let ready = |effect| {
            effects.borrow_mut().push(effect);
            Ok(true)
        };
        let done = typing.poll(ready, |c| {
            sent.push(c);
            Ok(())
        });
        assert_eq!(done, Ok(true));
        assert_eq!(sent, "a b\n");
        assert_eq!(*effects.borrow(), [false, true, false, true]);
    }

    #[test]
    fn a_space_is_held_back_while_the_application_does_not_answer() {
        let sent = std::cell::RefCell::new(String::new());
        let send = |c| {
            sent.borrow_mut().push(c);
            Ok(())
        };
        let mut typing = Typing::new("a b");
        let unnamed = |effect: bool| Ok(!effect);
        assert_eq!(typing.poll(unnamed, send), Ok(false));
        assert_eq!(*sent.borrow(), "a", "the space waits");
        typing.unanswered = Some(Instant::now() - Duration::from_secs(3));
        assert_eq!(typing.poll(unnamed, send), Err(STALE));
        assert_eq!(*sent.borrow(), "a");
    }

    #[test]
    fn scrolling_follows_the_lines_per_notch_setting() {
        assert_eq!(wheel(3, 3), -120, "one notch down");
        assert_eq!(wheel(-3, 3), 120, "one notch up");
        assert_eq!(wheel(5, 3), -200);
        assert_eq!(wheel(1, 1), -120);
        assert_eq!(wheel(2, 0), -80, "unset falls back to three lines");
        assert_eq!(wheel(2, u32::MAX), -80, "page scrolling falls back too");
        assert_eq!(wheel(1, 100), -1, "never rounds to nothing");
    }
}
