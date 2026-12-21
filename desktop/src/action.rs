//! Typed boundary between the planner and a single desktop writer.
use crate::config::Result;
use image::RgbImage;
pub use roomkit_tools_cua::gestures::Gesture as Action;

#[derive(Debug, PartialEq, Eq)]
pub enum InputReceipt {
    Sent,
    QuitRequested,
}

pub enum Delivery {
    Complete(InputReceipt),
    Holding(crate::platform::PointerHold),
}

pub(crate) const INVALID: &str = "This gesture is unsupported. No input sent.";
#[cfg(not(target_os = "linux"))]
const INPUT: &str = "Input interrupted. Check desktop access.";
#[cfg(target_os = "macos")]
const KEYBOARD_INTERRUPTED: &str =
    "Keyboard input interrupted. Release any held keys and check the active field.";
#[cfg(target_os = "macos")]
const INPUT_DENIED: &str = "Allow OSKV to control the Mac in Accessibility settings.";
pub const STALE: &str = "Target changed. Remaining gestures cancelled.";
// Pixels that may differ in reviewed content, for a blinking caret.
const REVIEW_TOLERANCE: u32 = 75;

#[cfg(target_os = "macos")]
pub use roomkit_tools_computer_use::DesktopWindow as Window;

// Geometry for portable checks and tests. The native type belongs to
// RoomKit's macOS capture API and is unavailable on other platforms.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub owner: i32,
    pub id: u32,
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

/// What the capture backend can tell about the surfaces in the image.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Each platform builds one of them. Tests use both.
pub enum Surfaces {
    /// `windows`, `background` and `panels` describe them.
    Listed,
    /// A single composited image. Only OSKV's own surfaces have known bounds.
    /// `windows`, `background` and `panels` are empty and prove nothing.
    Composited { own: Vec<Window> },
}

#[derive(Clone)]
pub struct Screen {
    pub keyboard_owner: Option<i32>,
    pub pixels: RgbImage,
    pub surfaces: Surfaces,
    pub windows: Vec<Window>,
    pub background: Vec<Window>,
    pub panels: Vec<Window>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    SystemItem {
        point: (u32, u32),
        item: u64,
    },
    Keyboard {
        owner: Option<i32>,
    },
    Close {
        point: (u32, u32),
        window: Window,
    },
    Sheet {
        point: (u32, u32),
        window: Window,
        button: u64,
    },
    Panel {
        point: (u32, u32),
        window: Window,
        item: Option<u64>,
    },
}

impl Control {
    pub fn window(self) -> Option<Window> {
        match self {
            Self::Close { window, .. } => Some(window),
            Self::Panel { .. }
            | Self::Sheet { .. }
            | Self::Keyboard { .. }
            | Self::SystemItem { .. } => None,
        }
    }
}

impl Screen {
    pub fn contains(&self, id: u32) -> bool {
        self.windows
            .iter()
            .chain(&self.background)
            .any(|w| w.id == id)
    }
    // A non-activating launcher can own the keyboard while another app
    // owns the menu bar. A PID alone cannot disambiguate several surfaces.
    pub(crate) fn keyboard_panel(&self) -> Option<&Window> {
        let owner = self.keyboard_owner?;
        if self
            .windows
            .iter()
            .chain(&self.background)
            .any(|w| w.owner == owner)
        {
            return None;
        }
        let mut candidates = self.panels.iter().filter(|w| w.owner == owner);
        let first = candidates.next()?;
        candidates.next().is_none().then_some(first)
    }
    fn panel(&self, owner: i32, (x, y): (u32, u32)) -> Option<Window> {
        let mut hits = self.panels.iter().filter(|w| {
            w.owner == owner && (w.left..w.right).contains(&x) && (w.top..w.bottom).contains(&y)
        });
        let first = hits.next()?;
        hits.next().is_none().then_some(*first)
    }
    fn control_window(&self, owner: i32, (x, y): (u32, u32)) -> Option<Window> {
        let mut candidates = self.windows.iter().chain(&self.background).filter(|w| {
            w.owner == owner && (w.left..w.right).contains(&x) && (w.top..w.bottom).contains(&y)
        });
        let first = candidates.next()?;
        candidates.next().is_none().then_some(*first)
    }
    // Sample the three possible Dock edges after a foreground window closes.
    // This only chooses a planning frame. It never authorizes an action.
    pub fn edges_stable(&self, next: &Self) -> bool {
        let (w, h) = self.pixels.dimensions();
        if w == 0 || h == 0 || (w, h) != next.pixels.dimensions() {
            return false;
        }
        let mut changed = 0;
        let x_inset = 48.min(w / 2);
        let y_inset = 48.min(h / 2);
        let horizontal = (0..w).step_by(8).map(|x| (x, h - 1 - y_inset));
        let vertical = (0..h)
            .step_by(8)
            .flat_map(|y| [(x_inset, y), (w - 1 - x_inset, y)]);
        for (x, y) in horizontal.chain(vertical) {
            if self.differs(next, x, y) {
                changed += 1;
                if changed > 12 {
                    return false;
                }
            }
        }
        true
    }
    fn differs(&self, next: &Self, x: u32, y: u32) -> bool {
        self.pixels
            .get_pixel(x, y)
            .0
            .into_iter()
            .zip(next.pixels.get_pixel(x, y).0)
            .any(|(a, b)| a.abs_diff(b) > 32)
    }

