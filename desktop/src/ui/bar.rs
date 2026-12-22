use super::*;

impl App {
    fn tool_bounds() -> Rect {
        let size = size(Page::Bar);
        rect(size.x - PAD - 74., size.y * 0.5 - 15., 30., 30.)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn voice_panel(&self, ctx: &Context) -> bool {
        if self.in_call() {
            return matches!(self.page, Page::Bar | Page::Confirm);
        }
        // Focus is decided on button down, before egui reports a click.
        self.page == Page::Bar
            && self.job.is_none()
            && self.text.is_empty()
            && ctx
                .pointer_hover_pos()
                .is_some_and(|pos| Self::tool_bounds().contains(pos))
    }

    pub(super) fn bar_surface(&self, ui: &mut Ui, bounds: Rect, time: Option<f32>) {
        let working = self.job.is_some();
        let edge = if working {
            INDIGO.lerp_to_gamma(LIGHT, 0.22)
        } else if self.muted {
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
        let (tip, glyph, fill, color) = if self.muted {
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
        let busy = self.job.is_some();
        let voice = self.speaking() || (!busy && self.in_call());
        let tool = Self::tool_bounds();
        let stop = tool.translate(vec2(36., 0.));
        let y = tool.center().y;
        let logo = rect(19., y - 16., 32., 32.);
        if voice || busy {
            let t = time.unwrap_or_default();
            mark(ui, logo.center(), 21.);
            let status = pos2(56., y);
            let meter = pos2(tool.left() - 65., y);
            if voice {
                let warming = self.dictation.is_some() && self.mic.is_none();
                let level = self.mic.as_ref().map_or(0.45, |m| m.level);
                let text = ui.painter().text(
                    status,
                    Align2::LEFT_CENTER,
                    if self.muted {
                        tr("Muted")
                    } else if warming {
                        tr("Loading…")
                    } else if busy {
                        tr("Next")
                    } else {
                        tr("Listening")
                    },
                    strong(12.),
                    if self.muted { AMBER } else { CYAN },
                );
                if self.muted || warming {
                    let start = (meter.x - 48.).max(text.right() + 10.);
                    line(ui, pos2(start, y), meter + vec2(48., 0.), LINE);
                } else {
                    for i in 0..21 {
                        let wave = (0.5 + 0.5 * (i as f32 * 0.62 - t * 6.).sin()) * (0.15 + level);
                        let amp = (i as f32 * std::f32::consts::PI / 20.).sin();
                        let h = 3. + 22. * wave * amp;
                        ui.painter().rect_filled(
                            Rect::from_center_size(
                                meter + vec2((i as f32 - 10.) * 4.8, 0.),
                                vec2(2.6, h),
                            ),
                            2.,
                            if i < 10 { LIGHT } else { CYAN },
                        );
                    }
                }
            } else {
                label(
                    ui,
                    status,
                    if self.queued.is_some() {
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
            if self.in_call() {
                self.voice_controls(ui, tool, stop);
            } else if icon_btn(ui, stop, tr("Cancel all"), Icon::Stop, INK, NAVY) {
                self.cancel()
            }
            return;
        }
        let state = self.readiness();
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
        let left = match state {
            Readiness::Ready if self.demo() => {
                label(ui, pos2(56., y), tr("Demo"), strong(12.), LIGHT);
                line(ui, pos2(101., y - 9.), pos2(101., y + 9.), LINE);
                112.
            }
            Readiness::Ready if let Ok(Some(profile)) = self.preferences.selected() => {
                let short: String = profile.name.chars().take(12).collect();
                let badge = if short.len() < profile.name.len() {
                    format!("{short}…")
                } else {
                    short
                };
                let bounds =
                    ui.painter()
                        .text(pos2(56., y), Align2::LEFT_CENTER, badge, strong(12.), LIGHT);
                ui.interact(bounds, ui.id().with("active-provider"), Sense::hover())
                    .on_hover_text(format!(
                        "{} · {}\n{}",
                        profile.name, profile.model, profile.url
                    ));
                let end = bounds.right() + 10.;
                line(ui, pos2(end, y - 9.), pos2(end, y + 9.), LINE);
                end + 11.
            }
            Readiness::Ready => 60.,
            Readiness::DamagedSettings
            | Readiness::MissingAccess
            | Readiness::MissingCredentials => {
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
                    return;
                }
                let end = area.right() + 4.;
                line(ui, pos2(end, y - 9.), pos2(end, y + 9.), LINE);
                end + 11.
            }
        };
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
                .vertical_align(Align::Center)
                .hint_text(RichText::new(placeholder).color(MUTED))
                .char_limit(2048)
                .desired_width(input.width())
                .frame(false),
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
                self.submit(Command::Text(
                    text.trim().to_string(),
                    self.command_trace().turn("text"),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Event;

    fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) -> Vec<ViewportCommand> {
        let screen = Rect::from_min_size(Pos2::ZERO, size(Page::Bar));
        let input = RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut output = ctx.run(input, |ctx| {
            eframe::App::update(app, ctx, &mut eframe::Frame::_new_kittest());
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
        let _ = ctx.run(RawInput::default(), |ctx| app.layout(ctx, 0.));
        let render = |app: &mut App| {
            let mut controls = None;
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    app.layout(ctx, 0.);
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        app.bar(ui, None);
                        if app.in_call() {
                            controls = Some(["Mute microphone", "Hang up and stop all tasks"].map(
                                |name| ctx.read_response(ui.id().with(tr(name))).unwrap().rect,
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
        app.job = Some(Job::demo("voice".into()));
        assert_eq!(render(&mut app), Some(listening));
        app.clear_turn();
        assert_eq!(render(&mut app), Some(listening));
        app.cancel();
        app.job = Some(Job::demo("typed".into()));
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
