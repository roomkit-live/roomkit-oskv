//! A prompt owns its shortcuts and the single-use reply for one gesture.
use super::*;
use eframe::egui::Event as KeyEvent;
use std::sync::Arc;

#[cfg(test)]
mod tests;

const TEXT_LEFT: f32 = 73.;
const TEXT_RIGHT: f32 = 40.;
const CALL_WIDTH: f32 = 58.;
const PAGE_ROWS: usize = 5;
// An answer that comes sooner was meant for the application: nobody reads a
// prompt that fast.
const READING: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Hidden,
    TooSoon,
    Ready,
    Pressed,
    Accepted,
    Cancelled,
}

impl Tab {
    fn shortcut(&mut self, event: GlobalHotKeyEvent, approve: Option<u32>, cancel: Option<u32>) {
        let down = event.state() == HotKeyState::Pressed;
        if approve == Some(event.id()) {
            self.update(down);
        } else if down && cancel == Some(event.id()) {
            *self = Self::Cancelled;
        }
    }

    // Someone who was typing goes on for a moment without looking at the prompt:
    // `typing` puts the answer off. A stroke that started before the prompt can
    // also be on its way, since global shortcuts arrive up to 50 ms late and X11
    // repeats a held key: `held` starts the wait again.
    fn settle(&mut self, held: bool, typing: bool, up_since: &mut Option<Instant>, now: Instant) {
        if held || *self != Self::TooSoon {
            *up_since = None;
        } else if now.duration_since(*up_since.get_or_insert(now)) >= READING && !typing {
            *self = Self::Ready;
        }
    }

    fn update(&mut self, down: bool) {
        *self = match (*self, down) {
            (Self::Ready, true) => Self::Pressed,
            (Self::Pressed, false) => Self::Accepted,
            _ => *self,
        };
    }
}

pub(super) struct Prompt {
    pub(super) request: Approval,
    tip: Pos2,
    text: Arc<Galley>,
    row: usize,
    tab: Tab,
    // Since when it is on screen.
    shown: Option<Instant>,
    tab_up_since: Option<Instant>,
    approve: Option<Binding>,
    cancel: Option<Binding>,
}

impl Prompt {
    pub(super) fn size(&self, call: bool) -> Vec2 {
        let width = TEXT_LEFT
            + self.text.size().x.ceil()
            + TEXT_RIGHT
            + if call { CALL_WIDTH } else { 0. }
            + if self.text.rows.len() > PAGE_ROWS {
                52.
            } else {
                0.
            };
        let height = self
            .text
            .rows
            .iter()
            .take(PAGE_ROWS)
            .map(|r| r.rect().height())
            .sum::<f32>();
        vec2(width, (height.ceil() + 16.).max(36.)) + Vec2::splat(2. * PAD)
    }

    pub(super) fn position(&self, display: &Display, size: Vec2) -> Pos2 {
        let room = display.origins(size);
        let right = self.tip.x + 5.;
        let above = self.tip.y - size.y - 7.;
        let x = if right <= room.right() {
            right
        } else {
            self.tip.x - size.x - 5.
        };
        let y = if above >= room.top() {
            above
        } else {
            self.tip.y + 23.
        };
        display.clamp(pos2(x, y), size)
    }

