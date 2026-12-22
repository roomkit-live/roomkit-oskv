//! Read the name of the control under a gesture.
//!
//! A Wayland application does not know where its window is: it reports the
//! top-left corner of the screen. GNOME Shell knows the place of every window,
//! but not which application owns it. The two are matched by size, and the
//! application is then asked with coordinates relative to its own window.
use atspi_connection::common::{ObjectRef, Role};
use futures_util::future::{join, join_all};
use zbus::Connection;

use super::accessible::{
    Bounds, Point, Space, bounds, child_at, contains, controls, name, path_at, role, text, windows,
};
use crate::confirmation::Observed;

// Largest invisible shadow that an application draws around a window or a menu.
const SHADOW: i32 = 32;

const CONTROLS: [Role; 7] = [
    Role::MenuItem,
    Role::CheckMenuItem,
    Role::RadioMenuItem,
    Role::Button,
    Role::ToggleButton,
    Role::PushButtonMenu,
    Role::Link,
];
const MENU_ITEMS: &[Role] = CONTROLS.split_at(3).0;

/// The application window that has the keyboard, or had it last.
pub(super) enum Owner {
    Active(ObjectRef),
    // GTK 3 deactivates a window while one of its menus is open.
    Previous(ObjectRef),
    Unknown,
}

impl Owner {
    pub(super) fn new(active: Option<&ObjectRef>, previous: Option<&ObjectRef>) -> Self {
        match (active, previous) {
            (Some(window), _) => Self::Active(window.clone()),
            (None, Some(window)) => Self::Previous(window.clone()),
            (None, None) => Self::Unknown,
        }
    }

    fn window(&self) -> Option<&ObjectRef> {
        match self {
            Self::Active(window) | Self::Previous(window) => Some(window),
            Self::Unknown => None,
        }
    }
}

pub(super) struct Scene<'a> {
    pub bus: &'a Connection,
    pub shell: Option<&'a ObjectRef>,
    pub owner: Owner,
    pub point: Point,
}

