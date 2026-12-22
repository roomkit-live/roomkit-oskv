use super::{current, portal::Portal};
use crate::{
    action::Action,
    cause::{logged, report},
    config::Result,
    platform::{INTERRUPTED, typing::Typing},
};
use std::collections::HashMap;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use zbus::zvariant::Value;

type Options = HashMap<&'static str, Value<'static>>;
const FAILED: &str = "Input interrupted. Check desktop access.";
const LAYOUT: &str = "This text cannot be typed with the active keyboard layout.";
const LEFT: i32 = 0x110;
const RIGHT: i32 = 0x111;

impl Portal {
    fn notify<B: serde::Serialize + zbus::zvariant::Type>(
        &self,
        method: &str,
        body: B,
    ) -> Result<()> {
        crate::runtime().block_on(async {
            tokio::time::timeout(
                Duration::from_millis(300),
                self.remote.call::<_, _, ()>(method, &body),
            )
            .await
            .map_err(logged(format_args!("input · {method}"), FAILED))?
            .map_err(logged(format_args!("input · {method}"), FAILED))
        })
    }
    pub(super) fn motion(&self, point: (u32, u32)) -> Result<()> {
        let motion = self
            .pointer
            .motion(point)
            .ok_or_else(|| report("input · pointer", "no stream size yet", FAILED))?;
        let (x, y) = motion.absolute;
        self.notify(
            "NotifyPointerMotionAbsolute",
            (&self.path, Options::new(), self.monitor.node, x, y),
        )?;
        let (dx, dy) = motion.remaining;
        if dx != 0.0 || dy != 0.0 {
            self.notify("NotifyPointerMotion", (&self.path, Options::new(), dx, dy))?;
        }
        Ok(())
    }
    fn button(&self, button: i32, down: bool) -> Result<()> {
        self.notify(
            "NotifyPointerButton",
            (&self.path, Options::new(), button, u32::from(down)),
        )
    }
    fn key(&self, keysym: i32, down: bool) -> Result<()> {
        self.notify(
            "NotifyKeyboardKeysym",
            (&self.path, Options::new(), keysym, u32::from(down)),
        )
    }
    fn chord(&self, keys: &[i32]) -> Result<()> {
        hold(keys, &|key, down| self.key(key, down))
    }
    fn click(&self, button: i32) -> Result<()> {
        hold(&[button], &|button, down| self.button(button, down))
    }
}

// Press the keys in order and release them all. A press that got no answer can
// still have happened, and a release without an answer is sent again.
fn hold(keys: &[i32], send: &impl Fn(i32, bool) -> Result<()>) -> Result<()> {
    let Some((&key, rest)) = keys.split_first() else {
        return Ok(());
    };
    let pressed = send(key, true).and_then(|()| hold(rest, send));
    let released = send(key, false).or_else(|_| send(key, false));
    pressed.and(released)
}

fn keys(shortcut: &str) -> Result<Vec<i32>> {
    let (modifiers, key) =
        roomkit_tools_cua::gestures::parse_shortcut(shortcut).map_err(|_| FAILED)?;
    modifiers
        .iter()
        .chain([&key])
        .map(|key| {
            Ok(match key.as_str() {
                "cmd" => 0xffe3, // RoomKit's primary shortcut modifier is Control on Linux.
                "shift" => 0xffe1,
                "alt" => 0xffe9,
                "return" => 0xff0d,
                "escape" => 0xff1b,
                "tab" => 0xff09,
                "backspace" => 0xff08,
                "space" => 32,
                "left" => 0xff51,
                "up" => 0xff52,
                "right" => 0xff53,
                "down" => 0xff54,
                _ if key.len() == 1 => i32::from(key.as_bytes()[0]),
                _ => return Err(FAILED),
            })
        })
        .collect()
}

fn unicode_key(c: char) -> i32 {
    xkeysym::Keysym::from_char(c).raw() as i32
}

pub struct Travel(Instant);
impl Travel {
    pub fn advance(travel: &mut Option<Self>, point: (u32, u32)) -> Result<bool> {
        if let Some(started) = travel {
            return Ok(started.0.elapsed() >= Duration::from_millis(40));
        }
        current()?.motion(point)?;
        *travel = Some(Self(Instant::now()));
        Ok(false)
    }
}

