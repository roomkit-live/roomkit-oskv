//! Win32. Transparent egui viewports above every ordinary window. They let
//! clicks through and are shown without activation. While a request reads
//! frames, the capture reader also excludes them from OSKV's screenshots.
use super::{Host, Scene};
use eframe::egui::*;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, POINT},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetCursorPos, GetWindowLongW, GetWindowTextW,
            GetWindowThreadProcessId, HWND_TOPMOST, LWA_COLORKEY, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
    core::BOOL,
};

const POINTER: &str = "OSKV pointer";
const REPLY: &str = "OSKV reply";

#[derive(Default)]
struct Surface {
    mapped: bool,
    // Out of Alt+Tab and never activated, once winit has shown it.
    styled: bool,
}

pub(super) struct Window {
    scale: f32,
    pointer: Surface,
    reply: Surface,
    stacked: bool,
}

impl Window {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let ctx = &cc.egui_ctx;
        if ctx.embed_viewports() {
            return None;
        }
        Some(Self {
            scale: ctx.pixels_per_point(),
            pointer: Surface::default(),
            reply: Surface::default(),
            stacked: false,
        })
    }
}

impl Host for Window {
    fn refresh(&mut self, ctx: &Context) {
        self.scale = ctx.pixels_per_point();
    }

    fn mouse(&self) -> Option<Pos2> {
        let mut point = POINT::default();
        // SAFETY: the pointer refers to a local POINT during the call.
        unsafe { GetCursorPos(&raw mut point) }.ok()?;
        Some(pos2(point.x as f32, point.y as f32) / self.scale)
    }

    fn area(&self, tip: Pos2) -> Option<Rect> {
        let tip = tip * self.scale;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: GetMonitorInfoW writes only to the initialized structure.
        unsafe {
            let monitor = MonitorFromPoint(
                POINT {
                    x: tip.x as i32,
                    y: tip.y as i32,
                },
                MONITOR_DEFAULTTONEAREST,
            );
            GetMonitorInfoW(monitor, &raw mut info)
                .as_bool()
                .then_some(())?;
        }
        // The work area excludes the taskbar.
        let work = info.rcWork;
        Some(Rect::from_min_max(
            pos2(work.left as f32, work.top as f32) / self.scale,
            pos2(work.right as f32, work.bottom as f32) / self.scale,
        ))
    }

    fn present(&mut self, ctx: &Context, pointer: Option<Scene>, reply: Option<Scene>) -> bool {
        let shown = reply
            .as_ref()
            .is_none_or(|s| show(ctx, REPLY, s, &mut self.reply))
            && pointer
                .as_ref()
                .is_none_or(|s| show(ctx, POINTER, s, &mut self.pointer));
        let both = reply.is_some() && pointer.is_some();
        if both && self.reply.styled && self.pointer.styled && !self.stacked {
            // Keep the pointer above a reply that opened after it.
            raise(POINTER);
            self.stacked = true;
        }
        self.stacked &= both;
        if reply.is_none() {
            self.reply = Surface::default();
        }
        if pointer.is_none() {
            self.pointer = Surface::default();
        }
        shown
    }

    fn hide(&mut self) {
        // eframe drops an immediate viewport when it is no longer requested.
        self.pointer = Surface::default();
        self.reply = Surface::default();
        self.stacked = false;
    }
}

fn show(ctx: &Context, title: &str, scene: &Scene, surface: &mut Surface) -> bool {
    let builder = ViewportBuilder::default()
        .with_title(title)
        .with_visible(false)
        .with_active(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_mouse_passthrough(true)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_inner_size(scene.frame.size())
        .with_position(scene.frame.min);
    let mapped = surface.mapped;
    let shown =
        ctx.show_viewport_immediate(ViewportId::from_hash_of(title), builder, |ctx, class| {
            if class == ViewportClass::Embedded {
                return false;
            }
            if !mapped {
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            }
            scene.paint(&ctx.layer_painter(LayerId::background()));
            true
        });
    if shown && mapped && !surface.styled {
        surface.styled = style(title).is_some();
    }
    surface.mapped = shown;
    shown
}

// One of the top-level windows of this thread, by title.
fn find(title: &str) -> Option<HWND> {
    struct Search<'a> {
        title: &'a str,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `find` passes a live Search for the whole enumeration.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut text = [0u16; 32];
        // eframe creates its viewports on this thread. GetWindowTextW sends a
        // message to a window of another thread and would wait for it.
        // SAFETY: the buffer length bounds the write.
        let length = unsafe {
            if GetWindowThreadProcessId(window, None) != GetCurrentThreadId() {
                return BOOL(1);
            }
            GetWindowTextW(window, &mut text)
        };
        let length = usize::try_from(length).unwrap_or(0);
        if String::from_utf16_lossy(&text[..length]) == search.title {
            search.found = Some(window);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut search = Search { title, found: None };
    // SAFETY: the callback only runs during this call and receives `search`.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM((&raw mut search) as isize)) };
    search.found
}

// winit rewrites the extended style when it changes its own flags, which
// it no longer does once the window is visible.
fn style(title: &str) -> Option<()> {
    let window = find(title)?;
    // SAFETY: the window belongs to this process. Only style bits are added.
    unsafe {
        let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
        let wanted = style | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        if wanted != style {
            SetWindowLongW(window, GWL_EXSTYLE, wanted as i32);
        }
        // Mouse passthrough makes the window layered, and Windows hides a
        // layered window until its attributes are set. A layered window also
        // ignores the alpha of the OpenGL frame, so the transparent clear
        // color becomes the color key. Translucent pixels render darker.
        if style & WS_EX_LAYERED.0 != 0 {
            SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_COLORKEY).ok()?;
        }
    }
    Some(())
}

fn raise(title: &str) {
    if let Some(window) = find(title) {
        // SAFETY: the window belongs to this process. Z-order only.
        let _ = unsafe {
            SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }
}
