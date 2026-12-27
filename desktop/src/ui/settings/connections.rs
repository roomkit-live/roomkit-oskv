//! Profile selection and editing. Network requests only follow a button press.
use super::*;
use crate::{
    config::{Connection, REPLY_CHOICES},
    providers,
};
use std::sync::mpsc;

fn field(
    ui: &mut Ui,
    area: Rect,
    title: &str,
    value: &mut String,
    hint: &str,
    limit: usize,
    secret: bool,
) -> Response {
    label(
        ui,
        area.left_top() + vec2(0., 10.),
        title,
        strong(13.),
        TEXT,
    );
    let r = area.with_min_y(area.top() + 26.);
    card(ui, r, 7, SOFT, OUTLINE);
    let id = if secret {
        Id::unique("secret")
    } else {
        ui.scope_id().with(title)
    };
    let response = ui.place(
        r.shrink2(vec2(12., 3.)),
        TextEdit::singleline(value)
            .id(id)
            .password(secret)
            .hint_text(RichText::new(hint).font(body(14.)))
            .desired_width(f32::INFINITY)
            .align(Align2::LEFT_CENTER)
            .font(body(14.))
            .char_limit(limit)
            .frame(FIELD),
    );
    if secret && let Some(mut state) = text_edit::TextEditState::load(ui.ctx(), id) {
        state.clear_undoer();
        state.store(ui.ctx(), id);
    }
    if response.has_focus() {
        focus_ring(ui, r);
    }
    response
}

fn reply_control(ui: &mut Ui, connection: &mut Connection) {
    ui.add_space(16.);
    let r = block(ui, 38.);
    label(
        ui,
        r.left_top() + vec2(0., 9.),
        tr("Longest reply, in tokens"),
        strong(13.),
        TEXT,
    );
    let hint = if connection.preset.is_some() {
        tr("Lower it if requests are refused.")
    } else {
        tr("Raise it if drawings are cut.")
    };
    label(ui, r.left_top() + vec2(0., 29.), hint, body(12.), SECONDARY);
    let mut tokens = connection.reply_tokens();
    let names = REPLY_CHOICES.map(|tokens| tokens.to_string());
    segmented(
        ui,
        r.with_min_x(r.right() - 352.),
        &mut tokens,
        std::array::from_fn::<_, { REPLY_CHOICES.len() }, _>(|i| {
            (REPLY_CHOICES[i], names[i].as_str())
        }),
    );
    if tokens != connection.reply_tokens() {
        connection.set_reply_tokens(tokens);
    }
}

impl App {
    pub(super) fn apply_connections(&mut self, next: Preferences) -> Result<()> {
        next.validate()?;
        if let Some(profile) = &self.profile {
            profile.save_connections(&next)?;
        }
        self.preferences = next;
        self.typed = Default::default();
        self.navigate(Page::Keys);
        if !self.demo() {
            self.reload();
        }
        Ok(())
    }

    fn reusable(&self) -> bool {
        let draft = &self.settings.connection;
        self.preferences
            .connection(draft.id)
            .is_ok_and(|old| draft.can_reuse(old))
    }