impl Scene<'_> {
    /// Collect the names of the control. False if it could not be read.
    /// `stack` holds the visible windows from top to bottom, if known.
    pub(super) async fn read(&self, stack: Option<Vec<Bounds>>, names: &mut Vec<String>) -> bool {
        let Some(stack) = stack else {
            if let Owner::Active(window) = &self.owner {
                let path = path_at(self.bus, window, self.point, Space::Screen).await;
                self.name(window, &path, names).await;
            }
            return true;
        };
        let Some(top) = stack.iter().position(|&area| contains(area, self.point)) else {
            return true;
        };
        let frame = match self.owner.window() {
            Some(window) => bounds(self.bus, window, Space::Window).await,
            None => None,
        };
        if let Owner::Active(window) = &self.owner
            && let Some(offset) = frame.and_then(|frame| offset(stack[top], frame))
        {
            self.name(window, &self.path(window, offset).await, names)
                .await;
            return true;
        }
        let (found, complete) = self.windows_drawn_as(stack[top]).await;
        for (window, offset) in &found {
            self.name(window, &self.path(window, *offset).await, names)
                .await;
        }
        if !found.is_empty() {
            return true;
        }
        complete && self.read_menu(&stack, top, frame, names).await
    }

    // Two maximized windows have the same size. Reading both can only ask for
    // an approval that was not needed.
    async fn windows_drawn_as(&self, shown: Bounds) -> (Vec<(ObjectRef, Point)>, bool) {
        let (windows, complete) = windows(self.bus).await;
        let found = windows
            .into_iter()
            .filter(|(window, _)| self.shell.is_none_or(|shell| shell.name != window.name))
            .filter_map(|(window, frame)| Some((window, offset(shown, frame)?)))
            .collect();
        (found, complete)
    }

    // The menus of a menu bar and those of GTK 4 are drawn as windows, but
    // accessibility shows them inside the window that opened them.
    async fn read_menu(
        &self,
        stack: &[Bounds],
        top: usize,
        frame: Option<Bounds>,
        names: &mut Vec<String>,
    ) -> bool {
        let Some(window) = self.owner.window() else {
            return true;
        };
        let Some(frame) = frame else {
            return true; // the window is gone
        };
        let mut places = stack.iter().enumerate();
        let opener = places.find_map(|(i, &area)| Some((i, offset(area, frame)?)));
        if let Some((_, offset)) = opener {
            let path = self.path(window, offset).await;
            if self.draws(&path, stack[top], offset).await {
                self.name(window, &path, names).await;
                return true;
            }
        }
        // An X11 application that ignores the scale of the monitor reports
        // another size than the shell. Its window can then be anywhere.
        let active = matches!(self.owner, Owner::Active(_));
        let (kinds, menu) = match opener {
            None if active => (&CONTROLS[..], None),
            _ => (MENU_ITEMS, Some(stack[top])),
        };
        if let Some(complete) = self.read_items(window, kinds, menu, names).await {
            return complete;
        }
        !active || opener.is_some_and(|(place, _)| place < top)
    }

    // GTK 3 places the items of an open menu relative to that menu. Only the
    // controls that need an approval matter. None if they cannot be listed.
    async fn read_items(
        &self,
        window: &ObjectRef,
        kinds: &[Role],
        menu: Option<Bounds>,
        names: &mut Vec<String>,
    ) -> Option<bool> {
        const LIMIT: i32 = 128;
        let items = controls(self.bus, window, kinds, LIMIT).await?;
        let labels = join_all(items.iter().map(|item| name(self.bus, item))).await;
        let mut complete = items.len() < LIMIT as usize;
        for (item, label) in items.iter().zip(labels) {
            let Some(label) = label.filter(|label| consequential(label)) else {
                continue;
            };
            match bounds(self.bus, item, Space::Window).await.zip(menu) {
                Some((area, menu)) if is_row(area, menu) => {
                    let point = (self.point.0 - menu.0, self.point.1 - menu.1);
                    names.extend(contains(area, point).then_some(label));
                }
                _ => complete = false,
            }
        }
        Some(complete)
    }

    async fn path(&self, window: &ObjectRef, offset: Point) -> Vec<ObjectRef> {
        let point = (
            self.point.0.saturating_add(offset.0),
            self.point.1.saturating_add(offset.1),
        );
        path_at(self.bus, window, point, Space::Window).await
    }

    // Whether one of the objects is the content of the window shown there.
    async fn draws(&self, path: &[ObjectRef], shown: Bounds, expected: Point) -> bool {
        const TOLERANCE: u32 = 16;
        let areas = path.iter().map(|o| bounds(self.bus, o, Space::Window));
        join_all(areas).await.into_iter().flatten().any(|area| {
            offset(shown, area).is_some_and(|found| {
                found.0.abs_diff(expected.0) <= TOLERANCE
                    && found.1.abs_diff(expected.1) <= TOLERANCE
            })
        })
    }

    // Several toolkits report an inner label or image instead of the button,
    // so go up to the control. Its containers say nothing about its effect.
    async fn name(&self, window: &ObjectRef, path: &[ObjectRef], names: &mut Vec<String>) {
        let known = path
            .iter()
            .map(|node| join(name(self.bus, node), role(self.bus, node)));
        let known = join_all(known).await;
        // GTK 3 places the items of an open menu relative to that menu, so a
        // point on its title can fall on one of them.
        let title = known.windows(2).rposition(|pair| {
            pair[0].1 == Some(Role::Menu) && matches!(pair[1].1, Some(Role::Menu | Role::MenuBar))
        });
        for (node, (label, role)) in path.iter().zip(known).skip(title.unwrap_or(0)) {
            let label = match (label, role) {
                (Some(label), _) if !label.is_empty() => Some(label),
                (Some(_), Some(Role::Invalid)) => text(self.bus, node).await,
                (Some(_), Some(Role::MenuItem)) => self.text_in_row(window, node).await,
                _ => None,
            };
            names.extend(label);
            if role.is_some_and(|role| CONTROLS.contains(&role))
                || names.last().is_some_and(|label| consequential(label))
            {
                return;
            }
        }
    }

    // GTK 4 gives no name to a menu item and does not list its label either.
    // The label is found by its position, after a possible check mark.
    async fn text_in_row(&self, window: &ObjectRef, row: &ObjectRef) -> Option<String> {
        let (x, y, w, h) = bounds(self.bus, row, Space::Window).await?;
        for part in [8, 4, 2] {
            let place = (x.saturating_add(w / part), y.saturating_add(h / 2));
            if let Some(node) = child_at(self.bus, window, place, Space::Window).await
                && let Some(label) = text(self.bus, &node).await.filter(|s| !s.is_empty())
            {
                return Some(label);
            }
        }
        None
    }
}

