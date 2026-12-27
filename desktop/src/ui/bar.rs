use super::*;

// Where the command starts when nothing has to be said before it.
const COMMAND_LEFT: f32 = 60.;

enum Controller {
    WhatsApp,
    Agent,
}

impl App {
    pub(super) fn tool_bounds() -> Rect {
        let size = size(Page::Bar);
        rect(size.x - PAD - 74., size.y * 0.5 - 15., 30., 30.)
    }

    fn stop_bounds() -> Rect {
        Self::tool_bounds().translate(vec2(36., 0.))
    }

    fn logo_bounds() -> Rect {
        rect(19., Self::tool_bounds().center().y - 16., 32., 32.)
    }

    // Who gives the orders when it is not the person at the computer. A phone
    // can call while the command of an agent goes on.
    fn controller(&self) -> Option<Controller> {
        if self.turn.caller.is_some() {
            Some(Controller::Agent)
        } else {
            self.call.phone.as_ref().map(|_| Controller::WhatsApp)
        }
    }

    // The text on the left, and the middle of the animation. A name is longer
    // than a logo.
    pub(super) fn status_points(&self) -> (Pos2, Pos2) {
        let tool = Self::tool_bounds();
        let y = tool.center().y;
        let (up, left) = match self.controller() {
            Some(Controller::Agent) => (7., 57.),
            Some(Controller::WhatsApp) => (7., 65.),
            None => (0., 65.),
        };
        (pos2(56., y - up), pos2(tool.left() - left, y))
    }

    // Under the state.
    fn name_controller(&self, ui: &Ui) {
        let Some(controller) = self.controller() else {
            return;
        };
        let at = pos2(56., Self::tool_bounds().center().y + 9.);
        let text = ui.painter().text(
            at,
            Align2::LEFT_CENTER,
            tr("Controlled by"),
            body(9.5),
            MUTED,
        );
        match controller {
            Controller::WhatsApp => {
                let logo = include_bytes!("../../assets/providers/whatsapp.png");
                artwork(ui, pos2(text.right() + 9., at.y), logo, 12.);
            }
            Controller::Agent => {
                label(ui, pos2(text.right() + 3., at.y), "MCP", strong(9.5), INK);
            }
        }
    }

    /// Whether a click on the bar has to leave the keyboard to the application.
    pub(super) fn voice_panel(&self, ctx: &Context) -> bool {
        if self.in_call() {
            return matches!(self.page, Page::Bar | Page::Confirm);
        }
        // Focus is decided on button down, before egui reports a click.
        self.page == Page::Bar
            && self.turn.job.is_none()
            && self.text.is_empty()
            && ctx
                .pointer_hover_pos()
                .is_some_and(|pos| Self::tool_bounds().contains(pos))
    }

    pub(super) fn bar_surface(&self, ui: &mut Ui, bounds: Rect, time: Option<f32>) {
        let working = self.turn.job.is_some();
        let edge = if working {
            INDIGO.lerp_to_gamma(LIGHT, 0.22)
        } else if self.call.muted {
            AMBER
        } else if self.in_call() {
            CYAN
        } else if self.readiness() != Readiness::Ready {
            AMBER
        } else {
            NAVY.lerp_to_gamma(CYAN, 0.68)
        };
        surface(ui, bounds, (bounds.height() * 0.5) as u8, edge);
        if working && let Some(t) = time {
            working_glint(ui, bounds, t);
        }
    }

    pub(super) fn voice_controls(&mut self, ui: &mut Ui, mic: Rect, phone: Rect) -> bool {
        let (tip, glyph, fill, color) = if self.call.muted {
            (tr("Unmute microphone"), Icon::MicOff, AMBER, NAVY)
        } else {
            (tr("Mute microphone"), Icon::Mic, CLEAR, CYAN)
        };
        if icon_btn(ui, mic, tip, glyph, fill, color) {
            self.toggle_mute();
            return true;
        }
        let (fill, color) = if self.page == Page::Confirm {
            (CLEAR, ROSE)
        } else {
            (ROSE, NAVY)
        };
        if icon_btn(
            ui,
            phone,
            tr("Hang up and stop all tasks"),
            Icon::HangUp,
            fill,
            color,
        ) {
            self.cancel();
            return true;
        }
        false
    }

