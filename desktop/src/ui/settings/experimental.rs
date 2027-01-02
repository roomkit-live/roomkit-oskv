//! Features that can still change or stop working. Each one stays off until
//! the user has read what it risks.
use super::pages::switch;
use super::*;

impl App {
    pub(super) fn experimental(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Experimental"),
            tr("Try features that can still change or stop working."),
        );
        self.whatsapp_option(ui);
        if platform::DESKTOP_CONTROL {
            ui.add_space(24.);
            self.mcp_option(ui);
            ui.add_space(24.);
            self.voice_option(ui);
            ui.add_space(24.);
            self.memo_option(ui);
        }
        if platform::FOLLOWS_WINDOW {
            ui.add_space(24.);
            self.screen_option(ui);
        }
    }

    fn whatsapp_option(&mut self, ui: &mut Ui) {
        let on = self.preferences.whatsapp.opted_in;
        let state = if on {
            tr("On. Set it up on the WhatsApp page.")
        } else if self.preferences.whatsapp.account.is_some() {
            tr("Off. The account stays linked to this computer.")
        } else {
            whatsapp::summary()
        };
        let [toggle] = rows(ui, [(tr("Control from WhatsApp"), state)]);
        if switch(ui, toggle, tr("Control from WhatsApp"), on) {
            let mut settings = self.preferences.whatsapp.clone();
            settings.opted_in = !on;
            self.change_whatsapp(settings);
        }
        ui.add_space(4.);
        whatsapp::risks(ui);
    }

    fn mcp_option(&mut self, ui: &mut Ui) {
        let name = tr("Control from an agent (MCP)");
        let toggle = if self.preferences.mcp {
            let state = tr("On. OSKV takes the commands of your agents.");
            let connect = (
                tr("Connect an agent"),
                tr("Copy the configuration, then paste it into its MCP settings."),
            );
            let code = (
                tr("Access code"),
                tr("A new code turns away every agent that has the old one."),
            );
            let [toggle, connect, code] = rows(ui, [(name, state), connect, code]);
            let last = |row: Rect| {
                let right = row.right_center() - vec2(20., 17.);
                rect(right.x - 128., right.y, 128., 34.)
            };
            let word = if self.copied {
                tr("Copied")
            } else {
                tr("Copy")
            };
            if button(ui, last(connect), word, Kind::Normal) {
                self.notice = self.copy_agent_settings(ui.ctx()).err();
            }
            if button(ui, last(code), tr("New code"), Kind::Normal) {
                self.notice = Some(self.renew_agent_code());
            }
            toggle
        } else {
            let state = tr("Let an AI agent on this computer send commands in plain words.");
            let [toggle] = rows(ui, [(name, state)]);
            toggle
        };
        let on = self.preferences.mcp;
        if switch(ui, toggle, name, on) {
            self.notice = self.set_mcp(!on).err();
        }
        ui.add_space(4.);
        paragraph(
            ui,
            tr(
                "The agent connects by itself, with the access code of its configuration. OSKV refuses any other.",
            ),
            SECONDARY,
        );
        ui.add_space(8.);
        paragraph(
            ui,
            tr(
                "Keep the configuration private: any program that has its code can send commands. What an agent reads can mislead it, so keep Review every gesture on.",
            ),
            WARNING,
        );
    }

    fn voice_option(&mut self, ui: &mut Ui) {
        let name = tr("Faster voice commands");
        let on = self.preferences.quick_voice;
        let state = tr("Several gestures per model reply, as for typed commands.");
        let [toggle] = rows(ui, [(name, state)]);
        if switch(ui, toggle, name, on) {
            self.notice = self.set_planning(|p| p.quick_voice = !on).err();
        }
        ui.add_space(4.);
        paragraph(
            ui,
            tr(
                "OSKV stops a series of gestures when it hears you speak. It cannot take back a gesture that it already sent.",
            ),
            SECONDARY,
        );
    }

    fn memo_option(&mut self, ui: &mut Ui) {
        let name = tr("Memory between screens");
        let on = self.preferences.memo;
        let state = tr("The model can write down what it reads for a later step.");
        let [toggle] = rows(ui, [(name, state)]);
        if switch(ui, toggle, name, on) {
            self.notice = self.set_planning(|p| p.memo = !on).err();
        }
        ui.add_space(4.);
        paragraph(
            ui,
            tr(
                "Useful to copy a number from one page to another. OSKV forgets what was written down when the command ends. Each command costs a little more.",
            ),
            SECONDARY,
        );
    }

    fn screen_option(&mut self, ui: &mut Ui) {
        let name = tr("Work on every screen");
        let on = self.preferences.follow_window;
        let state = tr("OSKV uses the screen of the active window, not only the main one.");
        let [toggle] = rows(ui, [(name, state)]);
        if switch(ui, toggle, name, on) {
            self.notice = self.set_follow_window(!on).err();
        }
        ui.add_space(4.);
        paragraph(
            ui,
            tr(
                "Your provider then receives images of any screen where the active window is. Move private information off all of them.",
            ),
            WARNING,
        );
    }

    fn set_follow_window(&mut self, on: bool) -> Result<()> {
        let mut preferences = self.preferences.clone();
        preferences.follow_window = on;
        if let Some(profile) = &self.profile {
            profile.save_preferences(&preferences)?;
        }
        self.preferences = preferences;
        platform::follow_window(on);
        Ok(())
    }

    fn copy_agent_settings(&mut self, ctx: &Context) -> Result<()> {
        let code = match &self.profile {
            Some(profile) => profile.agent_code()?,
            None => crate::config::Secret::new("demo".into()),
        };
        let settings = crate::mcp::client_settings(&code);
        ctx.copy_text(settings.ok_or("Cannot find where OSKV is installed.")?);
        self.copied = true;
        Ok(())
    }

    fn renew_agent_code(&mut self) -> &'static str {
        self.copied = false;
        match self.profile.as_ref().map(Profile::new_agent_code) {
            Some(Err(error)) => error,
            _ => "New code ready. Copy the configuration into your agents again.",
        }
    }

    // Change how the next commands are planned.
    fn set_planning(&mut self, change: impl FnOnce(&mut Preferences)) -> Result<()> {
        let mut preferences = self.preferences.clone();
        change(&mut preferences);
        if let Some(profile) = &self.profile {
            profile.save_preferences(&preferences)?;
        }
        self.preferences = preferences;
        // A call keeps the settings it started with, and a telemetry file names
        // those it was opened with.
        let session = crate::providers::Session::new(&self.preferences);
        if let Some(call) = &mut self.call.dictation {
            call.provider = session;
        }
        if self.recording.active() {
            self.recording = crate::telemetry::Recording::open(true, self.telemetry_config())?;
        }
        Ok(())
    }

    // The process of the agent reads the saved option before each command.
    fn set_mcp(&mut self, on: bool) -> Result<()> {
        let agents = self.listen_to_agents(on)?;
        let mut preferences = self.preferences.clone();
        preferences.mcp = on;
        if let Some(profile) = &self.profile {
            profile.save_preferences(&preferences)?;
        }
        self.preferences = preferences;
        self.agents = agents;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(app: &mut App) -> Vec<String> {
        let ctx = Context::default();
        setup(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, size(Page::Experimental));
        let input = RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let frame = run_frame(&ctx, input, |ui| {
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                app.settings_panel(ui, screen.shrink(PAD));
            });
        });
        let rail = screen.left() + PAD + RAIL_WIDTH;
        let text = |shape: &epaint::ClippedShape| match &shape.shape {
            Shape::Text(text) if text.pos.x < rail => Some(text.galley.text().to_owned()),
            _ => None,
        };
        frame.shapes.iter().filter_map(text).collect()
    }

    #[test]
    fn whatsapp_has_a_page_only_once_the_user_turned_it_on() {
        let mut app = App::initialize(None, Page::Experimental, None, None);
        let whatsapp = "WhatsApp".to_owned();
        assert!(!menu(&mut app).contains(&whatsapp));
        app.settings.query = "whatsapp".into();
        let found = menu(&mut app);
        assert!(found.contains(&tr("Experimental").to_owned()) && !found.contains(&whatsapp));
        app.settings.query.clear();
        let mut settings = app.preferences.whatsapp.clone();
        settings.opted_in = true;
        app.change_whatsapp(settings);
        assert!(menu(&mut app).contains(&whatsapp));
    }

    #[test]
    fn planning_options_are_off_by_default_and_apply_to_the_call_in_progress() {
        let mut app = App::initialize(None, Page::Experimental, None, None);
        let (dictation, _tx) = crate::dictation::Conversation::test_input(0);
        app.call.dictation = Some(dictation);
        let options = |app: &mut App| {
            let traced = app.telemetry_config();
            let session = app.provider_session();
            let used = session.preferences();
            assert_eq!(traced.quick_voice, used.quick_voice);
            assert_eq!(traced.memo, used.memo);
            (used.quick_voice, used.memo)
        };
        assert_eq!(options(&mut app), (false, false));
        app.set_planning(|p| p.quick_voice = true).unwrap();
        assert_eq!(options(&mut app), (true, false));
        app.set_planning(|p| p.memo = true).unwrap();
        assert_eq!(options(&mut app), (true, true));
        app.set_planning(|p| (p.quick_voice, p.memo) = (false, false))
            .unwrap();
        assert_eq!(options(&mut app), (false, false));
    }

    #[test]
    fn oskv_stays_on_the_main_screen_until_the_user_turns_the_option_on() {
        let mut app = App::initialize(None, Page::Experimental, None, None);
        assert!(!app.preferences.follow_window);
        // An older OSKV reads the file of one that never used the option.
        let saved = |app: &App| serde_json::to_string(&app.preferences).unwrap();
        assert!(!saved(&app).contains("follow_window"));
        app.set_follow_window(true).unwrap();
        assert!(app.preferences.follow_window && saved(&app).contains("follow_window"));
        app.set_follow_window(false).unwrap();
        assert!(!app.preferences.follow_window);
    }

    #[test]
    fn mcp_is_off_until_the_user_clicks_its_switch() {
        let ctx = Context::default();
        setup(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(690., 1200.));
        let mut app = App::initialize(None, Page::Experimental, None, None);
        let mut frame = |events| {
            let input = RawInput {
                events,
                screen_rect: Some(screen),
                ..Default::default()
            };
            let frame = run_frame(&ctx, input, |ui| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| app.experimental(ui));
            });
            let title = frame.shapes.iter().find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == tr("Control from an agent (MCP)") => {
                    Some(text.pos)
                }
                _ => None,
            });
            let copy = frame.shapes.iter().any(
                |shape| matches!(&shape.shape, Shape::Text(text) if text.galley.text() == tr("Copy")),
            );
            (app.preferences.mcp, title.unwrap(), copy)
        };
        frame(vec![]);
        let (on, title, copy) = frame(vec![]);
        assert!(!on && !copy);
        for expected in [true, false] {
            let button = |pressed| eframe::egui::Event::PointerButton {
                pos: title,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(vec![eframe::egui::Event::PointerMoved(title)]);
            frame(vec![button(true)]);
            assert_eq!(frame(vec![button(false)]).0, expected);
            // The settings to copy show up with the option.
            assert_eq!(frame(vec![]).2, expected);
        }
    }
}
