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
    protocol::xproto::{
        AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask,
        GetKeyboardMappingReply, MapState, PropMode,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

x11rb::atom_manager! {
    Atoms: AtomCookies {
        _NET_ACTIVE_WINDOW,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_NORMAL,
    }
}

pub(super) struct Bar {
    pub connection: RustConnection,
    pub window: u32,
    pub root: u32,
    atoms: Atoms,
    handoff: Mutex<Option<Handoff>>,
    panel: Option<Mutex<bool>>,
}

struct Handoff {
    started: Instant,
    hints: WmHints,
}

static BAR: OnceLock<Bar> = OnceLock::new();

// Who asks, in requests to the window manager.
const APPLICATION: u32 = 1;

pub(super) fn bar() -> Option<&'static Bar> {
    BAR.get()
}

pub(super) fn available() -> bool {
    BAR.get().is_some()
}

pub fn register(cc: &eframe::CreationContext<'_>, start_in_bar: bool) -> Option<()> {
    let window = match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(w) => w.window as u32,
        RawWindowHandle::Xcb(w) => w.window.get(),
        _ => return None,
    };
    attach(window)?;
    let bar = BAR.get()?;
    // Eframe maps the window after its first paint. Keep the previous app
    // active on launch so the first microphone click needs no handoff.
    if start_in_bar && bar.panel.is_some() {
        bar.decline_activation()?;
    }
    Some(())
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
        panel: super::gnome().then(|| Mutex::new(false)),
    })
    .ok()
}

impl Bar {
    // A normal XWayland window with WM_HINTS.input=false can still take
    // keyboard focus away from Wayland clients on click. GNOME delivers
    // clicks to a dock without changing the active window.
    fn voice_panel(&self, enabled: bool) -> Option<()> {
        let mut panel = self.panel.as_ref()?.lock().ok()?;
        if *panel == enabled {
            return Some(());
        }
        // The WM can constrain a normal window to the work area. Keep its
        // visible origin when the panel becomes exempt from that constraint.
        if enabled {
            self.keep_origin()?;
        }
        let kind = if enabled {
            self.atoms._NET_WM_WINDOW_TYPE_DOCK
        } else {
            self.atoms._NET_WM_WINDOW_TYPE_NORMAL
        };
        self.connection
            .change_property32(
                PropMode::REPLACE,
                self.window,
                self.atoms._NET_WM_WINDOW_TYPE,
                AtomEnum::ATOM,
                &[kind],
            )
            .ok()?
            .check()
            .ok()?;
        *panel = enabled;
        timing!("OSKV focus · voice_panel={enabled}");
        Some(())
    }

    fn keep_origin(&self) -> Option<()> {
        let pos = self
            .connection
            .translate_coordinates(self.window, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let bounds = ConfigureWindowAux::new()
            .x(i32::from(pos.dst_x))
            .y(i32::from(pos.dst_y));
        self.connection
            .configure_window(self.window, &bounds)
            .ok()?
            .check()
            .ok()
    }

    fn focus(&self) -> Option<u32> {
        Some(self.connection.get_input_focus().ok()?.reply().ok()?.focus)
    }

    fn decline_activation(&self) -> Option<()> {
        let mut pending = self.handoff.lock().ok()?;
        if pending.is_some() {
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
        Some(())
    }

    fn release(&self) -> Option<()> {
        if self.focus()? != self.window {
            return None;
        }
        self.decline_activation()?;
        let x = &self.connection;
        x.unmap_window(self.window).ok()?.check().ok()?;
        x.map_window(self.window).ok()?.check().ok()?;
        self.restore_level()
    }

    // Withdrawing the bar clears its always-on-top state. Request the
    // original level without activating the window.
    fn restore_level(&self) -> Option<()> {
        const ADD: u32 = 1;
        self.ask_window_manager(
            self.atoms._NET_WM_STATE,
            [ADD, self.atoms._NET_WM_STATE_ABOVE, 0, APPLICATION, 0],
        )
    }

    // Winit does not notice that the bar lost the focus when it was remapped,
    // so eframe drops its own request. The prompt would show Tab and Esc while
    // both keys still go to the application underneath.
    fn activate(&self) -> Option<()> {
        self.ask_window_manager(
            self.atoms._NET_ACTIVE_WINDOW,
            [APPLICATION, x11rb::CURRENT_TIME, 0, 0, 0],
        )
    }

    fn ask_window_manager(&self, request: u32, data: [u32; 5]) -> Option<()> {
        let event = ClientMessageEvent::new(32, self.window, request, data);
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

pub fn voice_panel(enabled: bool) {
    if let Some(bar) = BAR.get() {
        bar.voice_panel(enabled);
    }
}

pub fn restore(_: Option<i32>) {
    if BAR.get().and_then(Bar::release).is_some() {
        timing!("OSKV focus · bar remapped without activation");
    }
}

/// Give the keyboard to an approval prompt.
pub fn take_focus() -> bool {
    BAR.get().and_then(Bar::activate).is_some()
}

/// Whether the prompt really has the keyboard. See `Bar::activate`.
pub fn has_keyboard() -> Option<bool> {
    let bar = BAR.get()?;
    Some(bar.focus() == Some(bar.window))
}

pub fn front() -> Option<i32> {
    let bar = BAR.get()?;
    bar.settle()?;
    super::current().ok()?;
    let target = bar.focus()?;
    (target != bar.window).then(|| super::inspect::identity(target))
}

fn keyboard(x: &RustConnection) -> Option<GetKeyboardMappingReply> {
    let keys = x.setup();
    let count = keys
        .max_keycode
        .checked_sub(keys.min_keycode)?
        .checked_add(1)?;
    x.get_keyboard_mapping(keys.min_keycode, count)
        .ok()?
        .reply()
        .ok()
}

/// Whether X11 sees this key down. XWayland only knows the keyboard while one
/// of its windows has the focus.
pub fn key_held(symbol: u32) -> Option<bool> {
    let x = &BAR.get()?.connection;
    let map = keyboard(x)?;
    let down = x.query_keymap().ok()?.reply().ok()?.keys;
    let width = usize::from(map.keysyms_per_keycode).max(1);
    Some(
        map.keysyms
            .chunks(width)
            .zip(usize::from(x.setup().min_keycode)..)
            .any(|(symbols, code)| {
                symbols.contains(&symbol) && down[code / 8] & (1 << (code % 8)) != 0
            }),
    )
}

pub(super) fn supports(symbols: &[i32]) -> Option<bool> {
    let map = keyboard(&BAR.get()?.connection)?;
    Some(
        symbols
            .iter()
            .all(|&key| map.keysyms.contains(&(key as u32))),
    )
}

pub fn focused_pid() -> Option<i32> {
    front()
}