    pub(super) fn bar(&mut self, ui: &mut Ui, time: Option<f32>) {
        let busy = self.turn.job.is_some();
        let voice = self.speaking() || (!busy && self.in_call());
        if voice || busy {
            self.activity(ui, voice, time);
            return;
        }
        let state = self.readiness();
        self.settings_button(ui, state);
        if let Some(left) = self.badge(ui, state) {
            self.command_field(ui, state, left);
        }
    }

    fn activity(&mut self, ui: &mut Ui, voice: bool, time: Option<f32>) {
        mark(ui, Self::logo_bounds().center(), 21.);
        if voice {
            self.call_status(ui, time.unwrap_or_default());
        } else {
            self.task_status(ui, time);
        }
        self.name_controller(ui);
        let [tool, stop] = [Self::tool_bounds(), Self::stop_bounds()];
        if self.in_call() {
            self.voice_controls(ui, tool, stop);
        } else if icon_btn(ui, stop, tr("Cancel all"), Icon::Stop, INK, NAVY) {
            self.cancel()
        }
    }

    fn call_status(&self, ui: &mut Ui, t: f32) {
        let busy = self.turn.job.is_some();
        let (status, meter) = self.status_points();
        let calling = self.call.phone.as_ref().is_some_and(phone::Remote::ringing);
        let warming = calling || (self.call.dictation.is_some() && self.call.mic.is_none());
        let level = self.call.mic.as_ref().map_or(0.45, |m| m.level);
        let text = ui.painter().text(
            status,
            Align2::LEFT_CENTER,
            if self.call.muted {
                tr("Muted")
            } else if calling {
                tr("Calling…")
            } else if warming {
                tr("Loading…")
            } else if busy {
                tr("Next")
            } else {
                tr("Listening")
            },
            strong(12.),
            if self.call.muted { AMBER } else { CYAN },
        );
        if self.call.muted || warming {
            let start = (meter.x - 48.).max(text.right() + 10.);
            line(ui, pos2(start, meter.y), meter + vec2(48., 0.), LINE);
            return;
        }
        for i in 0..21 {
            let wave = (0.5 + 0.5 * (i as f32 * 0.62 - t * 6.).sin()) * (0.15 + level);
            let amp = (i as f32 * std::f32::consts::PI / 20.).sin();
            let h = 3. + 22. * wave * amp;
            ui.painter().rect_filled(
                Rect::from_center_size(meter + vec2((i as f32 - 10.) * 4.8, 0.), vec2(2.6, h)),
                2.,
                if i < 10 { LIGHT } else { CYAN },
            );
        }
    }

    fn task_status(&self, ui: &mut Ui, time: Option<f32>) {
        let (status, meter) = self.status_points();
        label(
            ui,
            status,
            if self.turn.queued.is_some() {
                tr("Next +1")
            } else {
                tr("Working")
            },
            strong(12.),
            INK,
        );
        for side in [-1., 1.] {
            line(
                ui,
                meter + vec2(16. * side, 0.),
                meter + vec2(48. * side, 0.),
                LINE,
            );
        }
        for i in 0..3 {
            let h = time.map_or(1.75, |t| 1.75 + 0.7 * (6. * t - i as f32 * 0.85).sin());
            ui.painter()
                .circle_filled(meter + vec2((i as f32 - 1.) * 7., 0.), h, CYAN);
        }
    }

    fn settings_button(&mut self, ui: &mut Ui, state: Readiness) {
        let logo = Self::logo_bounds();
        let settings = if state == Readiness::Ready && !self.demo() {
            tr("OSKV ready · Settings and About")
        } else {
            tr("Settings and About")
        };
        let r = hit(ui, logo, "open", settings);
        if r.hovered() {
            card(ui, logo, 10, SLATE, LINE)
        }
        if r.on_hover_text(tr("Settings and About")).clicked() {
            self.navigate(Page::Settings)
        }
        mark(ui, logo.center(), 21.);
    }

