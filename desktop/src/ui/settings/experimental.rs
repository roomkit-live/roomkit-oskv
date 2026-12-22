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
        let on = self.preferences.mcp;
        let state = if on {
            tr("On. Your agent starts OSKV with the command oskv mcp.")
        } else {
            tr("Let an AI agent on this computer send commands in plain words.")
        };
        let [toggle] = rows(ui, [(tr("Control from an agent (MCP)"), state)]);
        if switch(ui, toggle, tr("Control from an agent (MCP)"), on) {
            self.notice = self.set_mcp(!on).err();
        }
        ui.add_space(4.);
        paragraph(
            ui,
            tr(
                "Add OSKV to your agent as an MCP server, then quit OSKV. Only one copy can run, and the agent opens its own.",
            ),
            SECONDARY,
        );
        ui.add_space(8.);
        paragraph(
            ui,
            tr("What an agent reads can mislead it. Keep Review every gesture on."),
            WARNING,
        );
    }

    // The server of the agent reads the saved option before each command.
    fn set_mcp(&mut self, on: bool) -> Result<()> {
        let mut preferences = self.preferences.clone();
        preferences.mcp = on;
        if let Some(profile) = &self.profile {
            profile.save_preferences(&preferences)?;
        }
        self.preferences = preferences;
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
            (app.preferences.mcp, title.unwrap())
        };
        frame(vec![]);
        let (on, title) = frame(vec![]);
        assert!(!on);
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
        }
    }
}
