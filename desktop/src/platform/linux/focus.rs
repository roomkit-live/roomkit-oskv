//! Return focus to the previous surface using the window manager's own stack.
//! In particular, a native Wayland surface has no X11 window ID to activate.
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::{
    connection::Connection,
    properties::WmHints,
    protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask, MapState},
    rust_connection::RustConnection,
};

x11rb::atom_manager! {
    Atoms: AtomCookies {
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
    }
}

struct Bar {
    connection: RustConnection,
    window: u32,
    root: u32,
    atoms: Atoms,
    handoff: Mutex<Option<Handoff>>,
}

struct Handoff {
    started: Instant,
    hints: WmHints,
}

static BAR: OnceLock<Bar> = OnceLock::new();

pub(super) fn available() -> bool {
    BAR.get().is_some()
}

pub fn register(cc: &eframe::CreationContext<'_>) -> Option<()> {
    let window = match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(w) => w.window as u32,
        RawWindowHandle::Xcb(w) => w.window.get(),
        _ => return None,
    };
    attach(window)
}

pub(super) fn attach(window: u32) -> Option<()> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let atoms = Atoms::new(&connection).ok()?.reply().ok()?;
    BAR.set(Bar {
        connection,
        window,
        root,
        atoms,
        handoff: Mutex::new(None),
    })
    .ok()
}

impl Bar {
    fn focus(&self) -> Option<u32> {
        Some(self.connection.get_input_focus().ok()?.reply().ok()?.focus)
    }

    fn release(&self) -> Option<()> {
        let mut pending = self.handoff.lock().ok()?;
        if pending.is_some() || self.focus()? != self.window {
            return None;
        }
        // A zero _NET_WM_USER_TIME makes GNOME treat this as a denied
        // activation and announce "OSKV is ready". Explicitly decline focus
        // on this map, preserving the other window manager hints.
        let x = &self.connection;
        let hints = WmHints::get(x, self.window)
            .ok()?
            .reply()
            .ok()?
            .unwrap_or_default();
        WmHints {
            input: Some(false),
            ..hints
        }
        .set(x, self.window)
        .ok()?
        .check()
        .ok()?;
        *pending = Some(Handoff {
            started: Instant::now(),
            hints,
        });
        x.unmap_window(self.window).ok()?.check().ok()?;
        x.map_window(self.window).ok()?.check().ok()?;
        self.restore_level()
    }

    // Withdrawing the bar clears its always-on-top state. Request the
    // original level without activating the window.
    fn restore_level(&self) -> Option<()> {
        const ADD: u32 = 1;
        const APPLICATION: u32 = 1;
        let event = ClientMessageEvent::new(
            32,
            self.window,
            self.atoms._NET_WM_STATE,
            [ADD, self.atoms._NET_WM_STATE_ABOVE, 0, APPLICATION, 0],
        );
        self.connection
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )
            .ok()?
            .check()
            .ok()
    }

    fn settle(&self) -> Option<()> {
        let mut pending = self.handoff.lock().ok()?;
        let Some(handoff) = pending.as_ref() else {
            return Some(());
        };
        // MapWindow is asynchronous. Avoid the WM's transient focus window
        // and wait for the bar to be visible before enabling typing again.
        if handoff.started.elapsed() < Duration::from_millis(120) {
            return None;
        }
        let x = &self.connection;
        let attributes = x.get_window_attributes(self.window).ok()?.reply().ok()?;
        if attributes.map_state != MapState::VIEWABLE {
            return None;
        }
        let mut hints = handoff.hints;
        hints.input.get_or_insert(true);
        hints.set(x, self.window).ok()?.check().ok()?;
        *pending = None;
        Some(())
    }
}

pub fn restore(_: Option<i32>) {
    if BAR.get().and_then(Bar::release).is_some() {
        timing!("OSKV focus · bar remapped without activation");
    }
}

pub fn front() -> Option<i32> {
    let bar = BAR.get()?;
    bar.settle()?;
    super::current().ok()?;
    let target = bar.focus()?;
    (target != bar.window).then(|| super::inspect::identity(target))
}

pub(super) fn supports(symbols: &[i32]) -> Option<bool> {
    let x = &BAR.get()?.connection;
    let keys = x.setup();
    let count = keys
        .max_keycode
        .checked_sub(keys.min_keycode)?
        .checked_add(1)?;
    let map = x
        .get_keyboard_mapping(keys.min_keycode, count)
        .ok()?
        .reply()
        .ok()?;
    Some(
        symbols
            .iter()
            .all(|&key| map.keysyms.contains(&(key as u32))),
    )
}

pub fn focused_pid() -> Option<i32> {
    front()
}
