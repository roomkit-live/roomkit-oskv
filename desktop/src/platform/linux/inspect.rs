//! XWayland can report the same X focus window for two native apps.
//! Track accessible window identities as well, without enabling a screen
//! reader. Read only the bounds of the windows and the proposed control.
mod accessible;
mod control;
mod geometry;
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
use control::{Owner, Scene, Windows};
use futures_util::StreamExt;
use shell::Shell;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Mutex,
    time::Duration,
};
use tokio::time::error::Elapsed;
use zbus::Connection;

// Time for an application to describe the control under a gesture.
const ANSWER: Duration = Duration::from_millis(55);

#[derive(Clone, Default)]
enum Desktop {
    #[default]
    Other,
    Searching,
    Gnome(Shell),
}

impl Desktop {
    fn shell(&self) -> Option<&Shell> {
        match self {
            Self::Gnome(shell) => Some(shell),
            Self::Other | Self::Searching => None,
        }
    }
}

#[derive(Default)]
struct Active {
    connection: Option<Connection>,
    desktop: Desktop,
    window: Option<ObjectRef>,
    // The window that was active before. GTK 3 deactivates a window while one
    // of its menus is open.
    previous: Option<ObjectRef>,
    field: Option<ObjectRef>,
}

static ACTIVE: Mutex<Active> = Mutex::new(Active {
    connection: None,
    desktop: Desktop::Other,
    window: None,
    previous: None,
    field: None,
});

pub(super) async fn observe() -> Option<()> {
    let bus = AccessibilityConnection::new().await.ok()?;
    bus.register_event::<ActivateEvent>().await.ok()?;
    bus.register_event::<DeactivateEvent>().await.ok()?;
    bus.register_event::<FocusEvent>().await.ok()?;
    // The connection delivers no answer while its event queue is full, so ask
    // for the desktop and empty the queue at the same time.
    tokio::join!(find_desktop(bus.connection()), follow(&bus)).1
}

async fn follow(bus: &AccessibilityConnection) -> Option<()> {
    let stream = bus.event_stream();
    futures_util::pin_mut!(stream);
    while let Some(message) = stream.next().await {
        let Ok(event) = message else { continue };
        if let Event::Window(WindowEvents::Activate(event)) = &event
            && !is_application(bus.connection(), &event.item).await
        {
            continue;
        }
        let mut active = ACTIVE.lock().ok()?;
        match event {
            Event::Window(WindowEvents::Activate(event)) => {
                active.window = Some(event.item);
                active.previous = None;
                active.field = None;
            }
            Event::Window(WindowEvents::Deactivate(event))
                if Some(&event.item) == active.window.as_ref() =>
            {
                active.previous = active.window.take();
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

// Neither OSKV nor the process that draws the title bars of X11 windows for
// Mutter can own the control under a gesture.
async fn is_application(bus: &Connection, window: &ObjectRef) -> bool {
    let read = async {
        futures_util::join!(
            accessible::process(bus, window),
            accessible::application_name(bus, window)
        )
    };
    let Ok((process, name)) = tokio::time::timeout(ANSWER, read).await else {
        return true;
    };
    process != Some(std::process::id()) && name.as_deref() != Some("mutter-x11-frames")
}

async fn find_desktop(bus: &Connection) -> Option<()> {
    let portal = super::current().ok()?;
    let process = shell::process(portal.remote.connection()).await;
    {
        let mut active = ACTIVE.lock().ok()?;
        active.connection = Some(bus.clone());
        active.desktop = process.map_or(Desktop::Other, |_| Desktop::Searching);
    }
    let process = process?;
    loop {
        let search = tokio::time::timeout(Duration::from_secs(5), Shell::find(bus, process));
        let found = search.await.ok().flatten();
        timing!(
            "OSKV accessibility · gnome_shell={} windows={}",
            found.is_some(),
            found.as_ref().is_some_and(Shell::knows_windows)
        );
        if let Some(shell) = found {
            ACTIVE.lock().ok()?.desktop = Desktop::Gnome(shell);
            return Some(());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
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
        .and_then(|active| {
            active
                .connection
                .clone()
                .zip(active.desktop.shell().cloned())
        })
        .zip(super::current().ok());
    let Some(((bus, shell), portal)) = known else {
        return Ok(None);
    };
    let size = portal.monitor.size;
    crate::runtime()
        .block_on(async { tokio::time::timeout(ANSWER, shell.item(&bus, point, size)).await })
}

pub(crate) fn system_item(point: (u32, u32)) -> Option<u64> {
    Some(shell_item(point).ok()??.identity)
}

pub(in crate::platform) fn button_labels(point: (u32, u32)) -> Labels {
    let mut labels = control_labels(point).unwrap_or_else(|| Labels::from(None));
    match shell_item(point) {
        Ok(item) => labels.names.extend(item.map(|item| item.label)),
        Err(_) => labels.answered = false,
    }
    labels
}

pub(in crate::platform) fn focused_labels() -> Labels {
    focused_name().unwrap_or_else(|| Labels::from(None))
}

fn control_labels((x, y): (u32, u32)) -> Option<Labels> {
    let monitor = super::current().ok()?.monitor;
    let (bus, desktop, owner) = {
        let state = ACTIVE.lock().ok()?;
        let owner = Owner::new(state.window.as_ref(), state.previous.as_ref());
        (state.connection.clone()?, state.desktop.clone(), owner)
    };
    if matches!(desktop, Desktop::Searching) {
        return Some(Labels {
            names: Vec::new(),
            answered: false,
        });
    }
    let own = super::display::own_surfaces(&monitor);
    let point = (x as i32, y as i32);
    let mut names = Vec::new();
    let read = async {
        let shell = desktop.shell();
        let windows = match shell {
            Some(shell) => shell.windows(&bus, &monitor, &own).await,
            None => Windows::Unsupported,
        };
        let scene = Scene {
            bus: &bus,
            shell: shell.map(|shell| &shell.stage),
            owner,
            point,
        };
        scene.read(windows, &mut names).await
    };
    let answered = crate::runtime()
        .block_on(async { tokio::time::timeout(ANSWER, read).await })
        .unwrap_or(false);
    Some(Labels { names, answered })
}

fn focused_name() -> Option<Labels> {
    let (bus, field) = {
        let state = ACTIVE.lock().ok()?;
        let window = state.window.as_ref()?;
        let field = state.field.as_ref().filter(|f| f.name == window.name)?;
        (state.connection.clone()?, field.clone())
    };
    let answer = crate::runtime()
        .block_on(async { tokio::time::timeout(ANSWER, accessible::name(&bus, &field)).await });
    Some(Labels {
        answered: answer.is_ok(),
        names: answer.ok().flatten().into_iter().collect(),
    })
}
