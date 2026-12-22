//! XWayland can report the same X focus window for two native apps.
//! Track accessible window identities as well, without enabling a screen
//! reader. Read only the bounds of the windows and the proposed control.
mod accessible;
mod active;
mod control;
mod geometry;
mod shell;

use crate::platform::hit_test::Labels;
use active::{Active, Desktop};
use atspi_connection::{
    AccessibilityConnection,
    common::{
        ObjectRef, State,
        events::{
            Event, ObjectEvents, WindowEvents,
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
use zbus::{Connection, MatchRule, fdo::DBusProxy, message::Type};

// Time for an application to describe the control under a gesture.
const ANSWER: Duration = Duration::from_millis(55);

static ACTIVE: Mutex<Active> = Mutex::new(Active::new());

pub(super) async fn observe() -> Option<()> {
    let bus = AccessibilityConnection::new().await.ok()?;
    bus.register_event::<ActivateEvent>().await.ok()?;
    bus.register_event::<DeactivateEvent>().await.ok()?;
    bus.register_event::<FocusEvent>().await.ok()?;
    register_focus(&bus).await?;
    // The connection delivers no answer while its event queue is full, so ask
    // for the desktop and empty the queue at the same time.
    let connection = bus.connection();
    ACTIVE.lock().ok()?.searching_window = true;
    let search = async {
        find_active(connection).await;
        ACTIVE.lock().ok()?.searching_window = false;
        Some(())
    };
    tokio::join!(find_desktop(connection), search, follow(&bus)).2
}

// No event tells which window was already active before OSKV listened. An
// application that does not answer can own it, so ask again until it does or
// until another window becomes active.
async fn find_active(bus: &Connection) {
    while ACTIVE.lock().is_ok_and(|active| active.searching_window) {
        let (windows, complete) = accessible::active_windows(bus).await;
        if adopt_active(bus, windows).await.is_some() || complete {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn adopt_active(bus: &Connection, windows: Vec<ObjectRef>) -> Option<()> {
    let desktop = shell::process(super::current().ok()?.remote.connection()).await;
    for window in windows {
        let shell = desktop.is_some() && accessible::process(bus, &window).await == desktop;
        if shell || !is_application(bus, &window).await {
            continue;
        }
        let mut active = ACTIVE.lock().ok()?;
        if active.window.is_none() && active.previous.is_none() {
            timing!("OSKV accessibility · active window found");
            active.activate(window);
        }
        return Some(());
    }
    None
}

// GTK, Qt and the browsers no longer send the older focus event. Only ask for
// this one of the many states, which can change at any time.
async fn register_focus(bus: &AccessibilityConnection) -> Option<()> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.a11y.atspi.Event.Object")
        .ok()?
        .member("StateChanged")
        .ok()?
        .arg(0, "focused")
        .ok()?
        .build();
    let registry = &**bus;
    registry
        .register_event("object:state-changed:focused")
        .await
        .ok()?;
    let messages = DBusProxy::new(bus.connection()).await.ok()?;
    messages.add_match_rule(rule).await.ok()
}

async fn follow(bus: &AccessibilityConnection) -> Option<()> {
    let stream = bus.event_stream();
    futures_util::pin_mut!(stream);
    while let Some(message) = stream.next().await {
        let Some(change) = message.ok().and_then(Change::read) else {
            continue;
        };
        if let Change::Activated(node) | Change::Focused(node, true) = &change
            && !is_application(bus.connection(), node).await
        {
            continue;
        }
        let mut active = ACTIVE.lock().ok()?;
        match change {
            Change::Activated(window) => active.activate(window),
            Change::Deactivated(window) => active.deactivate(&window),
            Change::Focused(node, gained) => active.focus(node, gained),
        }
    }
    None
}

enum Change {
    Activated(ObjectRef),
    Deactivated(ObjectRef),
    /// True when the object gets the keyboard, false when it loses it.
    Focused(ObjectRef, bool),
}

impl Change {
    fn read(event: Event) -> Option<Self> {
        Some(match event {
            Event::Window(WindowEvents::Activate(event)) => Self::Activated(event.item),
            Event::Window(WindowEvents::Deactivate(event)) => Self::Deactivated(event.item),
            Event::Object(ObjectEvents::StateChanged(event)) if event.state == State::Focused => {
                Self::Focused(event.item, event.enabled)
            }
            other => Self::Focused(FocusEvent::try_from(other).ok()?.item, true),
        })
    }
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
    *ACTIVE.lock().unwrap() = Active::new();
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
    let mut names = Vec::new();
    let (bus, owner, focused, silent) = {
        let active = ACTIVE.lock().unwrap();
        if active.searching_window || active.searching_focus {
            return Labels {
                names,
                answered: false,
            };
        }
        let Some(bus) = active.connection.clone() else {
            return Labels::from(None);
        };
        let owner = Owner::new(active.window.as_ref(), active.previous.as_ref());
        (bus, owner, active.focused.clone(), active.silent)
    };
    let read = control::read_focused(&bus, &owner, &focused, silent, &mut names);
    let read = crate::runtime().block_on(async { tokio::time::timeout(ANSWER, read).await });
    if let (Ok(None), Owner::Active(window)) = (&read, owner) {
        search_focus(bus, window, focused);
    }
    Labels {
        names,
        answered: matches!(read, Ok(Some(true))),
    }
}

// LibreOffice names a container that does not keep the keyboard.
#[cfg(test)]
pub(super) fn lose_focus_event() {
    let mut active = ACTIVE.lock().unwrap();
    active.focused = active.window.iter().cloned().collect();
}

// A large window takes longer than an answer. The next read uses the result.
fn search_focus(bus: Connection, window: ObjectRef, known: Vec<ObjectRef>) {
    const LIMIT: Duration = Duration::from_secs(2);
    ACTIVE.lock().unwrap().searching_focus = true;
    crate::runtime().spawn(async move {
        let search = accessible::focused_in(&bus, &window);
        let (found, complete) = tokio::time::timeout(LIMIT, search)
            .await
            .unwrap_or_default();
        let mut active = ACTIVE.lock().unwrap();
        active.searching_focus = false;
        // An event that came in the meantime knows better.
        if active.window == Some(window) && active.focused == known {
            active.searched(found, complete);
        }
    });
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