    // Register only once the resized prompt is on screen. The shortcuts keep an
    // early Tab from the application, which would move to another field.
    fn arm(&mut self, ctx: &Context, current: Option<&Binding>) {
        if self.request.pid.is_some() {
            // XWayland grabs cannot intercept Tab in native Wayland apps.
            if !platform::shortcuts_require_focus() {
                self.approve = Binding::temporary(Code::Tab, current);
                self.cancel = Binding::temporary(Code::Escape, self.approve.as_ref().or(current));
            }
            if self.approve.is_none() || self.cancel.is_none() {
                timing!("OSKV approval · local shortcut fallback");
                if !platform::take_focus() {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }
        }
        timing!("OSKV approval · on screen");
        self.shown = Some(Instant::now());
        self.tab = Tab::TooSoon;
    }

    // Nobody can approve what they do not see. The prompt starts again once it
    // is back on screen.
    fn hide(&mut self) {
        if !matches!(self.tab, Tab::Hidden | Tab::Cancelled) {
            timing!("OSKV approval · out of sight");
            self.tab = Tab::Hidden;
            (self.shown, self.tab_up_since) = (None, None);
            (self.approve, self.cancel) = (None, None);
        }
    }

    // A click has no key to wait for, only the time to read.
    fn readable(&self) -> bool {
        self.shown.is_some_and(|at| at.elapsed() >= READING)
    }

    pub(super) fn shortcut(&mut self, event: GlobalHotKeyEvent) {
        self.tab.shortcut(
            event,
            self.approve.as_ref().map(|b| b.key.id()),
            self.cancel.as_ref().map(|b| b.key.id()),
        );
    }

    fn local_keys(&mut self, input: &InputState, focused: bool) {
        if focused && input.key_pressed(Key::Escape) {
            self.tab = Tab::Cancelled;
            return;
        }
        if matches!(self.tab, Tab::Hidden | Tab::Cancelled) {
            return;
        }
        if self.approve.is_none() && !focused {
            // Without focus nothing tells whether Tab goes down or up.
            self.tab = Tab::TooSoon;
            self.tab_up_since = None;
            return;
        }
        if self.tab == Tab::TooSoon {
            let pressed = |event: &KeyEvent| matches!(event, KeyEvent::Key { pressed: true, .. });
            let held = input.key_down(Key::Tab)
                || platform::tab_held()
                || input.events.iter().any(pressed);
            // With the shortcuts, the other keys go to the application.
            let typing = self.approve.is_some() && platform::typed_within(READING);
            self.tab
                .settle(held, typing, &mut self.tab_up_since, Instant::now());
        }
        if self.approve.is_some() {
            return;
        }
        for event in &input.events {
            if let KeyEvent::Key {
                key: Key::Tab,
                pressed,
                repeat: false,
                modifiers,
                ..
            } = event
            {
                if modifiers.is_none() {
                    self.tab.update(*pressed);
                } else if self.tab == Tab::Pressed {
                    self.tab = Tab::Ready;
                }
            }
        }
    }

    fn draw_text(&mut self, ui: &mut Ui, area: Rect) {
        let rows = &self.text.rows;
        if rows.len() <= PAGE_ROWS {
            ui.put(
                area,
                Label::new(self.text.clone()).extend().selectable(false),
            );
            return;
        }
        // Keep long typed text reviewable without moving the key or pointer.
        let last = (rows.len() - 1) / PAGE_ROWS * PAGE_ROWS;
        for (next, name, glyph, offset) in [
            (
                self.row.saturating_sub(PAGE_ROWS),
                tr("Previous text"),
                Icon::Back,
                39.,
            ),
            (
                (self.row + PAGE_ROWS).min(last),
                tr("Next text"),
                Icon::Chevron,
                12.,
            ),
        ] {
            let at = area.right_center() - vec2(offset, 0.);
            let r = Rect::from_center_size(at, Vec2::splat(24.));
            let enabled = next != self.row;
            if enabled && hit(ui, r, name, name).clicked() {
                self.row = next;
            }
            icon(ui, at, glyph, if enabled { LIGHT } else { LINE }, 16.);
        }
        let y = rows[self.row].rect().top();
        let end = (self.row + PAGE_ROWS).min(rows.len());
        let h = rows[end - 1].rect().bottom() - y;
        let clip = rect(
            area.left(),
            area.center().y - h * 0.5,
            area.width() - 52.,
            h,
        );
        ui.painter()
            .with_clip_rect(clip)
            .galley(clip.min - vec2(0., y), self.text.clone(), INK);
    }
}

impl App {
    pub(super) fn show_approval(&mut self, ctx: &Context, request: Approval) {
        let display = Display::controlled(ctx);
        let tip = request
            .point
            .map(|point| display.point(point))
            .or_else(|| self.cursor.as_ref().and_then(overlay::Cursor::mouse))
            .unwrap_or(display.area.center());
        self.aim(tip, true);
        let label = request.label.clone();
        let text = ctx.fonts_mut(|fonts| fonts.layout(label, strong(13.), INK, 300.));
        self.turn.approval = Some(Prompt {
            request,
            tip,
            text,
            row: 0,
            tab: Tab::Hidden,
            shown: None,
            tab_up_since: None,
            approve: None,
            cancel: None,
        });
        self.navigate(Page::Confirm);
    }

