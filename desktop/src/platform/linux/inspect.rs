//! XWayland can report the same X focus window for two native apps.
//! Track accessible window identities as well, without enabling a screen
//! reader or reading the desktop tree. Only inspect the proposed control.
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

#[derive(Default)]
struct Active {
    connection: Option<zbus::Connection>,
    window: Option<ObjectRef>,
    field: Option<ObjectRef>,
}

static ACTIVE: Mutex<Active> = Mutex::new(Active {
    connection: None,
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
    ACTIVE.lock().ok()?.connection = Some(bus.connection().clone());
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

pub(crate) fn button_labels(point: (u32, u32)) -> Option<Vec<String>> {
    labels(Some(point))
}

pub(crate) fn focused_labels() -> Option<Vec<String>> {
    labels(None)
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
                    let hit: ObjectRef = zbus::Proxy::new(
                        &bus,
                        target.name.as_str(),
                        target.path.as_str(),
                        "org.a11y.atspi.Component",
                    )
                    .await
                    .ok()?
                    .call("GetAccessibleAtPoint", &(x as i32, y as i32, 0u32))
                    .await
                    .ok()?;
                    if hit == target
                        || hit.name != target.name
                        || hit.path.as_str().ends_with("/null")
                    {
                        break;
                    }
                    target = hit;
                }
                let proxy = zbus::Proxy::new(
                    &bus,
                    target.name.as_str(),
                    target.path.as_str(),
                    "org.a11y.atspi.Accessible",
                )
                .await
                .ok()?;
                if let Ok(label) = proxy.get_property::<String>("Name").await {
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
