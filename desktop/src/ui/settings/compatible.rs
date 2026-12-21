//! Profile selection and editing. Network requests only follow a button press.
use super::*;
use crate::providers;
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
        Id::new("secret")
    } else {
        ui.id().with(title)
    };
    let response = ui.place(
        r.shrink2(vec2(12., 3.)),
        TextEdit::singleline(value)
            .id(id)
            .password(secret)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .vertical_align(Align::Center)
            .font(body(14.))
            .char_limit(limit)
            .frame(false),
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

fn preview(value: &str, max: usize) -> String {
    let mut s = value.chars().take(max).collect::<String>();
    if s.len() < value.len() {
        s.push('…');
    }
    s
}

impl App {
    pub(super) fn connection_rows(&mut self, ui: &mut Ui) {
        section(
            ui,
            if platform::DESKTOP_CONTROL {
                tr("Desktop control")
            } else {
                tr("Conversation")
            },
        );
        let active = self.preferences.connections.active;
        let mut select = None;
        let mut edit = None;
        let model = if self.demo() {
            self.preferences.model.clone()
        } else {
            providers::model_override().unwrap_or_else(|| self.preferences.model.clone())
        };
        let standard = (None, "OpenAI / ChatGPT", model.as_str());
        for (id, name, model) in std::iter::once(standard).chain(
            self.preferences
                .connections
                .compatible
                .iter()
                .map(|p| (Some(p.id), p.name.as_str(), p.model.as_str())),
        ) {
            ui.push_id(id, |ui| {
                let [row] = rows(ui, [(&preview(name, 30), &preview(model, 44))]);
                let slot = rect(row.right() - 114., row.center().y - 17., 98., 34.);
                let choice = if id.is_some() {
                    slot.translate(vec2(-110., 0.))
                } else {
                    slot
                };
                if id == active {
                    value(ui, choice.expand2(vec2(8., 0.)), tr("Active"), SUCCESS);
                } else if self.account_task.is_none() && button(ui, choice, tr("Use"), Kind::Normal)
                {
                    select = Some(id);
                }
                if let Some(id) = id
                    && self.account_task.is_none()
                    && button(ui, slot, tr("Edit"), Kind::Normal)
                {
                    edit = Some(id);
                }
            });
        }
        if let Some(id) = select {
            let mut next = self.preferences.clone();
            next.connections.active = id;
            if let Err(e) = self.apply_connections(next) {
                self.notice = Some(e);
            }
            return;
        }
        if let Some(id) = edit {
            let Ok(profile) = self.preferences.connection(id).cloned() else {
                return;
            };
            self.navigate(Page::Compatible);
            self.settings.connection = profile;
            return;
        }
        if self.account_task.is_none() {
            let [row] = rows(
                ui,
                [(
                    tr("OpenAI compatible"),
                    tr("Connect a server that supports Chat Completions."),
                )],
            );
            if link_row(
                ui,
                row,
                "add-provider",
                tr("Add provider"),
                ACCENT,
                Icon::Chevron,
            ) {
                self.navigate(Page::Compatible);
            }
        }
    }

    fn apply_connections(&mut self, next: Preferences) -> Result<()> {
        next.validate()?;
        if let Some(profile) = &self.profile {
            profile.save_connections(&next)?;
        }
        self.preferences = next;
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
        self.settings.listing = Some(rx);
        self.settings.models.clear();
        self.settings.filter.clear();
        std::thread::spawn(move || {
            let _ = tx.send(providers::list_compatible(&draft, token));
        });
        Ok(())
    }

    pub(super) fn compatible_editor(&mut self, ui: &mut Ui) {
        if self.remove {
            heading(
                ui,
                tr("Remove provider"),
                tr("The connection and its token will be removed from this computer."),
            );
            let p = &self.settings.connection;
            rows(ui, [(&preview(&p.name, 32), &preview(&p.url, 60))]);
            if self.preferences.connections.active == Some(p.id) {
                section(ui, tr("OpenAI / ChatGPT will become active."));
            }
            return;
        }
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
            "OpenRouter",
            40,
            false,
        );
        if field(
            ui,
            top.with_min_x(split + 7.),
            tr("API base URL"),
            &mut draft.url,
            "https://openrouter.ai/api/v1",
            2048,
            false,
        )
        .changed()
        {
            self.secret = Secret::default();
            self.settings.connection.model.clear();
            self.clear_catalogue();
        }
        ui.add_space(14.);
        let token = block(ui, 68.);
        let hint = if self.reusable() {
            tr("Leave blank to keep the saved token")
        } else {
            tr("Paste your API token")
        };
        if field(
            ui,
            token,
            tr("API token"),
            &mut self.secret,
            hint,
            1024,
            true,
        )
        .changed()
        {
            self.clear_catalogue();
        }
        ui.add_space(14.);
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
        ui.add_space(12.);
        ui.add(Label::new(RichText::new(tr("Loading the list sends no screenshot or transcript. Listed models may lack required capabilities.")).font(body(12.5)).color(SECONDARY)).wrap());
        if !self.settings.models.is_empty() {
            self.model_picker(ui);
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

    fn clear_catalogue(&mut self) {
        self.settings.listing = None;
        self.settings.models.clear();
        self.settings.filter.clear();
        self.notice = None;
    }

    pub(super) fn poll_catalogue(&mut self) {
        if let Some(rx) = &self.settings.listing {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(models)) if !models.is_empty() => self.settings.models = models,
                Ok(Err(error)) => self.notice = Some(error),
                _ => self.notice = Some("No models listed. Enter an ID manually."),
            }
            self.settings.listing = None;
        }
    }

    fn model_picker(&mut self, ui: &mut Ui) {
        ui.add_space(10.);
        let row = block(ui, 35.);
        ui.place(
            row,
            TextEdit::singleline(&mut self.settings.filter)
                .id_salt("model-filter")
                .font(body(14.))
                .hint_text(tr("Filter by name or ID"))
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.);
        let query = self.settings.filter.trim().to_lowercase();
        let matches: Vec<_> = self
            .settings
            .models
            .iter()
            .filter(|m| {
                m.id.to_lowercase().contains(&query) || m.name.to_lowercase().contains(&query)
            })
            .collect();
        if matches.is_empty() {
            ui.label(tr("No matching models."));
            return;
        }
        let chosen = &mut self.settings.connection.model;
        ScrollArea::vertical()
            .id_salt("compatible-models")
            .max_height(152.)
            .auto_shrink([false, true])
            .show_rows(ui, 48., matches.len(), |ui, range| {
                for i in range {
                    let model = matches[i];
                    let r = block(ui, 48.);
                    let hit = hit(ui, r, &model.id, &model.id).on_hover_text(&model.id);
                    if *chosen == model.id || hit.hovered() {
                        ui.painter().rect_filled(
                            r,
                            6,
                            if *chosen == model.id { SELECTED } else { SOFT },
                        );
                    }
                    let at = r.left_top() + vec2(12., 14.);
                    label(ui, at, &preview(&model.name, 55), strong(13.), TEXT);
                    label(
                        ui,
                        at + vec2(0., 19.),
                        &preview(&model.id, 70),
                        body(12.),
                        SECONDARY,
                    );
                    if *chosen == model.id {
                        icon(
                            ui,
                            r.right_center() - vec2(24., 0.),
                            Icon::Check,
                            SUCCESS,
                            16.,
                        );
                    }
                    if hit.clicked() {
                        chosen.clone_from(&model.id);
                        self.notice = None;
                    }
                }
            });
    }

    pub(super) fn save_compatible(&mut self) {
        if let Err(message) = self.commit_compatible() {
            self.notice = Some(message);
        }
    }

    fn commit_compatible(&mut self) -> Result<()> {
        let draft = &self.settings.connection;
        let old = self.preferences.connection(draft.id).ok().cloned();
        let token = self.secret.trim();
        let next = if self.remove {
            let mut next = self.preferences.clone();
            next.connections.compatible.retain(|p| p.id != draft.id);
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
    use crate::config::Compatible;

    #[test]
    fn select_a_filtered_model_then_switch_back_to_the_builtin_provider() {
        use eframe::egui::Event as Input;
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Keys, None, None);
        let screen = Rect::from_min_size(Pos2::ZERO, size(Page::Keys));
        let frame = |app: &mut App, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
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
        click(&mut app, tr("Add provider"));
        assert_eq!(app.page, Page::Compatible);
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
        click(&mut app, "Vision 349");
        assert_eq!(app.settings.connection.model, "vendor/model-349");
        click(&mut app, tr("Save and use"));
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.preferences.selected().unwrap().unwrap().name, "Example");
        click(&mut app, tr("Use"));
        assert!(app.preferences.connections.active.is_none());
        assert_eq!(app.preferences.connections.compatible.len(), 1);
    }

    #[test]
    fn compatible_editor_cancels_changes_and_can_remove_an_active_connection() {
        let mut app = App::initialize(None, Page::Keys, None, None);
        app.navigate(Page::Compatible);
        app.settings.connection = Compatible {
            name: "Test".into(),
            url: "https://example.org/v1".into(),
            model: "sample/vision".into(),
            ..Default::default()
        };
        app.secret = Secret::new("fixture-value".into());
        app.save_compatible();
        assert_eq!(app.page, Page::Keys);
        assert!(app.secret.is_empty());
        let saved = app.preferences.selected().unwrap().unwrap().clone();
        app.navigate(Page::Compatible);
        app.settings.connection = saved.clone();
        app.settings.connection.url = "https://changed.example.org/v1".into();
        app.save_compatible();
        assert_eq!(app.page, Page::Compatible);
        assert!(app.notice.is_some());
        app.navigate(Page::Keys);
        assert_eq!(app.preferences.selected().unwrap(), Some(&saved));
        app.navigate(Page::Compatible);
        app.settings.connection = saved;
        app.remove = true;
        app.save_compatible();
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.preferences, Preferences::default());
    }

    #[test]
    fn old_listings_are_discarded_when_the_endpoint_or_token_changes() {
        let mut app = App::initialize(None, Page::Compatible, None, None);
        let (tx, rx) = mpsc::channel();
        app.settings.listing = Some(rx);
        app.clear_catalogue();
        assert!(tx.send(Ok(vec![])).is_err());
        assert!(app.settings.models.is_empty());
        app.preferences.connections.active = Some(crate::config::ConnectionId::new_v4());
        app.key_saved = false;
        assert!(!app.provider_ready());
    }
}