    pub fn composited(&self) -> bool {
        matches!(self.surfaces, Surfaces::Composited { .. })
    }
    // OSKV's bar and prompt move during a review. The application's pixels
    // underneath them are unknown in one of the two images.
    fn covered_by_oskv(&self, x: u32, y: u32) -> bool {
        matches!(&self.surfaces, Surfaces::Composited { own }
            if own.iter().any(|w| (w.left..w.right).contains(&x) && (w.top..w.bottom).contains(&y)))
    }
    // Any application may hold the recipient or the draft. Without window
    // bounds, compare every pixel outside OSKV's own surfaces.
    fn display_changed(&self, now: &Self) -> bool {
        let (width, height) = self.pixels.dimensions();
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                self.differs(now, x, y) && !self.covered_by_oskv(x, y) && !now.covered_by_oskv(x, y)
            })
            .nth(REVIEW_TOLERANCE as usize)
            .is_some()
    }

    pub fn target(&self, point: Option<(u32, u32)>) -> Option<Window> {
        let mut candidates = self.windows.iter().filter(|w| {
            point.is_none_or(|(x, y)| {
                (w.left..w.right).contains(&x) && (w.top..w.bottom).contains(&y)
            })
        });
        let first = candidates.next()?;
        candidates.next().is_none().then_some(*first)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Display,
    Window,
    Target,
    Content,
    Desktop,
    Shared,
}

impl Change {
    pub fn message(self) -> &'static str {
        match self {
            Self::Target => STALE,
            Self::Window => "Window moved or changed. Gesture cancelled.",
            Self::Content => "Window content keeps changing. Gesture cancelled.",
            Self::Display => "Screen dimensions changed. Gesture cancelled.",
            Self::Desktop => {
                "The screen changed outside the active window. Target could not be verified."
            }
            Self::Shared => {
                "The shared screen keeps changing. Gesture cancelled. Pause any video and try again."
            }
        }
    }
}

/// Local target checks, review policy and presentation for RoomKit gestures.
pub(crate) trait ActionExt {
    fn closes_by_key(&self) -> bool;
    fn requests_quit(&self, pid: i32) -> bool;
    fn review_control(
        &self,
        screen: &Screen,
        observed: Option<crate::confirmation::Observed>,
    ) -> Option<Control>;
    fn targets_panel(&self) -> bool;
    fn control(&self, screen: &Screen) -> Option<Control>;
    fn description(&self) -> String;
    fn change(&self, before: &Screen, now: &Screen, control: Option<Control>) -> Option<Change>;
    fn review_change(
        &self,
        before: &Screen,
        now: &Screen,
        control: Option<Control>,
    ) -> Option<Change>;
    fn begin(
        &self,
        pid: i32,
        control: Option<Control>,
        observed: Option<crate::confirmation::Observed>,
    ) -> Result<Delivery>;
    fn send_checked(
        &self,
        pid: i32,
        control: Option<Control>,
        still_target: impl Fn() -> bool,
    ) -> Result<Option<crate::platform::PointerHold>>;
}

