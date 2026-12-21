//! XWayland can report the same X focus window for two native apps.
//! Track accessible window identities as well, without enabling a screen
//! reader or reading the desktop tree. Only inspect the proposed control.
mod shell;

use crate::platform::hit_test::Labels;
use atspi_connection::{
    AccessibilityConnection,
    common::{
        ObjectRef,
        events::{
            Event, WindowEvents,
            focus::FocusEvent,
            window::{ActivateEvent, DeactivateEvent},
        },
    },
};
use futures_util::StreamExt;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Mutex,
    time::Duration,
};
use tokio::time::error::Elapsed;
use zbus::{Connection, Proxy};

// Time for an application to describe the control under a gesture.
const ANSWER: Duration = Duration::from_millis(55);

#[derive(Default)]
struct Active {
    connection: Option<Connection>,
    shell: Option<ObjectRef>,
    window: Option<ObjectRef>,
    field: Option<ObjectRef>,
}

static ACTIVE: Mutex<Active> = Mutex::new(Active {
    connection: None,
    shell: None,
    window: None,
    field: None,
});

pub(super) async fn observe() -> Option<()> {
    let bus = AccessibilityConnection::new().await.ok()?;
    bus.register_event::<ActivateEvent>().await.ok()?;
    bus.register_event::<DeactivateEvent>().await.ok()?;
    bus.register_event::<FocusEvent>().await.ok()?;
    let stream = bus.event_stream();
    futures_util::pin_mut!(stream);
    attach(bus.connection()).await?;
    while let Some(message) = stream.next().await {
        let Ok(event) = message else { continue };
        let mut active = ACTIVE.lock().ok()?;
        match event {
            Event::Window(WindowEvents::Activate(event)) => {
                active.window = Some(event.item);
                active.field = None;
            }
            Event::Window(WindowEvents::Deactivate(event))
                if Some(&event.item) == active.window.as_ref() =>
            {
                active.window = None;
                active.field = None;
            }
            other => {
                if let Ok(event) = FocusEvent::try_from(other) {
                    active.field = Some(event.item);
                }
            }
        }
    }
    None
}

async fn attach(bus: &Connection) -> Option<()> {
    let portal = super::current().ok()?;
    let stage = tokio::time::timeout(
        Duration::from_millis(300),
        shell::stage(bus, portal.remote.connection()),
    )
    .await
    .ok()
    .flatten();
    timing!("OSKV accessibility · gnome_shell={}", stage.is_some());
    let mut active = ACTIVE.lock().ok()?;
    active.connection = Some(bus.clone());
    active.shell = stage;
    Some(())
}

pub(super) fn reset() {
    *ACTIVE.lock().unwrap() = Active::default();
}

// The shared writer uses this opaque identity for equality only. Keep it
// negative to avoid a collision with OSKV's real process ID.
pub(super) fn identity(xid: u32) -> i32 {
    let mut hash = DefaultHasher::new();
    xid.hash(&mut hash);
    ACTIVE.lock().unwrap().window.hash(&mut hash);
    (hash.finish() as i32) | i32::MIN
}

// `Err` means that the shell did not answer in time.
fn shell_item(point: (u32, u32)) -> Result<Option<shell::Item>, Elapsed> {
    let known = ACTIVE
        .lock()
        .ok()
        .and_then(|active| active.connection.clone().zip(active.shell.clone()))
        .zip(super::current().ok());
    let Some(((bus, stage), portal)) = known else {
        return Ok(None);
    };
    let size = portal.monitor.size;
    crate::runtime().block_on(async {
        tokio::time::timeout(ANSWER, shell::item(&bus, &stage, point, size)).await
    })
}

pub(crate) fn system_item(point: (u32, u32)) -> Option<u64> {
    Some(shell_item(point).ok()??.identity)
}

pub(in crate::platform) fn button_labels(point: (u32, u32)) -> Labels {
    let mut labels = labels(Some(point));
    match shell_item(point) {
        Ok(item) => labels.names.extend(item.map(|item| item.label)),
        Err(_) => labels.answered = false,
    }
    labels
}

pub(in crate::platform) fn focused_labels() -> Labels {
    labels(None)
}

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";

async fn proxy<'a>(
    bus: &'a Connection,
    node: &'a ObjectRef,
    interface: &'static str,
) -> Option<Proxy<'a>> {
    Proxy::new(bus, node.name.as_str(), node.path.as_str(), interface)
        .await
        .ok()
}

async fn child_at(bus: &Connection, parent: &ObjectRef, (x, y): (u32, u32)) -> Option<ObjectRef> {
    let component = proxy(bus, parent, COMPONENT).await?;
    let node: ObjectRef = component
        .call("GetAccessibleAtPoint", &(x as i32, y as i32, 0u32))
        .await
        .ok()?;
    (node.name == parent.name && node != *parent && !node.path.as_str().ends_with("/null"))
        .then_some(node)
}

async fn name(bus: &Connection, node: &ObjectRef) -> Option<String> {
    proxy(bus, node, ACCESSIBLE)
        .await?
        .get_property("Name")
        .await
        .ok()
}

// The application to ask, and where to start. There is none when no active
// window is known to accessibility.
fn target(point: Option<(u32, u32)>) -> Option<(Connection, ObjectRef)> {
    let active = ACTIVE.lock().ok()?;
    let window = active.window.as_ref()?;
    let item = match point {
        Some(_) => window,
        None => active.field.as_ref().filter(|f| f.name == window.name)?,
    };
    Some((active.connection.clone()?, item.clone()))
}

fn labels(point: Option<(u32, u32)>) -> Labels {
    let mut names = Vec::new();
    let Some((bus, start)) = target(point) else {
        return Labels::from(None);
    };
    let answered = crate::runtime()
        .block_on(async {
            tokio::time::timeout(ANSWER, read_names(&bus, start, point, &mut names)).await
        })
        .is_ok();
    Labels { names, answered }
}

async fn read_names(
    bus: &Connection,
    mut target: ObjectRef,
    point: Option<(u32, u32)>,
    names: &mut Vec<String>,
) {
    // Several toolkits report an inner label instead of the button.
    for _ in 0..10 {
        if let Some(point) = point {
            let Some(hit) = child_at(bus, &target, point).await else {
                return;
            };
            target = hit;
        }
        if let Some(label) = name(bus, &target).await {
            names.push(label);
        }
        if point.is_none()
            || names
                .last()
                .is_some_and(|s| crate::confirmation::Observed::from_label(s).is_some())
        {
            return;
        }
    }
}
