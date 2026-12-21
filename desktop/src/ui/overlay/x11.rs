//! X11 and XWayland. Keep the window unmapped until it is click-through
//! and unmanaged, so the window manager cannot focus or reposition it.
use super::{Host, Scene};
use eframe::egui::*;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        shape::{ConnectionExt as _, SK},
        xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, Window as Xid},
    },
    rust_connection::RustConnection,
};

const TITLE: &str = "OSKV pointer";

pub(super) struct Window {
    connection: RustConnection,
    root: Xid,
    bar: Xid,
    scale: f32,
    monitors: Vec<Rect>,
    work_area: Option<Rect>,
    mapped: bool,
}

impl Window {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let ctx = &cc.egui_ctx;
        if ctx.embed_viewports() || !crate::platform::local_x11() {
            return None;
        }
        let bar = match cc.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(w) => w.window as Xid,
            RawWindowHandle::Xcb(w) => w.window.get(),
            _ => return None,
        };
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let name = format!("_NET_WM_CM_S{screen}");
        let atom = connection
            .intern_atom(true, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        if atom == 0
            || connection
                .get_selection_owner(atom)
                .ok()?
                .reply()
                .ok()?
                .owner
                == 0
        {
            return None;
        }
        Some(Self {
            connection,
            root,
            bar,
            scale: ctx.pixels_per_point(),
            monitors: Vec::new(),
            work_area: None,
            mapped: false,
        })
    }

    fn property(&self, name: &[u8], offset: u32, length: u32) -> Option<Vec<u32>> {
        let x = &self.connection;
        let atom = x.intern_atom(true, name).ok()?.reply().ok()?.atom;
        if atom == 0 {
            return None;
        }
        let reply = x
            .get_property(false, self.root, atom, AtomEnum::CARDINAL, offset, length)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect())
    }

    // EWMH reserves space for desktop panels separately on each workspace.
    fn work_area(&self) -> Option<Rect> {
        let desktop = self
            .property(b"_NET_CURRENT_DESKTOP", 0, 1)?
            .first()
            .copied()?;
        let values = self.property(b"_NET_WORKAREA", desktop.checked_mul(4)?, 4)?;
        let [x, y, width, height] = values.as_slice() else {
            return None;
        };
        Some(Rect::from_min_size(
            pos2(*x as i32 as f32, *y as i32 as f32) / self.scale,
            vec2(*width as f32, *height as f32) / self.scale,
        ))
    }

    fn monitors(&self) -> Vec<Rect> {
        let Some(reply) = self
            .connection
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|r| r.reply().ok())
        else {
            return Vec::new();
        };
        reply
            .monitors
            .iter()
            .map(|m| {
                Rect::from_min_size(
                    pos2(m.x as f32, m.y as f32) / self.scale,
                    vec2(m.width as f32, m.height as f32) / self.scale,
                )
            })
            .collect()
    }

    // eframe only gives us the main window handle. All winit windows
    // share its X client ID, outside the server's resource ID mask.
    fn viewport(&self) -> Option<Xid> {
        let x = &self.connection;
        let client_mask = !x.setup().resource_id_mask;
        let children = x.query_tree(self.root).ok()?.reply().ok()?.children;
        children.into_iter().rev().find(|&id| {
            if id == self.bar || (id ^ self.bar) & client_mask != 0 {
                return false;
            }
            x.get_property(false, id, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 64)
                .ok()
                .and_then(|reply| reply.reply().ok())
                .is_some_and(|name| name.value == TITLE.as_bytes())
        })
    }

    fn prepare(&self) -> Option<()> {
        let id = self.viewport()?;
        let x = &self.connection;
        if !x
            .shape_get_rectangles(id, SK::INPUT)
            .ok()?
            .reply()
            .ok()?
            .rectangles
            .is_empty()
        {
            return None;
        }
        x.change_window_attributes(
            id,
            &ChangeWindowAttributesAux::new().override_redirect(1u32),
        )
        .ok()?
        .check()
        .ok()
    }
}

impl Host for Window {
    fn refresh(&mut self, ctx: &Context) {
        let scale = ctx.pixels_per_point();
        if !self.mapped || self.scale != scale {
            self.scale = scale;
            self.monitors = self.monitors();
            self.work_area = self.work_area();
            if self.monitors.is_empty()
                && let Some(size) = ctx.input(|i| i.viewport().monitor_size)
            {
                self.monitors.push(Rect::from_min_size(Pos2::ZERO, size));
            }
        }
    }

    fn mouse(&self) -> Option<Pos2> {
        let mouse = self
            .connection
            .query_pointer(self.root)
            .ok()?
            .reply()
            .ok()?;
        mouse
            .same_screen
            .then(|| pos2(mouse.root_x as f32, mouse.root_y as f32) / self.scale)
    }

    fn area(&self, tip: Pos2) -> Option<Rect> {
        let monitor = self
            .monitors
            .iter()
            .find(|r| r.contains(tip))
            .or_else(|| self.monitors.first())?;
        let area = self
            .work_area
            .map(|area| area.intersect(*monitor))
            .filter(|area| area.width() >= 240. && area.height() >= 200.);
        Some(area.unwrap_or(*monitor))
    }

    fn hide(&mut self) {
        // eframe drops an immediate viewport when it is no longer requested.
        self.mapped = false;
    }

    fn present(&mut self, ctx: &Context, scene: Scene) -> bool {
        let builder = ViewportBuilder::default()
            .with_title(TITLE)
            .with_window_type(X11WindowType::Tooltip)
            .with_visible(false)
            .with_active(false)
            .with_always_on_top()
            .with_mouse_passthrough(true)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_inner_size(scene.frame.size())
            .with_position(scene.frame.min);
        ctx.show_viewport_immediate(ViewportId::from_hash_of(TITLE), builder, |ctx, class| {
            if class == ViewportClass::Embedded {
                return false;
            }
            if !self.mapped {
                if self.prepare().is_none() {
                    return false;
                }
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                self.mapped = true;
            }
            scene.paint(&ctx.layer_painter(LayerId::background()));
            true
        })
    }
}
