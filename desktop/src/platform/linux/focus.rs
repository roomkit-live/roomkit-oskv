//! Return focus to the previous surface using the window manager's own stack.
//! In particular, a native Wayland surface has no X11 window ID to activate.
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::{
    protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

struct Bar {
    connection: RustConnection,
    window: u32,
    user_time: u32,
}

static BAR: OnceLock<Bar> = OnceLock::new();
static RELEASED: Mutex<Option<Instant>> = Mutex::new(None);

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
    let (connection, _) = x11rb::connect(None).ok()?;
    let user_time = connection
        .intern_atom(false, b"_NET_WM_USER_TIME")
        .ok()?
        .reply()
        .ok()?
        .atom;
    BAR.set(Bar {
        connection,
        window,
        user_time,
    })
    .ok()
}

impl Bar {
    fn focus(&self) -> Option<u32> {
        Some(self.connection.get_input_focus().ok()?.reply().ok()?.focus)
    }
    fn release(&self) -> Option<()> {
        if self.focus()? != self.window {
            return None;
        }
        let x = &self.connection;
        x.unmap_window(self.window).ok()?.check().ok()?;
        // A zero user time asks the WM to map without taking focus.
        let _ = x.change_property32(
            PropMode::REPLACE,
            self.window,
            self.user_time,
            AtomEnum::CARDINAL,
            &[0],
        );
        x.map_window(self.window).ok()?.check().ok()
    }
}

pub fn restore(_: Option<i32>) {
    if BAR.get().and_then(Bar::release).is_some() {
        *RELEASED.lock().unwrap() = Some(Instant::now());
    }
}

pub fn front() -> Option<i32> {
    super::current().ok()?;
    // Avoid binding the first frame to the WM's transient focus window.
    if RELEASED
        .lock()
        .ok()?
        .is_some_and(|at| at.elapsed() < Duration::from_millis(120))
    {
        return None;
    }
    let bar = BAR.get()?;
    let target = bar.focus()?;
    (target != bar.window).then(|| super::inspect::identity(target))
}

pub(super) fn supports(symbols: &[i32]) -> Option<bool> {
    use x11rb::connection::Connection;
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