    // Return where the command starts, unless a click opened another page.
    fn badge(&mut self, ui: &mut Ui, state: Readiness) -> Option<f32> {
        let y = Self::tool_bounds().center().y;
        match state {
            Readiness::Ready if self.demo() => {
                label(ui, pos2(56., y), tr("Demo"), strong(12.), LIGHT);
                line(ui, pos2(101., y - 9.), pos2(101., y + 9.), LINE);
                Some(112.)
            }
            Readiness::Ready => Some(COMMAND_LEFT),
            Readiness::DamagedSettings
            | Readiness::MissingAccess
            | Readiness::MissingCredentials => self.setup_badge(ui, y, state),
        }
    }

    fn setup_badge(&mut self, ui: &mut Ui, y: f32, state: Readiness) -> Option<f32> {
        let (status, width) = match state {
            Readiness::DamagedSettings => (tr("Preferences unreadable"), 160.),
            Readiness::MissingAccess => (tr("Access required"), 106.),
            _ => (tr("Connect"), 106.),
        };
        let area = rect(51., y - 15., width, 30.);
        let button = hit(ui, area, "setup", status);
        if button.hovered() {
            card(ui, area, 10, SLATE, CLEAR)
        }
        label(ui, pos2(57., y), status, strong(12.), AMBER);
        icon(ui, pos2(area.right() - 11., y), Icon::Chevron, AMBER, 14.);
        if button.clicked() {
            self.available();
            return None;
        }
        let end = area.right() + 4.;
        line(ui, pos2(end, y - 9.), pos2(end, y + 9.), LINE);
        Some(end + 11.)
    }

