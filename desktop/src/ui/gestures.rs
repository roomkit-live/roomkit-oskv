//! Bring the gestures of a task and of a call to the desktop.
use super::*;

impl App {
    pub(super) fn aim(&mut self, tip: Pos2, review: bool) {
        self.invalidate_lookahead();
        self.turn.avoid = Some(tip);
        self.previous_size = Vec2::ZERO;
        if let Some(job) = &self.turn.job {
            job.trace
                .mark(if review { "approval.shown" } else { "aim" });
        }
        timing!("OSKV pointer · aim · point={tip:?} review={review}");
        self.turn.aimed = Some(Instant::now());
        if let Some(c) = self.cursor.as_mut() {
            c.aim(tip, tr("Target"));
        }
    }

    pub(super) fn surroundings(&self, ctx: &Context, action: &Action) -> Surroundings {
        let display = Display::controlled(ctx);
        let reserved = matches!(action, Action::Press { key }
            if platform::shortcut_matches(key, self.preferences.shortcut));
        Surroundings {
            refusal: if !self.controls_desktop() || self.page != Page::Bar || intervening(ctx) {
                Some(platform::INTERRUPTED)
            } else if reserved {
                Some("This shortcut is reserved for the OSKV microphone.")
            } else {
                None
            },
            covered: action.point().is_some_and(|p| !display.panel_clear(ctx, p)),
            aiming: action.point().is_some()
                && self
                    .turn
                    .aimed
                    .is_some_and(|t| t.elapsed() < platform::AIM_TIME),
        }
    }

    pub(super) fn deliver(&mut self, ctx: &Context, mut delivery: Delivery) {
        let proposed = self
            .call
            .dictation
            .as_ref()
            .is_some_and(|call| call.sending());
        if delivery.request.is_spoken() && !proposed {
            return;
        }
        let around = self.surroundings(ctx, &delivery.request.action);
        match delivery.advance(&around) {
            Ok(Step::Wait(pause)) => {
                if around.covered {
                    self.previous_size = Vec2::ZERO;
                }
                if delivery.draws()
                    && let Some(cursor) = &mut self.cursor
                {
                    cursor.follow_mouse();
                }
                self.turn.pending = Some(delivery);
                ctx.request_repaint_after(pause);
            }
            Ok(Step::Sent(receipt)) => self.sent(delivery.request, receipt),
            Err(reason) => {
                self.tell_agent_stopped(&delivery);
                self.turn.aimed = None;
                match delivery.request.origin {
                    Origin::Task(reply) => {
                        let _ = reply.send(Err(reason));
                    }
                    Origin::Speech => self.finish(Err(reason)),
                }
            }
        }
    }

    pub(super) fn sent(&mut self, request: Request, receipt: InputReceipt) {
        self.turn.aimed = None;
        if request.action.point().is_some()
            && let Some(cursor) = &mut self.cursor
        {
            cursor.pulse(match request.action {
                Action::Click { .. } => tr("Click"),
                Action::DoubleClick { .. } => tr("Double-click"),
                Action::RightClick { .. } => tr("Right-click"),
                Action::LongPress { .. } => tr("Long press"),
                Action::Draw { .. } => tr("Drawing"),
                Action::Move { .. } => tr("Pointer"),
                _ => tr("Scroll"),
            });
        }
        match &request.origin {
            Origin::Speech => {
                self.turn.avoid = None;
                if let Some(call) = &mut self.call.dictation {
                    call.sent(request);
                }
            }
            Origin::Task(reply) => {
                self.typed.sent();
                if let Some(call) = &mut self.call.dictation {
                    call.dialogue.sent();
                    call.dialogue.refresh(&mut self.turn.queued);
                    call.desktop_changed();
                }
                self.tell_agent_sent(&request);
                let _ = reply.send(Ok(receipt));
            }
        }
    }
}
