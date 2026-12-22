//! The provider directory. The selected connection and local transcription
//! are independent, even when an account is not yet configured.
use super::*;
use crate::config::{Connection, ConnectionId, Preset};

#[derive(Clone, Copy, Hash)]
pub(super) enum Logo {
    OpenAI,
    Service(Preset),
    Cohere,
}

impl Logo {
    pub(super) fn heading(self, ui: &mut Ui, name: &str, subtitle: &str) {
        let row = block(ui, 62.);
        self.paint(ui, row.left_center() + vec2(17., 0.));
        let pos = row.left_center() + vec2(52., 0.);
        label(ui, pos - vec2(0., 12.), name, strong(23.), TEXT);
        label(ui, pos + vec2(0., 14.), subtitle, body(12.5), SECONDARY);
    }

    pub(super) fn paint(self, ui: &Ui, at: Pos2) {
        let (bytes, background, width): (&[u8], _, _) = match self {
            Self::OpenAI => (
                include_bytes!("../../../assets/providers/openai.png"),
                Color32::from_gray(16),
                24.,
            ),
            Self::Service(Preset::Anthropic) => (
                include_bytes!("../../../assets/providers/anthropic.png"),
                Color32::from_rgb(252, 250, 247),
                28.,
            ),
            Self::Service(Preset::Google) => (
                include_bytes!("../../../assets/providers/google.png"),
                Color32::WHITE,
                20.,
            ),
            Self::Service(Preset::OpenRouter) => (
                include_bytes!("../../../assets/providers/openrouter.png"),
                Color32::from_rgb(65, 95, 197),
                23.,
            ),
            Self::Cohere => (
                include_bytes!("../../../assets/providers/cohere.png"),
                Color32::WHITE,
                23.,
            ),
        };
        let id = Id::new(("provider logo", self));
        let texture = ui
            .ctx()
            .data(|d| d.get_temp::<TextureHandle>(id))
            .unwrap_or_else(|| {
                let img = image::load_from_memory(bytes)
                    .expect("bundled provider icon")
                    .into_rgba8();
                let pixels =
                    ColorImage::from_rgba_unmultiplied([img.width() as _, img.height() as _], &img);
                let handle = ui
                    .ctx()
                    .load_texture("provider", pixels, TextureOptions::LINEAR);
                ui.ctx().data_mut(|d| d.insert_temp(id, handle.clone()));
                handle
            });
        ui.painter()
            .rect_filled(Rect::from_center_size(at, Vec2::splat(34.)), 9, background);
        let size = texture.size_vec2();
        ui.painter().image(
            texture.id(),
            Rect::from_center_size(at, size * (width / size.x)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

enum Choice {
    OpenAI,
    Edit(Connection),
    Select(Option<ConnectionId>),
    Voice,
}

fn details(ui: &Ui, r: Rect, logo: Option<Logo>, name: &str, text: &str, active: bool) {
    let c = r.left_center();
    if let Some(logo) = logo {
        logo.paint(ui, c + vec2(33., 0.));
    } else {
        icon(ui, c + vec2(33., 0.), Icon::Sliders, SECONDARY, 19.);
    }
    let at = c + vec2(64., 0.);
    let width = r.right() - at.x - 146.;
    let draw = |s: &str, y: f32, font: FontId, color: Color32, max: f32| {
        ellipsis(ui, at + vec2(0., y), s, font, color, max)
    };
    let end = draw(
        name,
        -9.5,
        strong(14.),
        TEXT,
        width - if active { 85. } else { 0. },
    );
    if active {
        ui.painter()
            .circle_filled(at + vec2(end + 13., -9.5), 3., SUCCESS);
        label(
            ui,
            at + vec2(end + 21., -9.5),
            tr("Active"),
            body(12.),
            SUCCESS,
        );
    }
    draw(text, 10., body(12.5), SECONDARY, width);
}

fn provider_row(
    ui: &mut Ui,
    r: Rect,
    profile: Option<&Connection>,
    subtitle: &str,
    saved: bool,
    active: bool,
) -> Option<Choice> {
    let (logo, name) = match profile {
        Some(p) => (p.preset.map(Logo::Service), p.name.as_str()),
        None => (Some(Logo::OpenAI), "OpenAI"),
    };
    let mut area = r;
    if saved && !active {
        let use_button = Rect::from_center_size(r.right_center() - vec2(55., 0.), vec2(86., 32.));
        if ui
            .push_id("activate", |ui| {
                button(ui, use_button, tr("Use"), Kind::Normal)
            })
            .inner
        {
            return Some(Choice::Select(profile.map(|p| p.id)));
        }
        area = area.with_max_x(use_button.left() - 2.);
    }
    details(ui, area, logo, name, subtitle, active);
    link_row(
        ui,
        area,
        name,
        if saved { tr("Manage") } else { tr("Connect") },
        ACCENT,
        Icon::Chevron,
    )
    .then(|| profile.map_or(Choice::OpenAI, |p| Choice::Edit(p.clone())))
}

const HEIGHT: f32 = 58.;

impl App {
    pub(super) fn providers(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Providers and keys"),
            if platform::DESKTOP_CONTROL {
                tr("The selected provider receives text and screen images. Audio stays local.")
            } else {
                tr("Audio stays on this computer. The selected provider receives text only.")
            },
        );
        let choice = ui
            .add_enabled_ui(self.credentials.account_task.is_none(), |ui| {
                self.directory(ui)
            })
            .inner;
        match choice {
            Some(Choice::OpenAI) => self.navigate(Page::OpenAI),
            Some(Choice::Edit(p)) => {
                self.navigate(Page::Connection);
                self.settings.connection = p;
            }
            Some(Choice::Select(id)) => {
                let mut next = self.preferences.clone();
                next.connections.active = id;
                if let Err(e) = self.apply_connections(next) {
                    self.notice = Some(e);
                } else if id.is_none() && !self.configured() && !self.demo() {
                    self.navigate(Page::OpenAI);
                }
            }
            Some(Choice::Voice) => self.navigate(Page::Voice),
            None => {}
        }
    }

    fn directory(&mut self, ui: &mut Ui) -> Option<Choice> {
        let section_label = if platform::DESKTOP_CONTROL {
            tr("Desktop control")
        } else {
            tr("Conversation")
        };
        let group = block(ui, 32.);
        label(ui, group.left_center(), section_label, strong(14.), TEXT);
        let panel = block(ui, HEIGHT * (Preset::ALL.len() + 2) as f32);
        card(ui, panel, 10, CLEAR, BORDER);
        let row = |ui: &Ui, i: usize| {
            let r = rect(
                panel.left(),
                panel.top() + HEIGHT * i as f32,
                panel.width(),
                HEIGHT,
            );
            if i > 0 {
                line(ui, r.left_top(), r.right_top(), BORDER);
            }
            r
        };
        let r = row(ui, 0);
        if let Some(choice) = self.openai_row(ui, r) {
            return Some(choice);
        }
        for (i, preset) in Preset::ALL.into_iter().enumerate() {
            let r = row(ui, i + 1);
            let choice = ui.push_id(preset, |ui| self.service_row(ui, r, preset));
            if choice.inner.is_some() {
                return choice.inner;
            }
        }
        let more = row(ui, Preset::ALL.len() + 1);
        if self.advanced_row(ui, more)
            && let Some(choice) = self.manual_rows(ui)
        {
            return Some(choice);
        }
        self.voice_row(ui)
    }

    fn openai_row(&self, ui: &mut Ui, r: Rect) -> Option<Choice> {
        let configured = self.demo() || self.configured();
        let model = self.openai_model();
        let sub = if !configured {
            tr("ChatGPT or API key").to_owned()
        } else if matches!(self.credentials.account, Ok(Some(_))) {
            format!("ChatGPT · {model}")
        } else {
            model
        };
        let active = configured && self.preferences.connections.active.is_none();
        provider_row(ui, r, None, &sub, configured, active)
    }

    fn service_row(&self, ui: &mut Ui, r: Rect, preset: Preset) -> Option<Choice> {
        let conns = &self.preferences.connections;
        let empty = preset.connection();
        let profile = conns
            .profiles
            .iter()
            .find(|p| p.preset == Some(preset))
            .unwrap_or(&empty);
        let saved = !profile.id.is_nil();
        let sub = if saved {
            &profile.model
        } else {
            tr(match preset {
                Preset::Anthropic => "Claude · API key",
                Preset::Google => "Gemini · API key",
                Preset::OpenRouter => "Multiple models · API key",
            })
        };
        let active = conns.active == Some(profile.id);
        provider_row(ui, r, Some(profile), sub, saved, active)
    }

    // Whether the list of the other servers is open.
    fn advanced_row(&mut self, ui: &mut Ui, r: Rect) -> bool {
        let expanded = self.settings.advanced.unwrap_or_else(|| {
            self.preferences
                .selected()
                .ok()
                .flatten()
                .is_some_and(|p| p.preset.is_none())
        });
        let profiles = &self.preferences.connections.profiles;
        let count = profiles.iter().filter(|p| p.preset.is_none()).count();
        let mut subtitle = tr("OpenAI-compatible providers").to_owned();
        if count > 0 {
            subtitle.push_str(&format!(" · {count}"));
        }
        details(ui, r, None, tr("Advanced"), &subtitle, false);
        let glyph = if expanded { Icon::Down } else { Icon::Chevron };
        if link_row(ui, r, tr("Advanced"), "", SECONDARY, glyph) {
            self.settings.advanced = Some(!expanded);
            return !expanded;
        }
        expanded
    }

    // The servers that the user added by hand.
    fn manual_rows(&self, ui: &mut Ui) -> Option<Choice> {
        let conns = &self.preferences.connections;
        for p in conns.profiles.iter().filter(|p| p.preset.is_none()) {
            ui.add_space(6.);
            let r = block(ui, HEIGHT);
            card(ui, r, 9, SOFT, BORDER);
            if let Some(choice) = ui
                .push_id(p.id, |ui| {
                    provider_row(ui, r, Some(p), &p.model, true, conns.active == Some(p.id))
                })
                .inner
            {
                return Some(choice);
            }
        }
        ui.add_space(8.);
        let add = block(ui, 34.);
        if button(
            ui,
            add.with_min_x(add.right() - 206.),
            tr("Add provider"),
            Kind::Normal,
        ) {
            return Some(Choice::Edit(Connection::default()));
        }
        None
    }

    fn voice_row(&self, ui: &mut Ui) -> Option<Choice> {
        section(ui, tr("Voice input"));
        let voice = block(ui, HEIGHT);
        card(ui, voice, 10, CLEAR, BORDER);
        details(
            ui,
            voice,
            Some(Logo::Cohere),
            "Cohere",
            crate::speech_setup::MODEL_TITLE.trim_start_matches("Cohere "),
            false,
        );
        link_row(
            ui,
            voice,
            "Cohere",
            if self.speech_setup.busy() {
                tr("Working")
            } else if self.demo() || self.speech_setup.available() {
                tr("Local")
            } else {
                tr("Set up")
            },
            ACCENT,
            Icon::Chevron,
        )
        .then_some(Choice::Voice)
    }
}
