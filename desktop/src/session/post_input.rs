//! Frame selection after the writer has acknowledged an input. A new
//! foreground may supply a new plan, never inherit an existing gesture.
use super::{Control, FOCUS, Frame, Result};
use crate::action::Window;
use std::time::{Duration, Instant};

const LAUNCH_WAIT: Duration = Duration::from_millis(2500);
const SETTLE: Duration = Duration::from_millis(200);
// The longest wait for a launcher that keeps changing its size.
const PANEL_WAIT: Duration = Duration::from_millis(1200);

pub(crate) struct PostInput {
    pub after: Instant,
    launcher: Option<i32>,
    successor: Option<(i32, Instant)>,
    panel: Option<(Window, Instant)>,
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
            panel: None,
        }
    }

    // Spotlight opens with an animation, and grows when its results arrive. A
    // plan made on an earlier size is refused, and the model is asked again.
    fn panel_settled(&mut self, frame: &Frame) -> bool {
        let Some(&panel) = frame.screen.keyboard_panel() else {
            return true;
        };
        if let Some((known, since)) = self.panel
            && known == panel
        {
            return frame.started >= since + SETTLE;
        }
        self.panel = Some((panel, frame.started));
        frame.started >= self.after + PANEL_WAIT
    }

    pub fn ready(&mut self, frame: &Frame) -> Result<bool> {
        if frame.started < self.after {
            return Ok(false);
        }
        let Some(previous) = self.launcher else {
            return Ok(self.panel_settled(frame));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Screen, Surfaces};
    fn frame(pid: i32, started: Instant) -> Frame {
        Frame {
            number: 1,
            started,
            pid,
            screen: Screen {
                display: None,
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
    fn a_plan_waits_until_the_launcher_keeps_its_size() {
        let after = Instant::now();
        let at = |ms| after + Duration::from_millis(ms);
        let launcher = |ms, bottom| {
            let mut frame = frame(1, at(ms));
            frame.screen.keyboard_owner = Some(7);
            frame.screen.panels = vec![Window {
                owner: 7,
                id: 3,
                left: 400,
                top: 200,
                right: 1000,
                bottom,
            }];
            frame
        };
        let new = || PostInput::new(after, 1, false, None);
        // Nothing to wait for without a launcher.
        assert!(new().ready(&frame(1, after)).unwrap());
        let mut wait = new();
        assert!(!wait.ready(&launcher(0, 230)).unwrap());
        assert!(!wait.ready(&launcher(100, 260)).unwrap());
        assert!(!wait.ready(&launcher(200, 260)).unwrap());
        assert!(wait.ready(&launcher(300, 260)).unwrap());
        // One that never settles does not block the task.
        let mut wait = new();
        for step in 0..12 {
            assert!(
                !wait
                    .ready(&launcher(step * 100, 230 + step as u32))
                    .unwrap()
            );
        }
        assert!(wait.ready(&launcher(1200, 300)).unwrap());
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "windows"))]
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
