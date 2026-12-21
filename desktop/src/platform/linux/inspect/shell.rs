//! Native GNOME panel buttons in the portal's logical coordinate space.
use atspi_connection::common::{MatchType, ObjectRef, Role, SortOrder, State};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};
use zbus::{Connection, Proxy, fdo::DBusProxy};

use super::{ACCESSIBLE, COMPONENT, child_at, name, proxy};

pub(super) struct Item {
    pub identity: u64,
    pub label: String,
}

type Bounds = (i32, i32, i32, i32);

// Match the shell across the session and accessibility buses by process,
// never by an application's self-reported display name.
pub(super) async fn stage(bus: &Connection, session: &Connection) -> Option<ObjectRef> {
    let owner = DBusProxy::new(session)
        .await
        .ok()?
        .get_connection_unix_process_id("org.gnome.Shell".try_into().ok()?)
        .await
        .ok()?;
    let registry = Proxy::new(
        bus,
        "org.a11y.atspi.Registry",
        "/org/a11y/atspi/accessible/root",
        ACCESSIBLE,
    )
    .await
    .ok()?;
    let apps: Vec<ObjectRef> = registry.call("GetChildren", &()).await.ok()?;
    let dbus = DBusProxy::new(bus).await.ok()?;
    for app in apps {
        let pid = dbus
            .get_connection_unix_process_id((&app.name).into())
            .await;
        if pid.ok() == Some(owner) {
            let root = proxy(bus, &app, ACCESSIBLE).await?;
            let stage: ObjectRef = root.call("GetChildAtIndex", &0i32).await.ok()?;
            return (stage.name == app.name).then_some(stage);
        }
    }
    None
}

async fn bounds(bus: &Connection, node: &ObjectRef) -> Option<Bounds> {
    proxy(bus, node, COMPONENT)
        .await?
        .call("GetExtents", &0u32)
        .await
        .ok()
}

// GNOME can hit the transparent dock background instead of its sibling
// containing the buttons. Ask only that panel for its enabled, visible buttons.
async fn buttons(bus: &Connection, panel: &ObjectRef) -> Option<Vec<ObjectRef>> {
    let collection = proxy(bus, panel, "org.a11y.atspi.Collection").await?;
    // Collection.GetMatches takes signed 32-bit bitsets, not a list of roles.
    let states = (State::Showing | State::Visible | State::Enabled | State::Sensitive).bits();
    let mut roles = vec![0i32; 4];
    let button = Role::Button as usize;
    roles[button / 32] |= 1 << (button % 32);
    let rule = (
        vec![states as i32, (states >> 32) as i32],
        MatchType::All,
        HashMap::<&str, &str>::new(),
        MatchType::All,
        roles,
        MatchType::Any,
        Vec::<&str>::new(),
        MatchType::All,
        false,
    );
    const LIMIT: i32 = 64;
    let items: Vec<ObjectRef> = collection
        .call("GetMatches", &(rule, SortOrder::Canonical, LIMIT, true))
        .await
        .ok()?;
    (items.len() < LIMIT as usize).then_some(items)
}

fn contains((left, top, w, h): Bounds, (x, y): (u32, u32)) -> bool {
    (left..left.saturating_add(w)).contains(&(x as i32))
        && (top..top.saturating_add(h)).contains(&(y as i32))
}

async fn button_at(bus: &Connection, panel: &ObjectRef, point: (u32, u32)) -> Option<Item> {
    let mut found = None;
    for item in buttons(bus, panel).await? {
        if item.name != panel.name {
            return None;
        }
        let rect = bounds(bus, &item).await?;
        if !contains(rect, point) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let label = name(bus, &item).await?;
        if label.trim().is_empty() {
            return None;
        }
        let mut hash = DefaultHasher::new();
        (panel, item, rect, &label).hash(&mut hash);
        found = Some(Item {
            identity: hash.finish(),
            label,
        });
    }
    found
}

pub(super) async fn item(
    bus: &Connection,
    stage: &ObjectRef,
    point: (u32, u32),
    size: (u32, u32),
) -> Option<Item> {
    let desktop = child_at(bus, stage, point).await?;
    let (w, h) = (size.0 as i32, size.1 as i32);
    if bounds(bus, &desktop).await? != (0, 0, w, h) {
        return None;
    }
    let panel = child_at(bus, &desktop, point).await?;
    let rect = bounds(bus, &panel).await?;
    if !edge_panel(rect, (w, h)) || !contains(rect, point) {
        return None;
    }
    let role: Role = proxy(bus, &panel, ACCESSIBLE)
        .await?
        .call("GetRole", &())
        .await
        .ok()?;
    if role != Role::Panel {
        return None;
    }
    button_at(bus, &panel, point).await
}

// Exclude full-screen containers (e.g. the overview) and off-screen actors.
// AT-SPI may use i32::MIN for every coordinate of an invisible object.
fn edge_panel((x, y, width, height): Bounds, (w, h): (i32, i32)) -> bool {
    if !(1..=w).contains(&width)
        || !(1..=h).contains(&height)
        || !(0..=w - width).contains(&x)
        || !(0..=h - height).contains(&y)
    {
        return false;
    }
    let vertical = (x == 0 || x == w - width) && width < height && width < w / 2;
    let horizontal = (y == 0 || y == h - height) && height < width && height < h / 2;
    vertical || horizontal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_visible_edge_panels_can_supply_system_items() {
        let size = (1920, 1080);
        assert!(edge_panel((0, 32, 67, 1048), size));
        assert!(edge_panel((1853, 32, 67, 1048), size));
        assert!(edge_panel((0, 0, 1920, 32), size));
        assert!(edge_panel((400, 1016, 1120, 64), size));
        assert!(!edge_panel((0, 0, 1920, 1080), size));
        assert!(!edge_panel((200, 100, 70, 800), size));
        assert!(!edge_panel((-65, 32, 67, 1048), size));
        assert!(!edge_panel((0, 32, i32::MIN, i32::MIN), size));
    }
}
