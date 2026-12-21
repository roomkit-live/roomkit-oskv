use super::{current, portal::Portal};
use crate::{action::Action, config::Result};
use std::collections::HashMap;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use zbus::zvariant::Value;

type Options = HashMap<&'static str, Value<'static>>;
const FAILED: &str = "Input interrupted. Check desktop access.";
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
            .map_err(|_| FAILED)?
            .map_err(|_| FAILED)
        })
    }
    pub(super) fn motion(&self, point: (u32, u32)) -> Result<()> {
        let motion = self.pointer.motion(point).ok_or(FAILED)?;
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
        let Some((&key, rest)) = keys.split_first() else {
            return Ok(());
        };
        let result = self.key(key, true).and_then(|_| self.chord(rest));
        result.and(self.key(key, false))
    }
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
    fn release(&mut self) -> Result<()> {
        self.portal.button(LEFT, false)?;
        self.pressed = false;
        Ok(())
    }
    pub fn poll(&mut self) -> std::result::Result<bool, ()> {
        if self.start.elapsed() < Duration::from_millis(650) {
            return Ok(false);
        }
        self.release().map_err(|_| ())?;
        Ok(true)
    }
}
impl Drop for PointerHold {
    fn drop(&mut self) {
        if self.pressed {
            let _ = self.release();
        }
    }
}

pub fn send(action: &Action, check: impl Fn() -> Result<()>) -> Result<Option<PointerHold>> {
    let portal = current()?;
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
            let click = || {
                portal
                    .button(button, true)
                    .and(portal.button(button, false))
            };
            click()?;
            if matches!(action, Action::DoubleClick { .. }) {
                click()?
            }
        }
        Action::Move { .. } => {}
        Action::Scroll { lines, .. } => portal.notify(
            "NotifyPointerAxisDiscrete",
            (&portal.path, Options::new(), 0u32, *lines),
        )?,
        Action::LongPress { .. } => {
            let hold = PointerHold {
                portal,
                start: Instant::now(),
                pressed: true,
            };
            hold.portal.button(LEFT, true)?;
            return Ok(Some(hold));
        }
        Action::Press { key } => portal.chord(&keys(key)?)?,
        Action::Type { text } => {
            let symbols: Vec<_> = text.chars().map(unicode_key).collect();
            if super::focus::supports(&symbols) != Some(true) {
                return Err("This text cannot be typed with the active keyboard layout.");
            }
            for symbol in symbols {
                check()?;
                portal.chord(&[symbol])?;
            }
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
}
