//! Unusable settings files. Until the user reads them again or resets them,
//! OSKV sends no request and saves no setting.
use super::settings::{Kind, button};
use super::*;

impl Page {
    /// These pages show or replace settings that could not be read.
    fn needs_settings(self) -> bool {
        self.is_settings() && !matches!(self, Self::About | Self::Feedback)
    }
    pub(super) fn unless_damaged(self, damaged: bool) -> Self {
        if damaged && self.needs_settings() {
            Self::Repair
        } else {
            self
        }
    }
}

impl App {
    pub(super) fn repair(&mut self, ui: &mut Ui) {
        let Some(damaged) = self.damaged.clone() else {
            self.navigate(Page::Bar);
            return;
        };
        mark(ui, pos2(48., 46.), 24.);
        label(
            ui,
            pos2(73., 46.),
            tr("Preferences unreadable"),
            title(20.),
            INK,
        );
        if icon_btn(
            ui,
            rect(505., 29., 34., 34.),
            tr("Back to the bar"),
            Icon::Close,
            CLEAR,
            MUTED,
        ) {
            self.navigate(Page::Bar);
            return;
        }
        self.damage_report(ui, &damaged);
        if let Some(notice) = self.notice {
            label(ui, pos2(361., 264.), tr(notice), body(12.5), AMBER);
        }
        if button(
            ui,
            rect(37., 246., 150., 36.),
            tr("Read again"),
            Kind::Primary,
        ) {
            self.read_settings_again();
        } else if button(ui, rect(199., 246., 150., 36.), tr("Reset"), Kind::Danger) {
            self.reset_settings(&damaged);
        }
    }

    fn damage_report(&self, ui: &mut Ui, damaged: &Damaged) {
        let mut text = text::LayoutJob::default();
        text.wrap.max_width = 494.;
        let mut paragraph = |content: &str, font: FontId, color: Color32| {
            text.append(content, 0., TextFormat::simple(font, color));
        };
        paragraph(
            tr("OSKV sends and saves nothing until you choose."),
            body(13.5),
            INK,
        );
        for path in self.damaged_paths(damaged) {
            paragraph(&format!("\n{path}"), strong(12.), AMBER);
        }
        paragraph("\n\n", body(6.), MUTED);
        paragraph(
            tr("Read again: use this after correcting the file."),
            body(13.),
            MUTED,
        );
        paragraph("\n", body(13.), MUTED);
        paragraph(
            tr("Reset: keep a copy in the same folder and restore the original settings."),
            body(13.),
            MUTED,
        );
        if damaged.connections {
            paragraph(" ", body(13.), MUTED);
            paragraph(
                tr("Requests will then go to the built-in OpenAI connection."),
                body(13.),
                AMBER,
            );
        }
        ui.new_child(
            UiBuilder::new()
                .max_rect(rect(37., 76., 494., 140.))
                .layout(Layout::top_down(Align::Min)),
        )
        .add(Label::new(text).halign(Align::Min));
    }

    fn damaged_paths(&self, damaged: &Damaged) -> Vec<String> {
        damaged
            .files
            .iter()
            .map(|name| match &self.profile {
                Some(profile) => profile.path(name).display().to_string(),
                None => (*name).to_owned(),
            })
            .collect()
    }

    fn read_settings_again(&mut self) {
        let Some(profile) = &self.profile else { return };
        match profile.preferences() {
            Ok(preferences) => {
                self.damaged = None;
                self.preferences = preferences;
                self.hotkey = Binding::register(self.preferences.shortcut, None);
                self.voice_key = platform::VoiceKey::default();
                self.navigate(Page::Bar);
                self.start_services();
                self.page = self.readiness().on_launch(Page::Bar);
            }
            Err(damaged) => {
                self.damaged = Some(damaged);
                self.notice = Some("Preferences still unreadable.");
            }
        }
    }

    fn reset_settings(&mut self, damaged: &Damaged) {
        let Some(profile) = &self.profile else { return };
        if let Err(error) = profile.set_aside(damaged) {
            self.notice = Some(error);
            return;
        }
        self.read_settings_again();
        // Show which provider receives the next request before it is sent.
        if damaged.connections && self.damaged.is_none() {
            self.navigate(Page::Keys);
        }
    }
}
