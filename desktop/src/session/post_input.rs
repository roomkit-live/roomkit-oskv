//! Frame selection after the writer has acknowledged an input. A new
//! foreground may supply a new plan, never inherit an existing gesture.
use super::{Control, FOCUS, Frame, Result};
use std::time::{Duration, Instant};

const LAUNCH_WAIT: Duration = Duration::from_millis(2500);
const SETTLE: Duration = Duration::from_millis(200);

pub(crate) struct PostInput {
    pub after: Instant,
    launcher: Option<i32>,
    successor: Option<(i32, Instant)>,
}

impl PostInput {
    pub fn new(after: Instant, pid: i32, click: bool, control: Option<Control>) -> Self {
        // On macOS SystemItem identifies a menu item, not an app launcher.
        // A GNOME dock or Windows taskbar button can launch an app.
        let launcher = cfg!(any(target_os = "linux", target_os = "windows"))
            && click
            && matches!(control, Some(Control::SystemItem { .. }));
        Self {
            after,
            launcher: launcher.then_some(pid),
            successor: None,
        }
    }

    pub fn ready(&mut self, frame: &Frame) -> Result<bool> {
        if frame.started < self.after {
            return Ok(false);
        }
        let Some(previous) = self.launcher else {
            return Ok(true);
        };
        if let Some((pid, since)) = self.successor {
            if frame.pid != pid {
                return Err(FOCUS);
            }
            return Ok(frame.started >= since + SETTLE);
        }
        if frame.pid != previous {
            self.successor = Some((frame.pid, frame.started));
            return Ok(false);
        }
        // A launcher can show an existing window or a chooser without a
        // distinct focus ID. Inspect the result even if no switch arrived.
        Ok(frame.started >= self.after + LAUNCH_WAIT)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod tests {
    use super::*;
    use crate::action::{Screen, Surfaces};
    fn frame(pid: i32, started: Instant) -> Frame {
        Frame {
            number: 1,
            started,
            pid,
            screen: Screen {
                keyboard_owner: Some(pid),
                pixels: Default::default(),
                surfaces: Surfaces::Listed,
                windows: vec![],
                background: vec![],
                panels: vec![],
            },
        }
    }

    #[test]
    fn launcher_waits_for_the_new_app_before_planning() {
        let after = Instant::now();
        let icon = Some(Control::SystemItem {
            point: (33, 65),
            item: 2,
        });
        let mut wait = PostInput::new(after, 1, true, icon);
        assert!(!wait.ready(&frame(1, after)).unwrap());
        let opened = after + Duration::from_millis(800);
        assert!(!wait.ready(&frame(2, opened)).unwrap());
        assert!(wait.ready(&frame(2, opened + SETTLE)).unwrap());
        assert_eq!(wait.ready(&frame(3, opened + SETTLE)), Err(FOCUS));
        let mut same = PostInput::new(after, 1, true, icon);
        assert!(same.ready(&frame(1, after + LAUNCH_WAIT)).unwrap());
        assert!(
            PostInput::new(after, 1, false, icon)
                .ready(&frame(1, after))
                .unwrap()
        );
        assert!(
            PostInput::new(after, 1, true, None)
                .ready(&frame(1, after))
                .unwrap()
        );
    }
}