    fn command_field(&mut self, ui: &mut Ui, state: Readiness, left: f32) {
        let [tool, stop] = [Self::tool_bounds(), Self::stop_bounds()];
        let y = tool.center().y;
        let input = rect(left, y - 16., tool.left() - left - 6., 32.);
        let placeholder = if state == Readiness::DamagedSettings {
            ""
        } else if self.demo() || state != Readiness::Ready {
            tr("Type…")
        } else if !platform::DESKTOP_CONTROL {
            tr("Ask a question…")
        } else {
            tr("Control your desktop")
        };
        let response = ui.put(
            input,
            TextEdit::singleline(&mut self.text)
                .id_salt("command")
                .font(body(15.))
                .margin(0)
                .align(Align2::LEFT_CENTER)
                .hint_text(RichText::new(placeholder).font(body(15.)))
                .char_limit(crate::planner::COMMAND_LIMIT)
                .desired_width(input.width())
                .frame(Frame::NONE),
        );
        if response.changed() || response.gained_focus() {
            self.caption.clear();
        }
        if self.text.is_empty() {
            let tip = format!(
                "{} · {}",
                if self.speech_setup.busy() {
                    tr("View voice setup")
                } else if !self.demo() && !self.speech_setup.available() {
                    tr("Set up voice")
                } else {
                    tr("Continuous listening")
                },
                self.shortcut_status()
            );
            if icon_btn(ui, tool, &tip, Icon::Wave, CLEAR, LIGHT) {
                self.voice()
            }
            if icon_btn(ui, stop, tr("Quit OSKV"), Icon::Stop, INK, NAVY) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        } else {
            if icon_btn(ui, tool, tr("Clear"), Icon::Close, CLEAR, MUTED) {
                self.text.clear();
                response.request_focus()
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (icon_btn(ui, stop, tr("Send"), Icon::Send, BLUE, INK) || enter)
                && !self.text.trim().is_empty()
                && self.available()
            {
                let text = std::mem::take(&mut self.text);
                let command = self.typed_command(text.trim().to_owned());
                self.submit(command);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Event;

    #[test]
    fn the_invitation_to_type_is_shown_whole() {
        let ctx = Context::default();
        setup(&ctx);
        let _ = run_frame(&ctx, RawInput::default(), |ui| {
            for invitation in ["Control your desktop", "Ask a question…"] {
                let text = ui
                    .fonts_mut(|fonts| fonts.layout_no_wrap(tr(invitation).into(), body(15.), INK));
                let room = App::tool_bounds().left() - COMMAND_LEFT - 6.;
                assert!(text.size().x <= room, "{} in {room}", text.size().x);
            }
        });
    }

    fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) -> Vec<ViewportCommand> {
        let screen = Rect::from_min_size(Pos2::ZERO, size(Page::Bar));
        let input = RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut output = run_frame(ctx, input, |ui| {
            let frame = &mut eframe::Frame::_new_kittest();
            eframe::App::logic(app, ctx, frame);
            eframe::App::ui(app, ui, frame);
        });
        output
            .viewport_output
            .remove(&ViewportId::ROOT)
            .unwrap()
            .commands
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn listening_and_working_keep_the_bar_and_call_controls_in_place() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Bar, None, None);
        let size = size(Page::Bar);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let _ = run_frame(&ctx, RawInput::default(), |ui| app.layout(ui, 0.));
        let render = |app: &mut App| {
            let mut controls = None;
            let output = run_frame(
                &ctx,
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    app.layout(&ctx, 0.);
                    CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                        app.bar(ui, None);
                        if app.in_call() {
                            controls = Some(["Mute microphone", "Hang up and stop all tasks"].map(
                                |name| {
                                    ctx.read_response(ui.scope_id().with(tr(name)))
                                        .unwrap()
                                        .rect
                                },
                            ));
                        }
                    });
                },
            );
            assert_eq!(app.previous_size, size);
            assert!(
                !output.viewport_output[&ViewportId::ROOT]
                    .commands
                    .iter()
                    .any(|cmd| matches!(
                        cmd,
                        ViewportCommand::InnerSize(_) | ViewportCommand::OuterPosition(_)
                    ))
            );
            controls
        };
        app.voice();
        let listening = render(&mut app).unwrap();
        app.turn.job = Some(Job::demo("voice".into()));
        assert_eq!(render(&mut app), Some(listening));
        app.clear_turn();
        assert_eq!(render(&mut app), Some(listening));
        app.cancel();
        app.turn.job = Some(Job::demo("typed".into()));
        assert_eq!(render(&mut app), None);
    }

    #[test]
    fn one_click_on_the_logo_opens_settings_without_moving_the_bar() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Bar, None, None);
        let logo = pos2(35., 35.);
        let release = logo + vec2(1., 3.);
        frame(&mut app, &ctx, vec![]);
        // Deliver down and up in different frames, as with a real mouse.
        for events in [
            vec![Event::PointerMoved(logo), button(logo, true)],
            vec![Event::PointerMoved(release)],
            vec![button(release, false)],
        ] {
            let commands = frame(&mut app, &ctx, events);
            assert!(
                !commands.iter().any(|cmd| matches!(
                    cmd,
                    ViewportCommand::StartDrag | ViewportCommand::OuterPosition(_)
                )),
                "{commands:?}"
            );
        }
        assert_eq!(app.page, Page::Settings);
    }

    #[test]
    fn dragging_the_logo_moves_the_bar_once_without_opening_settings() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Bar, None, None);
        let logo = pos2(35., 35.);
        let moved = logo + vec2(0., 12.);
        frame(&mut app, &ctx, vec![]);
        // No desktop coordinates in this fixture, so we use the native drag.
        for (events, expected) in [
            (vec![Event::PointerMoved(logo), button(logo, true)], 0),
            (vec![Event::PointerMoved(moved)], 1),
            (vec![], 0),
            (vec![button(moved, false)], 0),
        ] {
            let commands = frame(&mut app, &ctx, events);
            assert_eq!(
                commands
                    .iter()
                    .filter(|cmd| matches!(cmd, ViewportCommand::StartDrag))
                    .count(),
                expected
            );
        }
        assert_eq!(app.page, Page::Bar);
    }
}