fn consequential(label: &str) -> bool {
    Observed::from_label(label).is_some()
}

// A menu item is about as wide as its menu.
fn is_row((x, y, w, h): Bounds, menu: Bounds) -> bool {
    x >= 0
        && y >= 0
        && x.saturating_add(w) <= menu.2
        && y.saturating_add(h) <= menu.3
        && menu.2.saturating_sub(w) <= 2 * SHADOW
}

/// What to add to a point of the monitor to get a point of a window drawn as
/// `shown`. None if a window with this frame cannot be the one shown there.
fn offset(shown: Bounds, frame: Bounds) -> Option<Point> {
    // GTK 4 leaves the shadow out of the frame, and it is almost symmetrical.
    let shadow = |shown: i32, frame: i32| {
        let both = shown.checked_sub(frame)?;
        (frame > 0 && (0..=2 * SHADOW).contains(&both)).then_some(both / 2)
    };
    let (left, top) = (shadow(shown.2, frame.2)?, shadow(shown.3, frame.3)?);
    Some((
        frame.0.saturating_sub(shown.0).saturating_sub(left),
        frame.1.saturating_sub(shown.1).saturating_sub(top),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Bounds measured on GNOME 50 for the shell and for the application.
    #[test]
    fn a_point_of_the_monitor_becomes_a_point_of_the_window() {
        let at = |(x, y): Point, shown, frame| {
            offset(shown, frame).map(|(left, top)| (x + left, y + top))
        };
        // GTK 3 counts its shadow in the frame.
        let gtk3 = ((344, 175, 752, 589), (0, 0, 752, 589));
        assert_eq!(at((720, 715), gtk3.0, gtk3.1), Some((376, 540)));
        // GTK 4 does not.
        let gtk4 = ((345, 191, 750, 550), (0, 0, 700, 500));
        assert_eq!(at((370, 216), gtk4.0, gtk4.1), Some((0, 0)));
        // An X11 application does not count its title bar.
        let x11 = ((345, 173, 750, 587), (0, -37, 700, 537));
        assert_eq!(at((370, 235), x11.0, x11.1), Some((0, 0)));
        // A maximized window starts below the panel.
        let maximized = ((0, 32, 1440, 868), (0, 0, 1440, 868));
        assert_eq!(at((720, 851), maximized.0, maximized.1), Some((720, 819)));
    }

    #[test]
    fn a_menu_item_is_placed_only_inside_its_own_menu() {
        let menu = (34, 93, 302, 685);
        assert!(is_row((6, 151, 290, 29), menu));
        // A menu bar entry, an item of a wider menu and one that is gone.
        for area in [
            (40, 37, 42, 29),
            (6, 5, 320, 29),
            (6, 700, 290, 29),
            (6, 151, i32::MIN, 29),
            (i32::MIN, i32::MIN, i32::MIN, i32::MIN),
        ] {
            assert!(!is_row(area, menu), "{area:?}");
        }
    }

    #[test]
    fn a_window_of_another_size_is_another_window() {
        let menu = (695, 416, 130, 107);
        for frame in [
            (0, 0, 752, 589),
            (0, 0, 131, 107),
            (0, 0, 60, 40),
            (0, 0, 0, 0),
            (i32::MIN, i32::MIN, i32::MIN, i32::MIN),
        ] {
            assert_eq!(offset(menu, frame), None, "{frame:?}");
        }
    }
}
