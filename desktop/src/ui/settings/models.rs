//! Model discovery runs only on an explicit user action.
use super::*;
use crate::providers;
use std::sync::mpsc;

fn model_label() -> &'static str {
    if platform::DESKTOP_CONTROL {
        tr("Planning model")
    } else {
        tr("Conversation model")
    }
}

impl App {
    pub(super) fn providers(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Providers and keys"),
            if platform::DESKTOP_CONTROL {
                tr("OpenAI receives text and screen images. Audio stays on this Mac.")
            } else {
                tr("Audio stays local. OpenAI receives text and any image you attach.")
            },
        );
        section(
            ui,
            if platform::DESKTOP_CONTROL {
                tr("Desktop control")
            } else {
                tr("Conversation")
            },
        );
        let override_active = !self.demo() && providers::model_override().is_some();
        let model = if override_active {
            providers::model_name(&self.preferences.model)
                .unwrap_or_else(|_| tr("Invalid model ID").into())
        } else {
            self.preferences.model.clone()
        };
        let mut preview: String = model.chars().take(34).collect();
        if model.len() > preview.len() {
            preview.push('…');
        }
        let key_hint = if matches!(self.account, Ok(Some(_))) {
            tr("Sign out of ChatGPT to use this key.")
        } else {
            tr("API key")
        };
        let [account, key, selection] = rows(
            ui,
            [
                ("ChatGPT", self.account_label()),
                ("OpenAI", key_hint),
                (model_label(), &preview),
            ],
        );
        self.account_row(ui, account);
        let (status, color) = if self.key_saved {
            (tr("Saved"), SUCCESS)
        } else if !self.demo() && Provider::OpenAI.environment() {
            (tr("Environment"), SUCCESS)
        } else {
            (tr("Add key"), ACCENT)
        };
        let icon = if self.key_saved {
            Icon::Lock
        } else {
            Icon::Chevron
        };
        if self.account_task.is_some() {
            value(ui, key, status, SECONDARY);
        } else if link_row(ui, key, "OpenAI", status, color, icon) {
            self.navigate(Page::Edit(Provider::OpenAI));
            return;
        }
        if self.account_task.is_some() {
            value(ui, selection, tr("Working"), SECONDARY);
        } else if override_active {
            value(ui, selection, "OSKV_MODEL", SECONDARY);
        } else if link_row(
            ui,
            selection,
            model_label(),
            tr("Change"),
            ACCENT,
            Icon::Chevron,
        ) {
            self.navigate(Page::Model);
            return;
        }
        self.voice_card(ui);
    }

    pub(super) fn model_editor(&mut self, ui: &mut Ui) {
        heading(
            ui,
            model_label(),
            if platform::DESKTOP_CONTROL {
                tr("Use a Responses model with vision, strict tools and low reasoning effort.")
            } else {
                tr("Use a Responses model with streaming and low reasoning effort.")
            },
        );
        section(ui, tr("OpenAI model ID"));
        let r = block(ui, 46.);
        card(ui, r, 7, SOFT, OUTLINE);
        let response = ui.place(
            r.shrink2(vec2(13., 4.)),
            TextEdit::singleline(&mut self.draft.model)
                .id_salt("model-id")
                .desired_width(f32::INFINITY)
                .vertical_align(Align::Center)
                .font(body(14.))
                .char_limit(128)
                .frame(false),
        );
        if response.has_focus() {
            focus_ring(ui, r);
        }
        if response.changed() {
            self.notice = None;
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.save_model();
            return;
        }
        ui.add_space(14.);
        let actions = block(ui, 36.);
        if button(
            ui,
            actions.with_max_x(actions.left() + 112.),
            tr("Default"),
            Kind::Normal,
        ) {
            self.draft.model = providers::DEFAULT_MODEL.into();
            self.notice = None;
        }
        if self.demo() {
            return;
        }
        if let Some(rx) = self.settings.listing.as_ref() {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    value(ui, actions, tr("Loading models…"), ACCENT);
                    return;
                }
                Ok(Ok(ids)) if !ids.is_empty() => self.settings.models = ids,
                Ok(Err(error)) => self.notice = Some(error),
                _ => self.notice = Some("No models listed. Enter an ID manually."),
            }
            self.settings.listing = None;
        }
        if button(
            ui,
            actions.with_min_x(actions.right() - 216.),
            tr("Load account models"),
            Kind::Normal,
        ) {
            if !self.configured(Provider::OpenAI) {
                self.notice = Some("Sign in with ChatGPT or add an OpenAI API key.");
                return;
            }
            let (tx, rx) = mpsc::channel();
            self.notice = None;
            self.settings.listing = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(providers::list_models());
            });
        }
        ui.add_space(16.);
        ui.add(Label::new(RichText::new(tr("Loading the list sends no screenshot or transcript. Listed models may lack required capabilities.")).font(body(12.5)).color(SECONDARY)).wrap());
        ui.add_space(8.);
        for model in &self.settings.models {
            if ui
                .selectable_label(
                    self.draft.model == model.id,
                    RichText::new(&model.name).font(body(14.)),
                )
                .on_hover_text(&model.id)
                .clicked()
            {
                self.draft.model.clone_from(&model.id);
                self.notice = None;
            }
        }
    }

    pub(super) fn save_model(&mut self) {
        self.draft.model = self.draft.model.trim().into();
        let save = self.draft.validate().and_then(|()| {
            self.profile
                .as_ref()
                .map_or(Ok(()), |profile| profile.save_preferences(&self.draft))
        });
        match save {
            Ok(()) => {
                self.preferences.model.clone_from(&self.draft.model);
                self.navigate(Page::Keys);
            }
            Err(message) => self.notice = Some(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_explains_the_models_without_offering_network_actions() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Keys, None, None);
        for (page, expected) in [
            (Page::Keys, providers::DEFAULT_MODEL),
            (Page::Voice, tr("Voice input")),
            (Page::Model, tr("OpenAI model ID")),
        ] {
            app.navigate(page);
            let screen = Rect::from_min_size(Pos2::ZERO, size(page));
            let frame = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        app.settings_panel(ui, screen.shrink(PAD));
                    });
                },
            );
            let visible = |label: &str| {
                frame
                    .shapes
                    .iter()
                    .any(|shape| matches!(&shape.shape, Shape::Text(t) if t.galley.text() == label))
            };
            assert!(visible(expected));
            assert!(!visible(tr("Sign in with ChatGPT")));
            assert!(!visible(tr("Download model")));
            assert!(!visible(tr("Load account models")));
            assert!(!app.speech_setup.busy() && app.settings.listing.is_none());
        }
    }

    #[test]
    fn changing_the_model_preserves_the_other_settings_and_can_be_cancelled() {
        let mut app = App::initialize(None, Page::Keys, None, None);
        app.preferences.instructions = "Brief".into();
        app.navigate(Page::Model);
        app.draft.model = "sk-private".into();
        app.save_model();
        assert_eq!(app.page, Page::Model);
        assert!(app.notice.is_some());
        app.navigate(Page::Keys);
        assert_eq!(app.preferences.model, providers::DEFAULT_MODEL);
        app.navigate(Page::Model);
        app.draft.model = " example-1 ".into();
        app.save_model();
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.preferences.model, "example-1");
        assert_eq!(app.preferences.instructions, "Brief");
    }
}
