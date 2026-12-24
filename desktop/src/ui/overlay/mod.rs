//! A read-only pointer and its caption. The host owns the windows and
//! converts desktop coordinates. It never receives input or moves the mouse.
#[cfg(target_os = "macos")]
mod appkit;
mod paint;
mod scene;
#[cfg(target_os = "windows")]
mod win32;
#[cfg(target_os = "linux")]
mod x11;

pub(super) use paint::Inline;

use super::{App, Page};
use crate::{caption::Caption, i18n::tr, platform::AIM_TIME};
use eframe::egui::*;
use scene::Scene;
use std::time::Instant;

trait Host {
    fn refresh(&mut self, _ctx: &Context) {}
    // Return None when the desktop cannot report a current position.
    fn mouse(&self) -> Option<Pos2>;
    fn area(&self, tip: Pos2) -> Option<Rect>;
    fn present(&mut self, ctx: &Context, pointer: Option<Scene>, reply: Option<Scene>) -> bool;
    fn hide(&mut self);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Listening,
    Working,
    Replying,
    Approaching,
    Reviewing,
}

impl App {
    fn phase(&self) -> Phase {
        if !self.caption.visible().is_empty() {
            Phase::Replying
        } else if self.turn.approval.is_some() {
            Phase::Reviewing
        } else if self.turn.job.is_some() {
            if self.turn.aimed.is_some() {
                Phase::Approaching
            } else {
                Phase::Working
            }
        } else if self.preview_aiming() {
            Phase::Approaching
        } else if self.call.mic.is_some() || self.call.simulated {
            Phase::Listening
        } else {
            Phase::Idle
        }
    }

    fn has_inline_reply(&self) -> bool {
        self.cursor.is_none() && self.page == Page::Bar && !self.caption.visible().is_empty()
    }

    pub(super) fn update_overlay(&mut self, ctx: &Context, reduced: bool) -> Option<paint::Inline> {
        let phase = self.phase();
        // Portal captures include our windows. Keep both the planning and
        // validation frames clear, especially for repeated gestures at the
        // mouse position. Show the approach once dispatch starts.
        #[cfg(target_os = "linux")]
        if self.video.is_some()
            && matches!(
                phase,
                Phase::Listening | Phase::Working | Phase::Approaching
            )
            && self.turn.pending.is_none()
            && let Some(cursor) = &mut self.cursor
        {
            cursor.host.hide();
            return None;
        }
        let bar = self.input_bounds(ctx);
        if let Some(cursor) = &mut self.cursor
            && !cursor.tick(ctx, phase, &self.caption, reduced, bar)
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
    reply_anchor: Option<Pos2>,
}

impl Cursor {
    pub(super) fn new(_cc: &eframe::CreationContext<'_>) -> Option<Self> {
        #[cfg(target_os = "macos")]
        let host = appkit::Window::new()?;
        #[cfg(target_os = "linux")]
        let host = x11::Window::new(_cc)?;
        #[cfg(target_os = "windows")]
        let host = win32::Window::new(_cc)?;
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        return None;
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        Some(Self {
            host: Box::new(host),
            pointer: Pointer::default(),
            reply_anchor: None,
        })
    }

    // Window positions can be negative on displays above or left of the main one.
    pub(super) fn mouse_and_work_area(&self) -> Option<(Pos2, Rect)> {
        let point = self.host.mouse()?;
        Some((point, self.host.area(point)?))
    }

    pub(super) fn mouse(&self) -> Option<Pos2> {
        self.host.mouse()
    }

    pub(super) fn aim(&mut self, end: Pos2, label: &'static str) {
        let start = self
            .pointer
            .position
            .or_else(|| self.host.mouse())
            .unwrap_or(end);
        self.pointer.motion = Some(Motion {
            start,
            end,
            since: Instant::now(),
            label,
            clicked: false,
        });
    }

    /// Leave the target: the mouse itself moves along a stroke.
    pub(super) fn follow_mouse(&mut self) {
        self.pointer.follow_mouse();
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

    fn tick(
        &mut self,
        ctx: &Context,
        phase: Phase,
        caption: &Caption,
        reduced: bool,
        bar: Rect,
    ) -> bool {
        if phase == Phase::Idle {
            self.host.hide();
            self.pointer = Pointer::default();
            self.reply_anchor = None;
            return true;
        }
        self.host.refresh(ctx);
        let mouse = self.host.mouse();
        let pointer = if let Some((tip, label, pulse)) = self.pointer.advance(mouse, phase, reduced)
        {
            let Some(area) = self.host.area(tip) else {
                return false;
            };
            Some(Scene::pointer(tip, area, label, self.pointer.shared, pulse))
        } else {
            None
        };
        let reply = if phase == Phase::Replying {
            // Only the reply stays where it opened. With no mouse position,
            // use the same centered placement as a reply over the input.
            let anchor = *self
                .reply_anchor
                .get_or_insert_with(|| mouse.unwrap_or(bar.center()));
            let Some(area) = self.host.area(anchor) else {
                return false;
            };
            Some(Scene::reply(
                anchor,
                area,
                caption.styled(),
                caption.label(),
                bar,
            ))
        } else {
            self.reply_anchor = None;
            None
        };
        self.host.present(ctx, pointer, reply)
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
    fn follow_mouse(&mut self) {
        self.motion = None;
    }

    fn advance(
        &mut self,
        mouse: Option<Pos2>,
        phase: Phase,
        reduced: bool,
    ) -> Option<(Pos2, &'static str, f32)> {
        if matches!(phase, Phase::Listening | Phase::Replying)
            || self
                .motion
                .as_ref()
                .is_some_and(|m| m.clicked && m.since.elapsed().as_secs_f64() > 0.55)
        {
            self.motion = None;
        }
        let Some(m) = &self.motion else {
            self.position = mouse;
            self.shared = mouse.is_some();
            let label = match phase {
                Phase::Listening => tr("Listening"),
                Phase::Working => tr("Working"),
                _ => "",
            };
            return mouse.map(|tip| (tip, label, 1.));
        };
        let elapsed = m.since.elapsed().as_secs_f64();
        let (t, arrived) = glide(elapsed, phase == Phase::Approaching, reduced);
        let tip = m.start.lerp(m.end, t as f32);
        let pulse = if m.clicked && !reduced {
            (elapsed / 0.38) as f32
        } else {
            1.
        };
        self.position = Some(tip);
        self.shared = arrived || mouse.is_some_and(|pos| share_pointer(tip, pos, self.shared));
        let label = if phase == Phase::Reviewing {
            ""
        } else {
            m.label
        };
        Some((tip, label, pulse))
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
