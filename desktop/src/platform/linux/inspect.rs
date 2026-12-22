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
    // What has the keyboard, at most one object for each application. The
    // events of two applications can arrive in any order.
    focused: Vec<ObjectRef>,
    // The active window was searched, and it does not tell what has the
    // keyboard. WebKit shows a page from another process.
    silent: bool,
    // OSKV is still looking for the window that was active before it listened.
    searching_window: bool,
    // Or for what has the keyboard in the active window.
    searching_focus: bool,
}

impl Active {
    fn activate(&mut self, window: ObjectRef) {
        self.searching_window = false;
        self.silent = false;
        // GTK 4 reports the focused object before its window.
        self.focused.retain(|node| node.name == window.name);
        self.previous = None;
        self.window = Some(window);
    }

    fn deactivate(&mut self, window: &ObjectRef) {
        if self.window.as_ref() == Some(window) {
            self.previous = self.window.take();
        }
    }

    fn focus(&mut self, node: ObjectRef, gained: bool) {
        if self.owns(&node) {
            self.silent = false;
        }
        self.focused
            .retain(|other| *other != node && !(gained && other.name == node.name));
        if gained {
            self.focused.push(node);
        }
    }

    // The active window was searched, completely or not.
    fn searched(&mut self, found: Option<ObjectRef>, complete: bool) {
        let known = found.as_ref().is_some_and(|node| self.owns(node));
        if let Some(node) = found {
            self.focus(node, true);
        }
        self.silent = complete && !known;
    }

    fn owns(&self, node: &ObjectRef) -> bool {
        let window = self.window.as_ref();
        window.is_some_and(|window| window.name == node.name)
    }
}

static ACTIVE: Mutex<Active> = Mutex::new(Active {
    connection: None,
    desktop: Desktop::Other,
    window: None,
    previous: None,
    focused: Vec::new(),
    silent: false,
    searching_window: false,
    searching_focus: false,
});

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

#[cfg(test)]
mod tests {
    use super::*;

    fn object(application: &str, path: &str) -> ObjectRef {
        ObjectRef {
            name: application.try_into().unwrap(),
            path: path.try_into().unwrap(),
        }
    }

    #[test]
    fn the_focus_of_an_application_survives_its_own_window_events() {
        let window = object(":1.5", "/window");
        let [button, field] = ["/button", "/field"].map(|path| object(":1.5", path));
        let mut active = Active {
            searching_window: true,
            ..Active::default()
        };
        // GTK 4 reports the focused object before its window, GTK 3 after it.
        active.focus(button.clone(), true);
        active.activate(window.clone());
        assert_eq!(active.focused, std::slice::from_ref(&button));
        assert!(!active.searching_window);

        active.focus(field.clone(), true);
        active.focus(button, false);
        assert_eq!(active.focused, std::slice::from_ref(&field));

        // GTK 3 deactivates the window of an open menu.
        active.deactivate(&window);
        assert_eq!((active.window, active.previous), (None, Some(window)));
        assert_eq!(active.focused, [field]);
    }

    #[test]
    fn a_silent_window_can_tell_its_focus_again() {
        let mut active = Active::default();
        active.activate(object(":1.5", "/window"));
        active.searched(None, false);
        assert!(!active.silent, "the search was not complete");
        active.searched(None, true);
        assert!(active.silent);

        // WebKit shows a page from another process.
        active.focus(object(":1.9", "/link"), true);
        assert!(active.silent);
        active.focus(object(":1.5", "/button"), true);
        assert!(!active.silent);

        active.searched(None, true);
        active.activate(object(":1.6", "/window"));
        assert!(!active.silent);
    }

    #[test]
    fn the_next_window_does_not_keep_the_focus_of_another_application() {
        let mut active = Active::default();
        active.activate(object(":1.5", "/window"));
        active.focus(object(":1.5", "/button"), true);
        active.activate(object(":1.6", "/window"));
        assert!(active.focused.is_empty());
    }
}