impl ActionExt for Action {
    fn closes_by_key(&self) -> bool {
        matches!(self, Self::Press { key } if key.eq_ignore_ascii_case("cmd+w"))
    }
    fn requests_quit(&self, pid: i32) -> bool {
        match self {
            Self::Press { key } => key.eq_ignore_ascii_case("cmd+q"),
            Self::Click { x, y } => crate::platform::quit_menu_item(pid, (*x, *y)),
            _ => false,
        }
    }
    fn review_control(
        &self,
        screen: &Screen,
        observed: Option<crate::confirmation::Observed>,
    ) -> Option<Control> {
        // A send may depend on a recipient or draft in the underlying
        // window. Only narrow the scope for a native discard/delete button.
        if observed == Some(crate::confirmation::Observed::Delete)
            && let Self::Click { x, y } = *self
            && let Some((window, button)) = crate::platform::sheet_button((x, y), &screen.windows)
        {
            return Some(Control::Sheet {
                point: (x, y),
                window,
                button,
            });
        }
        self.control(screen)
    }
    // A hover can open a submenu on a panel above a scrolling window.
    // Resolve and recheck its owner and bounds just as for a click.
    fn targets_panel(&self) -> bool {
        self.uses_button() || matches!(self, Self::Move { .. })
    }
    fn control(&self, screen: &Screen) -> Option<Control> {
        if matches!(self, Self::Type { .. } | Self::Press { .. }) {
            return Some(Control::Keyboard {
                owner: screen.keyboard_owner,
            });
        }
        let point = self.point()?;
        if self.uses_button()
            && screen.target(Some(point)).is_none()
            && let Some(item) = crate::platform::system_item(point)
        {
            return Some(Control::SystemItem { point, item });
        }
        if self.targets_panel()
            && !screen.panels.is_empty()
            && let Some((owner, item)) = crate::platform::panel_hit(point)
            && let Some(window) = screen.panel(owner, point)
        {
            return Some(Control::Panel {
                point,
                window,
                item,
            });
        }
        if !matches!(self, Self::Click { .. }) {
            return None;
        }
        let owner = crate::platform::close_owner(point)?;
        let window = screen.control_window(owner, point)?;
        Some(Control::Close { point, window })
    }
    fn description(&self) -> String {
        use crate::i18n::tr;
        match self {
            Self::Click { x, y } => format!("{} ({x}, {y})", tr("Click at")),
            Self::DoubleClick { x, y } => format!("{} ({x}, {y})", tr("Double-click at")),
            Self::RightClick { x, y } => format!("{} ({x}, {y})", tr("Right-click at")),
            Self::LongPress { x, y } => format!("{} ({x}, {y})", tr("Long press at")),
            Self::Move { x, y } => format!("{} ({x}, {y})", tr("Move pointer to")),
            Self::Scroll { lines, .. } => format!(
                "{} {} {} {}",
                tr("Scroll by"),
                lines.unsigned_abs(),
                tr("lines"),
                tr(if *lines > 0 { "down" } else { "up" })
            ),
            Self::Press { key } => format!("{} {key}", tr("Press")),
            Self::Type { text } => format!("{} “{text}”", tr("Type")),
            Self::Observe => tr("Refresh screen").into(),
        }
    }
    fn change(&self, before: &Screen, now: &Screen, control: Option<Control>) -> Option<Change> {
        let (w, h) = before.pixels.dimensions();
        if (w, h) != now.pixels.dimensions() {
            return Some(Change::Display);
        }
        let point = self.point();
        let target = if let Some(Control::Keyboard { owner }) = control {
            if owner != before.keyboard_owner || owner != now.keyboard_owner {
                return Some(Change::Target);
            }
            let panel = before.keyboard_panel();
            let window = before.target(None);
            if panel != now.keyboard_panel() || window != now.target(None) {
                return Some(Change::Window);
            }
            panel.copied().or(window)
        } else if let Some(Control::Sheet {
            point: hit, window, ..
        }) = control
        {
            if !matches!(self, Self::Click { .. })
                || point != Some(hit)
                || !before.windows.contains(&window)
                || !now.windows.contains(&window)
            {
                return Some(Change::Window);
            }
            Some(window)
        } else if let Some(Control::Panel {
            point: hit, window, ..
        }) = control
        {
            if !self.targets_panel()
                || point != Some(hit)
                || before.panel(window.owner, hit) != Some(window)
                || now.panel(window.owner, hit) != Some(window)
            {
                return Some(Change::Window);
            }
            Some(window)
        } else if let Some(Control::Close {
            point: button,
            window,
        }) = control
        {
            if !matches!(self, Self::Click { .. })
                || point != Some(button)
                || before.control_window(window.owner, button) != Some(window)
                || now.control_window(window.owner, button) != Some(window)
            {
                return Some(Change::Window);
            }
            Some(window)
        } else {
            let target = before.target(point);
            if target != now.target(point) {
                return Some(Change::Window);
            }
            target
        };
        let (left, top, right, bottom, reason) = match target {
            Some(r) => (r.left, r.top, r.right, r.bottom, Change::Content),
            None => (0, 0, w, h, Change::Desktop),
        };
        // A close button is often less than 20 px from a window edge.
        // Don't count scrolling behind that edge as a change to the button.
        if let Some((x, y)) = point {
            let mut count = 0;
            for j in top.max(y.saturating_sub(20))..bottom.min(y.saturating_add(21)) {
                for i in left.max(x.saturating_sub(20))..right.min(x.saturating_add(21)) {
                    count += u32::from(before.differs(now, i, j));
                    if count > 75 {
                        return Some(Change::Target);
                    }
                }
            }
        }
        if let Some(Control::SystemItem { point: hit, .. }) = control {
            // Menu bar and launcher items belong to the shell. Only their local
            // pixels and native identity are relevant to this click.
            return (point != Some(hit)
                || !self.uses_button()
                || before.keyboard_owner != now.keyboard_owner)
                .then_some(Change::Target);
        }
        if matches!(control, Some(Control::Panel { item: Some(_), .. })) {
            // A transparent system surface can span the entire desktop.
            // Recheck this item before and after moving the real pointer.
            return None;
        }
        // Use the visible *composited* pixels in the owning window. This still
        // sees occlusions but a terminal scrolling behind it cannot veto a click.
        // Unverified targets outside a window keep the full check.
        let mut diff = 0u64;
        let mut total = 0u64;
        for y in (top..bottom).step_by(10) {
            for x in (left..right).step_by(10) {
                diff += u64::from(before.differs(now, x, y));
                total += 1;
            }
        }
        (total == 0 || diff * 100 > total * 3).then_some(reason)
    }
    // The send button can stay identical while the recipient or draft is
    // edited during review. Compare the foreground content more closely for
    // these inputs only. Allow a blinking caret, and ignore background motion.
    fn review_change(
        &self,
        before: &Screen,
        now: &Screen,
        control: Option<Control>,
    ) -> Option<Change> {
        if let Some(reason) = self.change(before, now, control) {
            return Some(reason);
        }
        if before.composited() || now.composited() {
            return before.display_changed(now).then_some(Change::Shared);
        }
        // Without an open window a sensitive click still needs the full
        // display check, even when its menu bar item can be verified.
        if before.windows.is_empty()
            && now.windows.is_empty()
            && matches!(control, Some(Control::SystemItem { .. }))
        {
            return self.change(before, now, None);
        }
        let (width, height) = before.pixels.dimensions();
        let (target, inset) = if let Some(Control::Sheet { window, .. }) = control {
            // The rounded corners show the document underneath. Exclude
            // the border only for a verified native sheet. The button
            // itself has already passed the full local pixel check.
            (Some(window), 8)
        } else {
            if before.windows.len() != now.windows.len()
                || !before.windows.iter().all(|w| now.windows.contains(w))
            {
                return Some(Change::Window);
            }
            (before.target(self.point()), 0)
        };
        // A floating confirmation dialog may lie outside every ordinary
        // window. Its text can change without moving the button.
        let panel = match &control {
            Some(Control::Keyboard { .. }) => before.keyboard_panel(),
            Some(Control::Panel {
                window, item: None, ..
            }) => Some(window),
            _ => None,
        };
        let windows = before
            .windows
            .iter()
            .filter(|w| target.is_none_or(|t| t == **w));
        for window in windows.chain(panel) {
            let mut changed = 0;
            let left = window.left + inset;
            let top = window.top + inset;
            let right = window.right.min(width).saturating_sub(inset);
            let bottom = window.bottom.min(height).saturating_sub(inset);
            if left >= right || top >= bottom {
                return Some(Change::Window);
            }
            for y in top..bottom {
                for x in left..right {
                    changed += u32::from(before.differs(now, x, y));
                    if changed > REVIEW_TOLERANCE {
                        return Some(Change::Content);
                    }
                }
            }
        }
        None
    }

