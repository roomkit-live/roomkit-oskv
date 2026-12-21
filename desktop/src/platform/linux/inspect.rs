//! XWayland can report the same X focus window for two native apps.
//! Track accessible window identities as well, without enabling a screen
//! reader or reading the desktop tree. Only inspect the proposed control.
mod shell;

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
use zbus::{Connection, Proxy};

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

fn shell_item(point: (u32, u32)) -> Option<shell::Item> {
    let (bus, stage) = {
        let active = ACTIVE.lock().ok()?;
        (active.connection.clone()?, active.shell.clone()?)
    };
    let size = super::current().ok()?.monitor.size;
    crate::runtime().block_on(async {
        tokio::time::timeout(
            Duration::from_millis(55),
            shell::item(&bus, &stage, point, size),
        )
        .await
        .ok()
        .flatten()
    })
}

pub(crate) fn system_item(point: (u32, u32)) -> Option<u64> {
    Some(shell_item(point)?.identity)
}

pub(crate) fn button_labels(point: (u32, u32)) -> Option<Vec<String>> {
    let mut labels = labels(Some(point));
    if let Some(item) = shell_item(point) {
        labels.get_or_insert_default().push(item.label);
    }
    labels
}

pub(crate) fn focused_labels() -> Option<Vec<String>> {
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

fn labels(point: Option<(u32, u32)>) -> Option<Vec<String>> {
    let (bus, mut target) = {
        let active = ACTIVE.lock().ok()?;
        let window = active.window.as_ref()?;
        let item = match point {
            Some(_) => window,
            None => active.field.as_ref().filter(|f| f.name == window.name)?,
        };
        (active.connection.clone()?, item.clone())
    };
    crate::runtime().block_on(async {
        tokio::time::timeout(Duration::from_millis(55), async {
            let mut labels = Vec::new();
            // Several toolkits report an inner label instead of the button.
            for _ in 0..10 {
                if let Some((x, y)) = point {
                    let Some(hit) = child_at(&bus, &target, (x, y)).await else {
                        break;
                    };
                    target = hit;
                }
                if let Some(label) = name(&bus, &target).await {
                    labels.push(label);
                }
                if point.is_none()
                    || labels
                        .last()
                        .is_some_and(|s| crate::confirmation::Observed::from_label(s).is_some())
                {
                    break;
                }
            }
            Some(labels)
        })
        .await
        .ok()
        .flatten()
    })
}
