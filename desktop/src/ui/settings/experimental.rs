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
            let [toggle, connect] = rows(ui, [(name, state), connect]);
            let right = connect.right_center() - vec2(20., 17.);
            let copy = rect(right.x - 96., right.y, 96., 34.);
            let word = if self.copied {
                tr("Copied")
            } else {
                tr("Copy")
            };
            if button(ui, copy, word, Kind::Normal)
                && let Some(settings) = crate::mcp::client_settings()
            {
                ui.ctx().copy_text(settings);
                self.copied = true;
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
            tr("The agent connects by itself. You have no command to run, and OSKV can stay open."),
            SECONDARY,
        );
        ui.add_space(8.);
        paragraph(
            ui,
            tr(
                "Any program on this computer can then send commands, and what an agent reads can mislead it. Keep Review every gesture on.",
            ),
            WARNING,
        );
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
        let frame = ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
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
            let frame = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| app.experimental(ui));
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
