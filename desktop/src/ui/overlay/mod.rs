//! A read-only pointer and its caption. The host owns the window and
//! converts desktop coordinates. It never receives input or moves the mouse.
#[cfg(target_os = "macos")]
mod appkit;
mod paint;
mod scene;
#[cfg(target_os = "linux")]
mod x11;

use super::{App, Page};
use crate::{caption::Caption, i18n::tr, platform::AIM_TIME};
use eframe::egui::*;
use scene::Scene;
use std::time::Instant;

trait Host {
    fn refresh(&mut self, _ctx: &Context) {}
    fn mouse(&self) -> Option<Pos2>;
    fn area(&self, tip: Pos2) -> Option<Rect>;
    fn present(&mut self, ctx: &Context, scene: Scene) -> bool;
    fn hide(&mut self);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Listening,
    Working,
    Approaching,
    Reviewing,
}

impl App {
    fn phase(&self) -> Phase {
        if self.approval.is_some() {
            Phase::Reviewing
        } else if self.job.is_some() {
            if self.aimed.is_some() {
                Phase::Approaching
            } else {
                Phase::Working
            }
        } else if self.preview_aiming() {
            Phase::Approaching
        } else if self.mic.is_some() || self.simulated {
            Phase::Listening
        } else {
            Phase::Idle
        }
    }

    pub(super) fn has_inline_reply(&self) -> bool {
        self.cursor.is_none() && self.page == Page::Bar && !self.caption.visible().is_empty()
    }

    pub(super) fn update_overlay(&mut self, ctx: &Context, reduced: bool) -> Option<paint::Inline> {
        let phase = self.phase();
        if let Some(cursor) = &mut self.cursor
            && !cursor.tick(ctx, phase, &self.caption, reduced)
        {
            // A lost display must not make the rest of a reply disappear.
            cursor.host.hide();
            self.cursor = None;
        }
        self.has_inline_reply()
            .then(|| paint::Inline::new(ctx, &self.caption))
    }
}

pub(super) struct Cursor {
    host: Box<dyn Host>,
    pointer: Pointer,
    bounds: Option<Rect>,
}

impl Cursor {
    pub(super) fn new(_cc: &eframe::CreationContext<'_>) -> Option<Self> {
        #[cfg(target_os = "macos")]
        let host = appkit::Window::new()?;
        #[cfg(target_os = "linux")]
        let host = x11::Window::new(_cc)?;
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        return None;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        Some(Self {
            host: Box::new(host),
            pointer: Pointer::default(),
            bounds: None,
        })
    }

    pub(super) fn mouse_point(&self) -> Option<(u32, u32)> {
        self.host.mouse().map(|p| (p.x as u32, p.y as u32))
    }

    pub(super) fn aim(&mut self, (x, y): (u32, u32), label: &'static str) {
        let start = self
            .pointer
            .position
            .or_else(|| self.host.mouse())
            .unwrap_or_default();
        self.pointer.motion = Some(Motion {
            start,
            end: pos2(x as f32, y as f32),
            since: Instant::now(),
            label,
            clicked: false,
        });
    }

    pub(super) fn pulse(&mut self, label: &'static str) {
        let target = self
            .pointer
            .motion
            .as_ref()
            .map(|m| m.end)
            .or(self.pointer.position);
        if let Some(end) = target {
            self.pointer.motion = Some(Motion {
                start: end,
                end,
                since: Instant::now(),
                label,
                clicked: true,
            });
        }
    }

    pub(super) fn caption_bounds(&self) -> Option<Rect> {
        self.bounds
    }

    fn tick(&mut self, ctx: &Context, phase: Phase, caption: &Caption, reduced: bool) -> bool {
        self.bounds = None;
        if phase == Phase::Idle && caption.visible().is_empty() {
            if self.pointer.position.is_some() {
                self.host.hide();
            }
            self.pointer = Pointer::default();
            return true;
        }
        self.host.refresh(ctx);
        let Some(mouse) = self.host.mouse() else {
            return false;
        };
        let (tip, label, pulse) = self.pointer.advance(mouse, phase, caption, reduced);
        let Some(area) = self.host.area(tip) else {
            return false;
        };
        let scene = Scene::new(
            tip,
            area,
            caption.styled(),
            label,
            self.pointer.shared,
            pulse,
        );
        if !caption.visible().is_empty() {
            self.bounds = Some(scene.frame);
        }
        self.host.present(ctx, scene)
    }
}

#[derive(Default)]
struct Pointer {
    position: Option<Pos2>,
    motion: Option<Motion>,
    shared: bool,
}

struct Motion {
    start: Pos2,
    end: Pos2,
    since: Instant,
    label: &'static str,
    clicked: bool,
}

impl Pointer {
    fn advance(
        &mut self,
        mouse: Pos2,
        phase: Phase,
        caption: &Caption,
        reduced: bool,
    ) -> (Pos2, &'static str, f32) {
        let mut pulse = 1.;
        let mut arriving = false;
        let (tip, label) = if !caption.visible().is_empty() {
            // A response stays where it started even if the user moves away.
            self.motion = None;
            (self.position.unwrap_or(mouse), caption.label())
        } else if phase == Phase::Listening {
            self.motion = None;
            (mouse, tr("Listening"))
        } else if let Some(m) = &self.motion
            && !(m.clicked && m.since.elapsed().as_secs_f64() > 0.55)
        {
            let elapsed = m.since.elapsed().as_secs_f64();
            let (t, arrived) = glide(elapsed, phase == Phase::Approaching, reduced);
            arriving = arrived;
            if m.clicked && !reduced {
                pulse = (elapsed / 0.38) as f32;
            }
            (m.start.lerp(m.end, t as f32), m.label)
        } else {
            self.motion = None;
            (mouse, tr("Working"))
        };
        self.position = Some(tip);
        self.shared = arriving || share_pointer(tip, mouse, self.shared);
        let reviewing = phase == Phase::Reviewing && caption.visible().is_empty();
        (tip, if reviewing { "" } else { label }, pulse)
    }
}

// Both points are in logical screen coordinates. Use a little hysteresis
// so a hand resting near a target doesn't toggle the artwork every frame.
fn share_pointer(tip: Pos2, mouse: Pos2, was_shared: bool) -> bool {
    let distance = (tip.x - mouse.x).hypot(tip.y - mouse.y);
    distance <= if was_shared { 14. } else { 10. }
}

fn glide(elapsed: f64, approaching: bool, reduced: bool) -> (f64, bool) {
    // Leave the end of the existing travel budget for the host to paint the
    // halo before the synchronous mouse move and click verification.
    let duration = AIM_TIME.as_secs_f64() - if approaching { 0.020 } else { 0. };
    let t = if reduced {
        1.
    } else {
        (elapsed / duration).min(1.)
    };
    (t * t * (3. - 2. * t), approaching && t >= 1.)
}

#[cfg(test)]
mod tests;
