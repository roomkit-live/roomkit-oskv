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
}