    pub(super) fn poll_approval(&mut self, ctx: &Context, front: Option<i32>) {
        let Some(prompt) = self.turn.approval.as_mut() else {
            return;
        };
        if Instant::now() >= prompt.request.expires {
            timing!("OSKV approval · expired");
            self.finish(Err(crate::session::EXPIRED));
            return;
        }
        if prompt
            .request
            .pid
            .zip(front)
            .is_some_and(|(pid, current)| pid != current)
        {
            // The task knows whether it can go on from the new screen.
            let Some(prompt) = self.turn.approval.take() else {
                return;
            };
            let focus = Err(crate::session::FOCUS);
            if prompt.request.reply.send(focus).is_err() {
                self.finish(Err(crate::session::FOCUS));
            } else {
                self.navigate(Page::Bar);
            }
            return;
        }
        if self.hidden {
            prompt.hide();
        }
        let keyboard = platform::has_keyboard();
        let tab = ctx.input(|i| {
            prompt.local_keys(i, keyboard.unwrap_or(i.focused));
            i.key_pressed(Key::Tab)
        });
        if tab {
            // Local Tab belongs to the prompt, not the voice controls.
            ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        }
        match prompt.tab {
            Tab::Accepted => self.accept(),
            Tab::Cancelled => self.decline(),
            _ => {}
        }
    }

    pub(super) fn accept(&mut self) {
        // Release the shortcuts before the worker can dispatch a key itself.
        let Some(prompt) = self.turn.approval.take() else {
            return;
        };
        let request = prompt.request;
        drop((prompt.approve, prompt.cancel));
        if Instant::now() >= request.expires {
            self.finish(Err(crate::session::EXPIRED));
            return;
        }
        if let Some(pid) = request.pid {
            platform::restore(Some(pid));
        }
        if let Some(job) = &self.turn.job {
            job.trace.mark("approval.accepted");
        }
        if request.reply.send(Ok(())).is_err() {
            self.finish(Err("Gesture cancelled."));
        } else {
            self.tell_agent("the user approved the next gesture".into());
            self.navigate(Page::Bar);
        }
    }

    pub(super) fn confirm(&mut self, ui: &mut Ui, bounds: Rect) {
        let y = bounds.center().y;
        let mut end = bounds.right() - TEXT_RIGHT;
        if self.in_call() {
            end -= CALL_WIDTH;
            line(ui, pos2(end + 8., y - 8.), pos2(end + 8., y + 8.), LINE);
            if self.voice_controls(
                ui,
                rect(end + 12., y - 12., 24., 24.),
                rect(end + 38., y - 12., 24., 24.),
            ) {
                return;
            }
        }
        let Some(prompt) = self.turn.approval.as_mut() else {
            return;
        };
        let left = prompt
            .request
            .expires
            .saturating_duration_since(Instant::now())
            .as_secs_f32();
        countdown(ui, pos2(bounds.left() + 19., y), left);
        let key = rect(bounds.left() + 36., y - 10., 30., 20.);
        let button = hit(ui, key.expand(2.), "approve", tr("Approve"));
        // The key looks off until an answer counts.
        let readable = prompt.readable();
        let (fill, edge, text) = if !readable || prompt.tab == Tab::TooSoon {
            (ACTIVE, LINE, MUTED)
        } else if button.hovered() || prompt.tab == Tab::Pressed {
            (BLUE, INDIGO, INK)
        } else {
            (ACTIVE, INDIGO, INK)
        };
        card(ui, key, 5, fill, edge);
        center(ui, key.center(), "Tab", strong(11.5), text);
        let start = bounds.left() + TEXT_LEFT;
        prompt.draw_text(ui, rect(start, bounds.top(), end - start, bounds.height()));
        let close = pos2(bounds.right() - 19., y);
        let cancel = hit(
            ui,
            Rect::from_center_size(close, Vec2::splat(24.)),
            "cancel",
            tr("Cancel"),
        );
        icon(
            ui,
            close,
            Icon::Close,
            if cancel.hovered() { INK } else { MUTED },
            15.,
        );
        if prompt.tab == Tab::Hidden {
            let expected = bounds.size() + Vec2::splat(2. * PAD);
            if !self.hidden && (ui.ctx().content_rect().size() - expected).length() < 2. {
                prompt.arm(ui.ctx(), self.hotkey.as_ref());
            }
            return;
        }
        if cancel.on_hover_text(tr("Cancel (Esc)")).clicked() {
            self.decline();
        } else if button
            .on_hover_text(tr("Approve"))
            .clicked_by(PointerButton::Primary)
            && readable
        {
            self.accept();
        }
    }
}

fn countdown(ui: &Ui, center: Pos2, seconds: f32) {
    let radius = 8.;
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(2_f32, LINE));
    let fraction = (seconds / crate::session::TIMEOUT.as_secs_f32()).min(1.);
    let arc = (0..=48)
        .map(|i| {
            let angle =
                i as f32 / 48. * fraction * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            center + Vec2::angled(angle) * radius
        })
        .collect();
    ui.painter().add(Shape::line(
        arc,
        Stroke::new(2_f32, if seconds > 6. { CYAN } else { AMBER }),
    ));
}