    fn begin(
        &self,
        pid: i32,
        control: Option<Control>,
        observed: Option<crate::confirmation::Observed>,
    ) -> Result<Delivery> {
        // Only the writer can acknowledge a Quit. If the menu disappears
        // during travel, do not click the application underneath it.
        let quit = self.requests_quit(pid);
        // Re-read the control after mouse travel, including for automatic
        // inputs. A newly appeared destructive button has no approval.
        let hold = self.send_checked(pid, control, || {
            (!quit || self.requests_quit(pid))
                && crate::confirmation::Observed::still_cleared(observed, self)
        })?;
        Ok(match hold {
            Some(hold) => Delivery::Holding(hold),
            // Only the Mac backend can verify that a process exited.
            None if quit && cfg!(target_os = "macos") => {
                Delivery::Complete(InputReceipt::QuitRequested)
            }
            None => Delivery::Complete(InputReceipt::Sent),
        })
    }
    fn send_checked(
        &self,
        pid: i32,
        control: Option<Control>,
        still_target: impl Fn() -> bool,
    ) -> Result<Option<crate::platform::PointerHold>> {
        let check = || {
            if crate::platform::front() != Some(pid) {
                return Err(crate::session::FOCUS);
            }
            if !still_target() {
                return Err(STALE);
            }
            let current = match control {
                Some(Control::SystemItem { point, item }) => {
                    self.point() == Some(point) && crate::platform::system_item(point) == Some(item)
                }
                Some(Control::Keyboard { owner }) => {
                    owner != Some(std::process::id().cast_signed())
                        && owner == crate::platform::focused_pid()
                }
                Some(Control::Close { point, window }) => {
                    crate::platform::close_owner(point) == Some(window.owner)
                }
                Some(Control::Sheet {
                    point,
                    window,
                    button,
                }) => {
                    self.point() == Some(point)
                        && crate::platform::sheet_button(point, &[window]) == Some((window, button))
                }
                Some(Control::Panel {
                    point,
                    window,
                    item,
                }) => crate::platform::panel_hit(point) == Some((window.owner, item)),
                None => true,
            };
            if !current {
                return Err(STALE);
            }
            Ok(())
        };
        #[cfg(target_os = "macos")]
        {
            // Preserve a transient failure. Checking again after dispatch can
            // lose the original reason if focus has already returned.
            let rejected = std::cell::Cell::new(None);
            roomkit_tools_cua::begin(self, pid, || match check() {
                Ok(()) => true,
                Err(reason) => {
                    rejected.set(Some(reason));
                    false
                }
            })
            .map_err(|error| {
                timing!(
                    "OSKV input · failed kind={} validation={:?} driver={error}",
                    self.kind(),
                    rejected.get()
                );
                rejected.get().unwrap_or_else(|| {
                    if !crate::platform::access().1 {
                        INPUT_DENIED
                    } else if matches!(self, Self::Type { .. } | Self::Press { .. }) {
                        KEYBOARD_INTERRUPTED
                    } else {
                        INPUT
                    }
                })
            })
        }
        #[cfg(target_os = "linux")]
        {
            check()?;
            crate::platform::send(self, check)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        check().and(Err(INPUT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search_panel() -> Screen {
        Screen {
            keyboard_owner: Some(42),
            pixels: RgbImage::new(1512, 982),
            surfaces: Surfaces::Listed,
            windows: vec![],
            background: vec![],
            panels: vec![Window {
                owner: 42,
                id: 22,
                left: 436,
                top: 203,
                right: 1076,
                bottom: 260,
            }],
        }
    }

    #[test]
    fn keyboard_checks_the_floating_search_panel_over_a_changing_desktop() {
        let before = search_panel();
        let mut now = before.clone();
        for y in 300..800 {
            for x in 0..600 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        for action in [
            Action::Type {
                text: "Calculator".into(),
            },
            Action::Press {
                key: "return".into(),
            },
        ] {
            let control = action.control(&before);
            assert_eq!(action.change(&before, &now, None), Some(Change::Desktop));
            assert_eq!(action.change(&before, &now, control), None);
            assert_eq!(action.review_change(&before, &now, control), None);
            let mut edited = now.clone();
            for y in 211..221 {
                for x in 511..521 {
                    edited.pixels.put_pixel(x, y, image::Rgb([255; 3]));
                }
            }
            assert_eq!(
                action.review_change(&before, &edited, control),
                Some(Change::Content)
            );
            for y in 210..250 {
                for x in 500..800 {
                    edited.pixels.put_pixel(x, y, image::Rgb([255; 3]));
                }
            }
            assert_eq!(
                action.change(&before, &edited, control),
                Some(Change::Content)
            );
        }
    }

    #[test]
    fn keyboard_panel_must_remain_unique_visible_and_stationary() {
        let before = search_panel();
        let action = Action::Type {
            text: "Calculator".into(),
        };
        let control = action.control(&before);
        let mut now = before.clone();
        now.panels[0].top -= 1;
        assert_eq!(action.change(&before, &now, control), Some(Change::Window));
        now.panels[0] = Window {
            id: 23,
            ..before.panels[0]
        };
        assert_eq!(action.change(&before, &now, control), Some(Change::Window));
        now.panels.push(before.panels[0]);
        assert_eq!(now.keyboard_panel(), None);
        assert_eq!(action.change(&before, &now, control), Some(Change::Window));
        now.panels.clear();
        assert_eq!(action.change(&before, &now, control), Some(Change::Window));
        now.panels.push(before.panels[0]);
        now.keyboard_owner = Some(7);
        assert_eq!(action.change(&before, &now, control), Some(Change::Target));
        now.keyboard_owner = Some(42);
        now.background.push(Window {
            id: 24,
            ..before.panels[0]
        });
        assert_eq!(now.keyboard_panel(), None);
        assert_eq!(action.change(&before, &now, control), Some(Change::Window));
    }

    #[test]
    fn keyboard_follows_the_observed_panel_and_stops_if_it_closes() {
        let panel = Screen {
            keyboard_owner: Some(42),
            pixels: image::RgbImage::new(120, 90),
            surfaces: Surfaces::Listed,
            windows: vec![],
            panels: vec![],
            background: vec![],
        };
        for action in [
            Action::Type {
                text: "Calculator".into(),
            },
            Action::Press {
                key: "return".into(),
            },
        ] {
            let target = action.control(&panel);
            assert_eq!(target, Some(Control::Keyboard { owner: Some(42) }));
            assert_eq!(action.change(&panel, &panel, target), None);
            for owner in [Some(681), None] {
                let mut changed = panel.clone();
                changed.keyboard_owner = owner;
                assert_eq!(
                    action.change(&panel, &changed, target),
                    Some(Change::Target)
                );
                assert_eq!(
                    action.review_change(&panel, &changed, target),
                    Some(Change::Target)
                );
            }
        }
    }

    #[test]
    fn a_verified_menu_bar_click_ignores_scrolling_but_checks_the_icon() {
        let before = Screen {
            keyboard_owner: Some(1),
            pixels: RgbImage::new(420, 240),
            surfaces: Surfaces::Listed,
            windows: vec![],
            background: vec![],
            panels: vec![],
        };
        let mut now = before.clone();
        for y in 50..240 {
            for x in 0..410 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        let click = Action::Click { x: 360, y: 15 };
        let item = Some(Control::SystemItem {
            point: (360, 15),
            item: 9,
        });
        assert_eq!(click.change(&before, &now, None), Some(Change::Desktop));
        assert_eq!(click.change(&before, &now, item), None);
        assert_eq!(
            click.review_change(&before, &now, item),
            Some(Change::Desktop)
        );
        now.keyboard_owner = Some(2);
        assert_eq!(click.change(&before, &now, item), Some(Change::Target));
        now.keyboard_owner = before.keyboard_owner;
        let other = Action::Click { x: 320, y: 15 };
        assert_eq!(other.change(&before, &now, item), Some(Change::Target));
        for y in 10..20 {
            for x in 355..365 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(click.change(&before, &now, item), Some(Change::Target));
    }

    #[test]
    fn panel_targets_survive_background_motion_but_not_replacement() {
        let panel = Window {
            owner: 42,
            id: 22,
            left: 334,
            top: 203,
            right: 1178,
            bottom: 780,
        };
        let before = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(1512, 982),
            surfaces: Surfaces::Listed,
            windows: vec![],
            background: vec![],
            panels: vec![panel],
        };
        let mut now = before.clone();
        for y in 100..850 {
            for x in 0..310 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        for click in [
            Action::Click { x: 1100, y: 355 },
            Action::RightClick { x: 1102, y: 355 },
            Action::LongPress { x: 641, y: 677 },
        ] {
            let (x, y) = click.point().unwrap();
            let control = Some(Control::Panel {
                window: panel,
                point: (x, y),
                item: Some(7),
            });
            assert_eq!(click.change(&before, &now, None), Some(Change::Desktop));
            assert_eq!(click.change(&before, &now, control), None);
            let mut changed = now.clone();
            changed.panels[0].id += 1;
            assert_eq!(
                click.change(&before, &changed, control),
                Some(Change::Window)
            );
            changed.panels.clear();
            assert_eq!(
                click.change(&before, &changed, control),
                Some(Change::Window)
            );
            changed.panels.push(panel);
            for i in x - 10..x + 10 {
                for j in y - 10..y + 10 {
                    changed.pixels.put_pixel(i, j, image::Rgb([255; 3]));
                }
            }
            assert_eq!(
                click.change(&before, &changed, control),
                Some(Change::Target)
            );
        }
    }

    #[test]
    fn submenu_hover_checks_the_menu_instead_of_the_window_behind_it() {
        let window = Window {
            owner: 1,
            id: 10,
            left: 0,
            top: 0,
            right: 480,
            bottom: 320,
        };
        let menu = Window {
            owner: 2,
            id: 20,
            left: 240,
            top: 140,
            right: 440,
            bottom: 280,
        };
        let before = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(480, 320),
            surfaces: Surfaces::Listed,
            windows: vec![window],
            background: vec![],
            panels: vec![menu],
        };
        let hover = Action::Move { x: 350, y: 180 };
        let control = Some(Control::Panel {
            window: menu,
            point: hover.point().unwrap(),
            item: None,
        });
        let mut now = before.clone();
        for y in 0..100 {
            for x in 0..480 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(hover.change(&before, &now, None), Some(Change::Content));
        assert_eq!(hover.change(&before, &now, control), None);
        now.panels[0].left += 10;
        assert_eq!(hover.change(&before, &now, control), Some(Change::Window));
        now.panels.clear();
        assert_eq!(hover.change(&before, &now, control), Some(Change::Window));
        now.panels.push(menu);
        for y in 175..185 {
            for x in 345..355 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(hover.change(&before, &now, control), Some(Change::Target));
    }

    fn sheet() -> (Screen, Action, Option<Control>) {
        let parent = Window {
            owner: 5,
            id: 10,
            left: 20,
            top: 20,
            right: 880,
            bottom: 590,
        };
        let window = Window {
            id: 11,
            left: 200,
            top: 90,
            right: 600,
            bottom: 440,
            ..parent
        };
        let screen = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(900, 600),
            surfaces: Surfaces::Listed,
            windows: vec![parent, window],
            background: vec![],
            panels: vec![],
        };
        let click = Action::Click { x: 250, y: 405 };
        let control = Control::Sheet {
            point: (250, 405),
            window,
            button: 9,
        };
        (screen, click, Some(control))
    }

    #[test]
    fn approval_checks_dialog_text_outside_the_main_window() {
        let (mut before, click, _) = sheet();
        let window = before.windows.pop().unwrap();
        before.windows[0].top = window.bottom;
        before.panels.push(window);
        let control = Some(Control::Panel {
            point: click.point().unwrap(),
            window,
            item: None,
        });
        assert_eq!(click.review_change(&before, &before, control), None);
        let mut now = before.clone();
        for x in 300..312 {
            for y in 150..160 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(click.change(&before, &now, control), None);
        assert_eq!(
            click.review_change(&before, &now, control),
            Some(Change::Content)
        );
        let mut moved = before.clone();
        moved.panels[0].top += 1;
        assert_eq!(
            click.review_change(&before, &moved, control),
            Some(Change::Window)
        );
    }

    #[test]
    fn approved_sheet_is_independent_of_window_order_and_background() {
        let (before, click, control) = sheet();
        assert_eq!(before.target(click.point()), None);
        let mut now = before.clone();
        now.windows.reverse();
        // The underlying document animates, including behind the corners.
        for x in 100..208 {
            for y in 30..110 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(click.review_change(&before, &now, control), None);
        assert_eq!(
            click.review_change(&before, &now, None),
            Some(Change::Content)
        );
        let mut missing = now.clone();
        missing.windows.remove(0);
        assert_eq!(
            click.review_change(&before, &missing, control),
            Some(Change::Window)
        );
        now.windows[0].id += 30;
        assert_eq!(
            click.review_change(&before, &now, control),
            Some(Change::Window)
        );
    }

    #[test]
    fn approval_still_checks_the_sheet_content_and_the_exact_button() {
        let (before, click, control) = sheet();
        for (x, y, reason) in [(350, 160, Change::Content), (250, 405, Change::Target)] {
            let mut now = before.clone();
            for i in x..x + 12 {
                for j in y..y + 10 {
                    now.pixels.put_pixel(i, j, image::Rgb([255; 3]));
                }
            }
            assert_eq!(click.review_change(&before, &now, control), Some(reason));
        }
        let mut moved = before.clone();
        moved.windows[1].top += 1;
        assert_eq!(
            click.review_change(&before, &moved, control),
            Some(Change::Window)
        );
        let other = Action::Click { x: 500, y: 405 };
        assert_eq!(
            other.review_change(&before, &before, control),
            Some(Change::Window)
        );
    }

    #[test]
    fn window_enumeration_order_is_not_a_change_to_the_approved_draft() {
        let (before, click, _) = sheet();
        let mut now = before.clone();
        now.windows.reverse();
        assert_eq!(click.review_change(&before, &now, None), None);
        now.windows.pop();
        assert_eq!(
            click.review_change(&before, &now, None),
            Some(Change::Window)
        );
    }

    #[test]
    fn approval_cannot_survive_a_changed_recipient_away_from_the_button() {
        let before = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(900, 600),
            surfaces: Surfaces::Listed,
            windows: vec![Window {
                id: 1,
                owner: 1,
                left: 80,
                top: 60,
                right: 800,
                bottom: 550,
            }],
            background: vec![],
            panels: vec![],
        };
        let mut now = before.clone();
        let click = Action::Click { x: 700, y: 500 };
        for x in 0..900 {
            now.pixels.put_pixel(x, 10, image::Rgb([255; 3]));
        }
        for y in 125..140 {
            now.pixels.put_pixel(200, y, image::Rgb([255; 3]));
        }
        assert_eq!(click.review_change(&before, &now, None), None);
        for x in 201..225 {
            for y in 125..140 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(click.change(&before, &now, None), None);
        assert_eq!(
            click.review_change(&before, &now, None),
            Some(Change::Content)
        );
    }

    fn composite(own: &[(u32, u32, u32, u32)]) -> Screen {
        let own = own
            .iter()
            .zip(1..)
            .map(|(&(left, top, right, bottom), id)| Window {
                owner: 1,
                id,
                left,
                top,
                right,
                bottom,
            })
            .collect();
        Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(900, 600),
            surfaces: Surfaces::Composited { own },
            windows: vec![],
            background: vec![],
            panels: vec![],
        }
    }

    fn paint(screen: &mut Screen, (left, top, right, bottom): (u32, u32, u32, u32)) {
        for x in left..right {
            for y in top..bottom {
                screen.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
    }

    #[test]
    fn approval_checks_the_recipient_without_any_window_metadata() {
        let before = composite(&[]);
        let send = Action::Click { x: 700, y: 500 };
        let enter = Action::Press {
            key: "return".into(),
        };
        let mut now = before.clone();
        // A caret can blink during the review.
        paint(&mut now, (200, 125, 203, 150));
        for (action, control) in [(&send, None), (&enter, enter.control(&before))] {
            assert_eq!(action.review_change(&before, &now, control), None);
        }
        let item = Some(Control::SystemItem {
            point: (700, 500),
            item: 9,
        });
        let mut edited = now.clone();
        paint(&mut edited, (204, 125, 224, 140));
        for (action, control) in [
            (&send, None),
            (&send, item),
            (&enter, enter.control(&before)),
        ] {
            // Too small for the ordinary check of the whole display.
            assert_eq!(action.change(&before, &edited, control), None);
            assert_eq!(
                action.review_change(&before, &edited, control),
                Some(Change::Shared)
            );
        }
    }

    #[test]
    fn the_prompt_and_the_bar_do_not_invalidate_their_own_approval() {
        let send = Action::Click { x: 700, y: 500 };
        // The bar worked at the top left and comes back at the top center.
        let (working, idle) = ((10, 10, 110, 40), (400, 10, 520, 40));
        let mut before = composite(&[working]);
        paint(&mut before, working);
        let mut now = composite(&[idle]);
        paint(&mut now, idle);
        assert_eq!(send.review_change(&before, &now, None), None);
        // Pixels next to the bar still count, and so does a surface that
        // nobody identified.
        let mut edited = now.clone();
        paint(&mut edited, (521, 10, 541, 20));
        assert_eq!(
            send.review_change(&before, &edited, None),
            Some(Change::Shared)
        );
        now.surfaces = Surfaces::Composited { own: vec![] };
        assert_eq!(
            send.review_change(&before, &now, None),
            Some(Change::Shared)
        );
    }

    #[test]
    fn closing_a_tab_or_window_does_not_wait_for_process_exit() {
        let press = |key: &str| Action::Press { key: key.into() };
        assert!(press("Cmd+Q").requests_quit(1));
        assert!(!press("Cmd+Q").closes_by_key());
        assert!(press("cmd+w").closes_by_key());
        assert!(!press("cmd+w").requests_quit(1));
        assert!(!press("cmd+shift+q").requests_quit(1));
        assert!(!press("q").requests_quit(1));
    }
    #[test]
    fn limit_tools() {
        for a in [
            Action::Click { x: 100, y: 0 },
            Action::Scroll {
                x: 0,
                y: 0,
                lines: i32::MIN,
            },
            Action::Type { text: "x\r".into() },
            Action::Press {
                key: "cmd+cmd+a".into(),
            },
        ] {
            assert!(a.validate((100, 100)).is_err())
        }
    }
    #[test]
    fn background_activity_isolated_only_with_a_stable_window() {
        let win = Window {
            owner: 5,
            id: 4,
            left: 20,
            top: 20,
            right: 220,
            bottom: 320,
        };
        let a = Action::Click { x: 80, y: 80 };
        let k = Action::Press {
            key: "return".into(),
        };
        let old = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(800, 600),
            surfaces: Surfaces::Listed,
            background: vec![],
            panels: vec![],
            windows: vec![win],
        };
        let mut new = old.clone();
        for y in 0..600 {
            for x in 240..800 {
                new.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        for action in [&a, &k] {
            assert_eq!(action.change(&old, &new, None), None);
        }
        let outside = Action::Click { x: 90, y: 420 };
        assert_eq!(outside.change(&old, &new, None), Some(Change::Desktop));
        let mut shifted = new.clone();
        for i in 80..100 {
            for j in 410..430 {
                shifted.pixels.put_pixel(i, j, image::Rgb([255; 3]));
            }
        }
        assert_eq!(outside.change(&old, &shifted, None), Some(Change::Target));
        assert_eq!(
            Action::DoubleClick { x: 90, y: 420 }.change(&old, &new, None),
            Some(Change::Desktop)
        );
        for y in 130..180 {
            for x in 140..210 {
                new.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(a.change(&old, &new, None), Some(Change::Content));
        for changed in [
            vec![],
            vec![Window { id: 5, ..win }],
            vec![Window { top: 21, ..win }],
            vec![win, win],
        ] {
            new.windows = changed;
            assert_eq!(a.change(&old, &new, None), Some(Change::Window));
        }
        new.pixels = RgbImage::new(600, 600);
        assert_eq!(a.change(&old, &new, None), Some(Change::Display));
    }
    #[test]
    fn dock_animation_only_delays_the_planning_frame() {
        let old = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(800, 600),
            surfaces: Surfaces::Listed,
            background: vec![],
            panels: vec![],
            windows: vec![],
        };
        let mut new = old.clone();
        for x in 100..650 {
            new.pixels.put_pixel(x, 300, image::Rgb([255; 3]));
        }
        assert!(old.edges_stable(&new));
        for x in 100..650 {
            new.pixels.put_pixel(x, 551, image::Rgb([255; 3]));
        }
        assert!(!old.edges_stable(&new));
        assert!(new.edges_stable(&new));
    }
    #[test]
    fn the_window_edge_does_not_mask_a_change_to_the_button_itself() {
        let old = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(200, 200),
            surfaces: Surfaces::Listed,
            background: vec![],
            panels: vec![],
            windows: vec![Window {
                owner: 5,
                id: 1,
                left: 20,
                top: 20,
                right: 180,
                bottom: 180,
            }],
        };
        let mut now = old.clone();
        let click = Action::Click { x: 31, y: 31 };
        for y in 12..20 {
            for x in 12..52 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(click.change(&old, &now, None), None);
        for y in 26..36 {
            for x in 26..36 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(click.change(&old, &now, None), Some(Change::Target));
    }
    #[test]
    fn verified_background_close_requires_same_owner_and_window_despite_a_moving_desktop() {
        let window = Window {
            owner: 7,
            id: 3,
            left: 20,
            top: 20,
            right: 180,
            bottom: 180,
        };
        let old = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(400, 400),
            surfaces: Surfaces::Listed,
            windows: vec![],
            background: vec![window],
            panels: vec![],
        };
        let mut now = old.clone();
        let action = Action::Click { x: 35, y: 35 };
        let button = Some(Control::Close {
            point: (35, 35),
            window,
        });
        for y in 200..400 {
            for x in 0..400 {
                now.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert_eq!(action.change(&old, &now, None), Some(Change::Desktop));
        assert_eq!(action.change(&old, &now, button), None);
        for w in [
            Window { owner: 6, ..window },
            Window { id: 4, ..window },
            Window { left: 21, ..window },
        ] {
            now.background = vec![w];
            assert_eq!(action.change(&old, &now, button), Some(Change::Window));
        }
        now.background = vec![window, window];
        assert_eq!(action.change(&old, &now, button), Some(Change::Window));
    }
    #[test]
    fn stale_visual_target() {
        let a = Action::Click { x: 60, y: 60 };
        let old = Screen {
            keyboard_owner: None,
            pixels: RgbImage::new(200, 200),
            surfaces: Surfaces::Listed,
            background: vec![],
            panels: vec![],
            windows: vec![],
        };
        let mut new = old.clone();
        new.pixels.put_pixel(4, 5, image::Rgb([255; 3]));
        assert_eq!(a.change(&old, &new, None), None);
        for x in 55..65 {
            for y in 55..65 {
                new.pixels.put_pixel(x, y, image::Rgb([255; 3]))
            }
        }
        assert_eq!(a.change(&old, &new, None), Some(Change::Target));
    }
}