    fn request_models(&mut self) -> Result<()> {
        let draft = self.settings.connection.clone();
        draft.endpoint()?;
        let token = match self.secret.trim() {
            "" if self.reusable() => None,
            "" => Some(Secret::default()),
            value => {
                crate::config::validate(value)?;
                Some(Secret::new(value.to_owned()))
            }
        };
        let (tx, rx) = mpsc::channel();
        self.clear_catalogue();
        self.settings.listing = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(providers::list_connection_models(&draft, token));
        });
        Ok(())
    }

    pub(super) fn connection_editor(&mut self, ui: &mut Ui) {
        if self.remove {
            self.removal_notice(ui);
            return;
        }
        if let Some(preset) = self.settings.connection.preset {
            catalog::Logo::Service(preset).heading(
                ui,
                &self.settings.connection.name,
                &self.settings.connection.url,
            );
        } else {
            self.server_fields(ui);
        }
        ui.add_space(14.);
        self.token_field(ui);
        ui.add_space(14.);
        self.model_field(ui);
        self.model_options(ui);
        if self.settings.connection.chooses_reply() {
            reply_control(ui, &mut self.settings.connection);
        }
        if !self.settings.connection.id.is_nil() {
            ui.add_space(16.);
            let r = block(ui, 34.);
            if button(
                ui,
                r.with_max_x(r.left() + 220.),
                tr("Remove provider"),
                Kind::Danger,
            ) {
                self.secret = Secret::default();
                self.clear_catalogue();
                self.remove = true;
            }
        }
    }

    fn removal_notice(&self, ui: &mut Ui) {
        heading(
            ui,
            tr("Remove provider"),
            tr("The connection and its token will be removed from this computer."),
        );
        let p = &self.settings.connection;
        rows(ui, [(&shorten(&p.name, 32), &shorten(&p.url, 60))]);
        if self.preferences.connections.active == Some(p.id) {
            section(ui, tr("OpenAI / ChatGPT will become active."));
        }
    }

    fn server_fields(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("OpenAI compatible"),
            if platform::DESKTOP_CONTROL {
                tr("Use a trusted server with vision, tool calls and streaming.")
            } else {
                tr("Use a trusted server with tool calls and streaming.")
            },
        );
        let top = block(ui, 68.);
        let split = top.left() + top.width() * 0.32;
        let draft = &mut self.settings.connection;
        field(
            ui,
            top.with_max_x(split - 7.),
            tr("Provider name"),
            &mut draft.name,
            tr("My server"),
            40,
            false,
        );
        if field(
            ui,
            top.with_min_x(split + 7.),
            tr("API base URL"),
            &mut draft.url,
            "https://api.example.org/v1",
            2048,
            false,
        )
        .changed()
        {
            self.secret = Secret::default();
            self.settings.connection.model.clear();
            self.clear_catalogue();
        }
    }

    fn token_field(&mut self, ui: &mut Ui) {
        let token = block(ui, 68.);
        if !self.demo()
            && let Some(preset) = self.settings.connection.preset
        {
            use crate::config::Preset;
            let url = match preset {
                Preset::Anthropic => "https://platform.claude.com/keys/api-keys",
                Preset::Google => "https://aistudio.google.com/apikey",
                Preset::OpenRouter => "https://openrouter.ai/keys",
            };
            key_link(ui, token.right_top() + vec2(0., 10.), url);
        }
        let hint = if self.reusable() {
            tr("Leave blank to keep the saved token")
        } else {
            tr("Paste your API key")
        };
        if field(ui, token, tr("API key"), &mut self.secret, hint, 1024, true).changed() {
            self.clear_catalogue();
        }
    }

    fn model_field(&mut self, ui: &mut Ui) {
        let row = block(ui, 68.);
        let limit = row.right() - 194.;
        if field(
            ui,
            row.with_max_x(limit),
            tr("Model ID"),
            &mut self.settings.connection.model,
            tr("Select a model or enter an ID"),
            256,
            false,
        )
        .changed()
        {
            self.notice = None;
        }
        let load = row.with_min_x(limit + 12.).with_min_y(row.top() + 26.);
        self.poll_catalogue();
        if self.settings.listing.is_some() {
            value(ui, load, tr("Loading models…"), ACCENT);
        } else if !self.demo() && button(ui, load, tr("Load models"), Kind::Normal) {
            self.notice = self.request_models().err();
        }
    }

    pub(super) fn save_connection(&mut self) {
        if let Err(message) = self.commit_connection() {
            self.notice = Some(message);
        }
    }

    fn commit_connection(&mut self) -> Result<()> {
        let draft = &self.settings.connection;
        let old = self.preferences.connection(draft.id).ok().cloned();
        let token = self.secret.trim();
        let next = if self.remove {
            let mut next = self.preferences.clone();
            next.connections.profiles.retain(|p| p.id != draft.id);
            if next.connections.active == Some(draft.id) {
                next.connections.active = None;
            }
            next
        } else {
            self.preferences.with_connection(draft.clone(), token)?
        };
        let replacement = if !self.demo() && !self.remove {
            let provider = next
                .selected()?
                .ok_or("Unknown provider. Check Settings.")?;
            if token.is_empty() {
                if !provider.saved()? {
                    return Err("Add a token for the selected provider.");
                }
                None
            } else {
                provider.store(token)?;
                Some(provider.clone())
            }
        } else {
            None
        };
        let new_id = next.connections.active;
        if let Err(e) = self.apply_connections(next) {
            if let Some(provider) = replacement {
                let _ = provider.remove();
            }
            return Err(e);
        }
        if !self.demo()
            && let Some(old) = old
            && Some(old.id) != new_id
        {
            old.remove()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_a_filtered_model_then_switch_back_to_the_builtin_provider() {
        use eframe::egui::Event as Input;
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Keys, None, None);
        let screen = Rect::from_min_size(Pos2::ZERO, size(Page::Keys));
        let frame = |app: &mut App, events| {
            run_frame(
                &ctx,
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                        app.settings_panel(ui, screen.shrink(PAD));
                    });
                },
            )
        };
        let click = |app: &mut App, target: &str| {
            let output = frame(app, vec![]);
            let mut pos = None;
            for shape in output.shapes {
                if let Shape::Text(t) = shape.shape {
                    assert!(!t.galley.text().contains("fixture-token"));
                    if t.galley.text() == target {
                        let center = t.pos + t.galley.size() * 0.5;
                        assert!(shape.clip_rect.contains(center), "{target} clipped");
                        pos = Some(center);
                    }
                }
            }
            let pos = pos.unwrap_or_else(|| panic!("Missing {target}"));
            for pressed in [true, false] {
                let _ = frame(
                    app,
                    vec![
                        Input::PointerMoved(pos),
                        Input::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        click(&mut app, "OpenAI");
        assert_eq!(app.page, Page::OpenAI);
        click(
            &mut app,
            if platform::DESKTOP_CONTROL {
                tr("Planning model")
            } else {
                tr("Conversation model")
            },
        );
        assert_eq!(app.page, Page::Model);
        app.draft.model = "model-49".into();
        let (tx, rx) = mpsc::channel();
        app.settings.listing = Some(rx);
        tx.send(Ok((0..50)
            .map(|i| roomkit_auth::Model {
                name: format!("Display {i}"),
                id: format!("model-{i}"),
            })
            .collect()))
            .unwrap();
        let _ = frame(&mut app, vec![]);
        click(&mut app, "Display 49");
        ctx.memory_mut(|m| m.request_focus(Id::unique("model-filter")));
        let _ = frame(&mut app, vec![Input::Text("display 1".into())]);
        assert_eq!(app.settings.filter, "display 1");
        click(&mut app, "Display 1");
        assert_eq!(app.draft.model, "model-1");
        click(&mut app, tr("Cancel"));
        assert_eq!(app.preferences.model, providers::DEFAULT_MODEL);
        click(&mut app, "OpenAI");
        click(&mut app, tr("Done"));
        for preset in crate::config::Preset::ALL {
            let connection = preset.connection();
            click(&mut app, &connection.name);
            assert_eq!(app.page, Page::Connection);
            assert_eq!(app.settings.connection, connection);
            click(&mut app, tr("Cancel"));
        }
        click(&mut app, "Cohere");
        assert_eq!(app.page, Page::Voice);
        app.navigate(Page::Keys);
        click(&mut app, tr("Advanced"));
        click(&mut app, tr("Add provider"));
        assert_eq!(app.page, Page::Connection);
        app.settings.connection.name = "Example".into();
        app.settings.connection.url = "https://example.org/v1".into();
        app.secret = Secret::new("fixture-token".into());
        app.settings.models = (0..350)
            .map(|i| roomkit_auth::Model {
                name: format!("Vision {i}"),
                id: format!("vendor/model-{i}"),
            })
            .collect();
        app.settings.filter = "MODEL-349".into();
        click(&mut app, tr("High"));
        click(&mut app, "Vision 349");
        assert_eq!(app.settings.connection.model, "vendor/model-349");
        assert_eq!(app.settings.connection.reply_tokens(), 1024);
        click(&mut app, "8192");
        click(&mut app, tr("Save and use"));
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.preferences.selected().unwrap().unwrap().name, "Example");
        assert_eq!(
            app.preferences.selected().unwrap().unwrap().effort,
            crate::config::Effort::High
        );
        assert_eq!(app.preferences.effort, crate::config::Effort::Low);
        let saved = app.preferences.selected().unwrap().unwrap();
        assert_eq!(saved.reply_tokens(), 8192);
        click(&mut app, tr("Use"));
        assert!(app.preferences.connections.active.is_none());
        assert_eq!(app.preferences.connections.profiles.len(), 1);

        click(&mut app, "Google");
        app.settings.connection.model = "gemini-2.5-flash".into();
        app.secret = Secret::new("fixture-token".into());
        click(&mut app, tr("Save and use"));
        assert_eq!(app.page, Page::Keys);
        assert_eq!(
            app.preferences.selected().unwrap().unwrap().preset,
            Some(crate::config::Preset::Google)
        );
        click(&mut app, "Google");
        assert!(app.secret.is_empty());
        assert!(app.reusable());
        click(&mut app, tr("Cancel"));
        let active = app.preferences.connections.active;
        click(&mut app, "OpenAI");
        assert_eq!(app.page, Page::OpenAI);
        assert_eq!(app.preferences.connections.active, active);
        click(&mut app, tr("Done"));
        click(&mut app, tr("Use"));
        assert!(app.preferences.connections.active.is_none());
        click(&mut app, tr("Use"));
        assert_eq!(app.preferences.selected().unwrap().unwrap().name, "Google");
    }

    #[test]
    fn connection_editor_cancels_changes_and_can_remove_an_active_connection() {
        let mut app = App::initialize(None, Page::Keys, None, None);
        app.navigate(Page::Connection);
        app.settings.connection = Connection {
            name: "Test".into(),
            url: "https://example.org/v1".into(),
            model: "sample/vision".into(),
            ..Default::default()
        };
        app.secret = Secret::new("fixture-value".into());
        app.save_connection();
        assert_eq!(app.page, Page::Keys);
        assert!(app.secret.is_empty());
        let saved = app.preferences.selected().unwrap().unwrap().clone();
        app.navigate(Page::Connection);
        app.settings.connection = saved.clone();
        app.settings.connection.url = "https://changed.example.org/v1".into();
        app.save_connection();
        assert_eq!(app.page, Page::Connection);
        assert!(app.notice.is_some());
        app.navigate(Page::Keys);
        assert_eq!(app.preferences.selected().unwrap(), Some(&saved));
        app.navigate(Page::Connection);
        app.settings.connection = saved;
        app.remove = true;
        app.save_connection();
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.preferences, Preferences::default());
    }

    #[test]
    fn another_provider_or_model_never_gets_the_typed_exchanges() {
        type Change = fn(&mut App);
        let changes: [Change; 2] = [
            |app| app.apply_connections(Preferences::default()).unwrap(),
            |app| {
                app.navigate(Page::Model);
                app.draft.model = "example-1".into();
                app.save_model();
            },
        ];
        for change in changes {
            let mut app = App::initialize(None, Page::Bar, None, None);
            app.typed_command("Open the report".into());
            app.finish(Ok("Which one?".into()));
            assert!(app.typed.snapshot().contains("Which one?"));
            change(&mut app);
            assert!(app.typed.snapshot().is_empty());
        }
    }

    #[test]
    fn managing_openai_keeps_the_selected_providers_credentials_separate() {
        let mut app = App::initialize(None, Page::Keys, None, None);
        app.preferences.connections.active = Some(crate::config::ConnectionId::new_v4());
        app.credentials.connection_key = Ok(true);
        assert!(app.provider_ready());
        assert!(!app.configured());
        app.credentials.openai_key = Err(crate::config::VAULT_ERROR);
        app.navigate(Page::OpenAI);
        assert_eq!(app.notice, Some(crate::config::VAULT_ERROR));
        app.navigate(Page::Keys);
        assert_eq!(app.notice, None);
        app.credentials.connection_key = Ok(false);
        app.credentials.openai_key = Ok(true);
        assert!(app.configured());
        assert!(!app.provider_ready());
    }

    #[test]
    fn old_listings_are_discarded_when_the_endpoint_or_token_changes() {
        let mut app = App::initialize(None, Page::Connection, None, None);
        let (tx, rx) = mpsc::channel();
        app.settings.listing = Some(rx);
        app.clear_catalogue();
        assert!(tx.send(Ok(vec![])).is_err());
        assert!(app.settings.models.is_empty());
        app.preferences.connections.active = Some(crate::config::ConnectionId::new_v4());
        app.credentials.connection_key = Ok(false);
        assert!(!app.provider_ready());
    }
}