pub struct PointerHold {
    portal: Arc<Portal>,
    start: Instant,
    pressed: bool,
}
impl PointerHold {
    fn press(portal: Arc<Portal>) -> Result<Self> {
        let hold = Self {
            portal,
            start: Instant::now(),
            pressed: true,
        };
        hold.portal.button(LEFT, true)?;
        Ok(hold)
    }
    fn release(&mut self) -> Result<()> {
        self.portal.button(LEFT, false)?;
        self.pressed = false;
        Ok(())
    }
    fn poll(&mut self) -> Result<bool> {
        if self.start.elapsed() < Duration::from_millis(650) {
            return Ok(false);
        }
        self.release()?;
        Ok(true)
    }
}
impl Drop for PointerHold {
    fn drop(&mut self) {
        if self.pressed {
            let _ = self.release().or_else(|_| self.release());
        }
    }
}

/// An input that takes several steps. Dropping it leaves nothing held down.
pub enum Ongoing {
    Hold(PointerHold),
    Typing(Arc<Portal>, Typing),
}
impl Ongoing {
    /// Do the next part. True when the input is complete. `ready` tells whether
    /// the next key can be sent to the target. With true, the key can activate
    /// the control that has the keyboard, which must be read first.
    pub fn poll(&mut self, ready: impl Fn(bool) -> Result<bool>) -> Result<bool> {
        match self {
            Self::Hold(hold) => hold.poll().map_err(|_| INTERRUPTED),
            Self::Typing(portal, typing) => typing.poll(ready, |c| portal.chord(&[unicode_key(c)])),
        }
    }
}

/// Start an input. `check` tells whether the target is still the right one.
pub fn send(action: &Action, _: i32, check: impl Fn() -> Result<()>) -> Result<Option<Ongoing>> {
    let portal = current()?;
    check()?;
    action.validate(portal.monitor.size).map_err(|_| FAILED)?;
    if let Some(point) = action.point() {
        portal.motion(point)?;
        check()?;
    }
    match action {
        Action::Click { .. } | Action::RightClick { .. } | Action::DoubleClick { .. } => {
            let button = if matches!(action, Action::RightClick { .. }) {
                RIGHT
            } else {
                LEFT
            };
            portal.click(button)?;
            if matches!(action, Action::DoubleClick { .. }) {
                portal.click(button)?;
            }
        }
        Action::Move { .. } => {}
        Action::Scroll { lines, .. } => portal.notify(
            "NotifyPointerAxisDiscrete",
            (&portal.path, Options::new(), 0u32, *lines),
        )?,
        Action::LongPress { .. } => {
            return Ok(Some(Ongoing::Hold(PointerHold::press(portal)?)));
        }
        Action::Press { key } => portal.chord(&keys(key)?)?,
        Action::Type { text } => {
            let symbols: Vec<_> = text.chars().map(unicode_key).collect();
            if super::focus::supports(&symbols) != Some(true) {
                return Err(LAYOUT);
            }
            return Ok(Some(Ongoing::Typing(portal, Typing::new(text))));
        }
        Action::Observe => return Err(FAILED),
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_and_text_use_xkb_keysyms() {
        assert_eq!(keys("cmd+shift+l").unwrap(), [0xffe3, 0xffe1, 108]);
        assert_eq!(keys("return").unwrap(), [0xff0d]);
        assert!(keys("cmd+cmd+l").is_err());
        assert_eq!(unicode_key('é'), 233);
        assert_eq!(unicode_key('€'), 0x20ac);
    }

    #[test]
    fn every_key_is_released_when_the_desktop_does_not_answer() {
        use std::cell::RefCell;
        let shortcut = keys("cmd+shift+l").unwrap();
        let events = |failure: Option<(i32, bool)>| {
            let (sent, failure) = (RefCell::new(vec![]), RefCell::new(failure));
            let result = hold(&shortcut, &|key, down| {
                sent.borrow_mut().push((key, down));
                let mut failure = failure.borrow_mut();
                if *failure == Some((key, down)) {
                    *failure = None;
                    return Err(FAILED);
                }
                Ok(())
            });
            (result.is_ok(), sent.into_inner())
        };
        let [ctrl, shift, l] = [0xffe3, 0xffe1, 108];
        let complete = [
            (ctrl, true),
            (shift, true),
            (l, true),
            (l, false),
            (shift, false),
            (ctrl, false),
        ];
        assert_eq!(events(None), (true, complete.to_vec()));
        let press = [(ctrl, true), (shift, true), (shift, false), (ctrl, false)];
        assert_eq!(events(Some((shift, true))), (false, press.to_vec()));
        let mut release = complete.to_vec();
        release.insert(5, (shift, false));
        assert_eq!(events(Some((shift, false))), (true, release));
    }
}
