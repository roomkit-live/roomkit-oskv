//! One object of the accessibility tree: where it is, what it is called and
//! what it contains. An error means that the object is gone.
use atspi_connection::common::{MatchType, ObjectRef, Role, SortOrder, State};
use futures_util::future::join_all;
use std::{collections::HashMap, time::Duration};
use zbus::{Connection, Proxy, fdo::DBusProxy};

pub(super) const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";

/// Left, top, width and height.
pub(super) type Bounds = (i32, i32, i32, i32);
pub(super) type Point = (i32, i32);

/// What accessible coordinates are relative to. A Wayland application does not
/// know where its window is and answers the same for both.
#[derive(Clone, Copy)]
pub(super) enum Space {
    Screen = 0,
    Window = 1,
}

pub(super) async fn proxy<'a>(
    bus: &'a Connection,
    node: &'a ObjectRef,
    interface: &'static str,
) -> Option<Proxy<'a>> {
    Proxy::new(bus, node.name.as_str(), node.path.as_str(), interface)
        .await
        .ok()
}

pub(super) async fn child_at(
    bus: &Connection,
    parent: &ObjectRef,
    (x, y): Point,
    space: Space,
) -> Option<ObjectRef> {
    let component = proxy(bus, parent, COMPONENT).await?;
    let node: ObjectRef = component
        .call("GetAccessibleAtPoint", &(x, y, space as u32))
        .await
        .ok()?;
    (node.name == parent.name && node != *parent && !node.path.as_str().ends_with("/null"))
        .then_some(node)
}

pub(super) async fn children(bus: &Connection, node: &ObjectRef) -> Option<Vec<ObjectRef>> {
    proxy(bus, node, ACCESSIBLE)
        .await?
        .call("GetChildren", &())
        .await
        .ok()
}

pub(super) async fn name(bus: &Connection, node: &ObjectRef) -> Option<String> {
    proxy(bus, node, ACCESSIBLE)
        .await?
        .get_property("Name")
        .await
        .ok()
}

pub(super) async fn process(bus: &Connection, node: &ObjectRef) -> Option<u32> {
    let registry = DBusProxy::new(bus).await.ok()?;
    let process = registry.get_connection_unix_process_id((&node.name).into());
    process.await.ok()
}

pub(super) async fn application_name(bus: &Connection, node: &ObjectRef) -> Option<String> {
    let application: ObjectRef = proxy(bus, node, ACCESSIBLE)
        .await?
        .call("GetApplication", &())
        .await
        .ok()?;
    name(bus, &application).await
}

pub(super) async fn role(bus: &Connection, node: &ObjectRef) -> Option<Role> {
    proxy(bus, node, ACCESSIBLE)
        .await?
        .call("GetRole", &())
        .await
        .ok()
}

pub(super) async fn bounds(bus: &Connection, node: &ObjectRef, space: Space) -> Option<Bounds> {
    proxy(bus, node, COMPONENT)
        .await?
        .call("GetExtents", &(space as u32))
        .await
        .ok()
}

pub(super) fn contains((left, top, w, h): Bounds, (x, y): Point) -> bool {
    (left..left.saturating_add(w)).contains(&x) && (top..top.saturating_add(h)).contains(&y)
}

/// The enabled, visible controls inside a container, up to a limit.
pub(super) async fn controls(
    bus: &Connection,
    container: &ObjectRef,
    kinds: &[Role],
    limit: i32,
) -> Option<Vec<ObjectRef>> {
    let collection = proxy(bus, container, "org.a11y.atspi.Collection").await?;
    // Collection.GetMatches takes signed 32-bit bitsets, not a list of roles.
    let states = (State::Showing | State::Visible | State::Enabled | State::Sensitive).bits();
    let mut roles = vec![0i32; 4];
    for &kind in kinds {
        let kind = kind as usize;
        // The interface has no room for the most recent roles.
        if let Some(word) = roles.get_mut(kind / 32) {
            *word |= 1 << (kind % 32);
        }
    }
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
    collection
        .call("GetMatches", &(rule, SortOrder::Canonical, limit, true))
        .await
        .ok()
}

pub(super) async fn applications(bus: &Connection) -> Option<Vec<ObjectRef>> {
    Proxy::new(
        bus,
        "org.a11y.atspi.Registry",
        "/org/a11y/atspi/accessible/root",
        ACCESSIBLE,
    )
    .await
    .ok()?
    .call("GetChildren", &())
    .await
    .ok()
}

/// The windows of every application, and whether all of them answered.
pub(super) async fn windows(bus: &Connection) -> (Vec<(ObjectRef, Bounds)>, bool) {
    // One frozen application must not hide the others.
    const PATIENCE: Duration = Duration::from_millis(20);
    let Some(applications) = applications(bus).await else {
        return (Vec::new(), false);
    };
    let answers = join_all(applications.iter().map(|application| {
        tokio::time::timeout(PATIENCE, async {
            let windows = children(bus, application).await.unwrap_or_default();
            let areas = join_all(windows.iter().map(|w| bounds(bus, w, Space::Window))).await;
            windows.into_iter().zip(areas).collect::<Vec<_>>()
        })
    }))
    .await;
    let complete = answers.iter().all(Result::is_ok);
    let known = answers.into_iter().flatten().flatten();
    (
        known.filter_map(|(w, area)| Some((w, area?))).collect(),
        complete,
    )
}

/// The objects under a point of a window, from the innermost to the outermost.
/// GTK 3 answers one level at a time, GTK 4 with the innermost object at once.
pub(super) async fn path_at(
    bus: &Connection,
    window: &ObjectRef,
    point: Point,
    space: Space,
) -> Vec<ObjectRef> {
    const DEPTH: usize = 12;
    let mut path: Vec<ObjectRef> = Vec::new();
    while path.len() < DEPTH {
        let from = path.first().unwrap_or(window);
        match child_at(bus, from, point, space).await {
            Some(hit) if !path.contains(&hit) => path.insert(0, hit),
            _ => break,
        }
    }
    let Some(mut node) = path.first().cloned() else {
        return path;
    };
    let mut above = Vec::new();
    while above.len() < DEPTH {
        match parent(bus, &node).await {
            Some(next) if next != *window && !path.contains(&next) => {
                above.push(next.clone());
                node = next;
            }
            _ => break,
        }
    }
    path.splice(1..1, above);
    path
}

async fn parent(bus: &Connection, node: &ObjectRef) -> Option<ObjectRef> {
    let found: ObjectRef = proxy(bus, node, ACCESSIBLE)
        .await?
        .get_property("Parent")
        .await
        .ok()?;
    (found.name == node.name && !found.path.as_str().ends_with("/null")).then_some(found)
}

/// The displayed text of an object, which can have no name.
pub(super) async fn text(bus: &Connection, node: &ObjectRef) -> Option<String> {
    proxy(bus, node, "org.a11y.atspi.Text")
        .await?
        .call("GetText", &(0i32, -1i32))
        .await
        .ok()
}
