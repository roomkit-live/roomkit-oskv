//! Win32. Two layered windows above every ordinary window. They let clicks
//! through, never activate and show each pixel with its own transparency.
//! While a request reads frames, the capture reader also excludes them from
//! OSKV's screenshots.
mod draw;
mod text;

use super::{Host, Scene};
use crate::cause::note;
use draw::{Image, Renderer};
use eframe::egui::*;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, SIZE},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
            MONITORINFO, MonitorFromPoint,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetCursorPos, HWND_TOPMOST, SW_HIDE, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, ULW_ALPHA,
            UpdateLayeredWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
    core::{Result, w},
};

/// One window and the scene it shows. winit's event loop on the same thread
/// dispatches its messages.
struct Surface {
    window: HWND,
    image: Option<Image>,
    shown: Option<(Scene, f32)>,
}

impl Surface {
    fn new() -> Result<Self> {
        // SAFETY: a predefined class and no parent, menu or creation data.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }?;
        Ok(Self {
            window,
            image: None,
            shown: None,
        })
    }

    fn hide(&mut self) {
        if self.shown.take().is_some() {
            // SAFETY: the window belongs to this thread.
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    /// True if the window opened above the others.
    fn show(&mut self, renderer: &Renderer, scene: Scene, scale: f32) -> Result<bool> {
        let shown = Some((scene, scale));
        if self.shown == shown {
            return Ok(false);
        }
        let Some((scene, _)) = &shown else {
            return Ok(false);
        };
        let origin = scene.frame.min * scale;
        let size = scene.frame.size() * scale;
        let size = (size.x.ceil() as i32, size.y.ceil() as i32);
        let image = match self.image.take().filter(|image| image.size == size) {
            Some(image) => image,
            None => Image::new(size)?,
        };
        renderer.draw(scene, scale, &image)?;
        // SAFETY: the pointers refer to locals during the call, and `image`
        // owns the device context.
        unsafe {
            UpdateLayeredWindow(
                self.window,
                None,
                Some(&POINT {
                    x: origin.x.round() as i32,
                    y: origin.y.round() as i32,
                }),
                Some(&SIZE {
                    cx: size.0,
                    cy: size.1,
                }),
                Some(image.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    ..Default::default()
                }),
                ULW_ALPHA,
            )?;
        }
        self.image = Some(image);
        let opening = self.shown.is_none();
        self.shown = shown;
        if opening {
            self.raise()?;
        }
        Ok(opening)
    }

    fn raise(&self) -> Result<()> {
        // SAFETY: the window belongs to this thread. Only its order and
        // visibility change.
        unsafe {
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread and is destroyed once.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

pub(super) struct Window {
    scale: f32,
    renderer: Renderer,
    pointer: Surface,
    reply: Surface,
}

impl Window {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let open = || {
            Ok(Self {
                scale: cc.egui_ctx.pixels_per_point(),
                renderer: Renderer::new()?,
                pointer: Surface::new()?,
                reply: Surface::new()?,
            })
        };
        open()
            .inspect_err(|error: &windows::core::Error| note("overlay · open", error.code()))
            .ok()
    }

    fn show(&mut self, pointer: Option<Scene>, reply: Option<Scene>) -> Result<()> {
        let covered = match reply {
            Some(scene) => self.reply.show(&self.renderer, scene, self.scale)?,
            None => {
                self.reply.hide();
                false
            }
        };
        match pointer {
            Some(scene) => {
                let opened = self.pointer.show(&self.renderer, scene, self.scale)?;
                // Keep the pointer above a reply that opened after it.
                if covered && !opened {
                    self.pointer.raise()?;
                }
            }
            None => self.pointer.hide(),
        }
        Ok(())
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

    fn present(&mut self, _: &Context, pointer: Option<Scene>, reply: Option<Scene>) -> bool {
        self.show(pointer, reply)
            .inspect_err(|error| note("overlay · draw", error.code()))
            .is_ok()
    }

    fn hide(&mut self) {
        self.pointer.hide();
        self.reply.hide();
    }
}

#[cfg(test)]
mod tests;
