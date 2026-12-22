//! Model discovery runs only on an explicit user action.
use super::*;
use crate::{config::Effort, providers};
use std::sync::mpsc;

fn model_label() -> &'static str {
    if platform::DESKTOP_CONTROL {
        tr("Planning model")
    } else {
        tr("Conversation model")
    }
}

fn model_name(ui: &Ui, r: Rect, m: &roomkit_auth::Model, selected: bool) {
    let left = r.left_center() + vec2(10., 0.);
    let width = r.width() - 52.;
    let split = m.name != m.id;
    ellipsis(
        ui,
        left,
        &m.name,
        strong(13.),
        if selected { ACCENT } else { TEXT },
        if split { width * 0.47 } else { width },
    );
    if split {
        ellipsis(
            ui,
            left + vec2(width * 0.5, 0.),
            &m.id,
            body(12.),
            SECONDARY,
            width * 0.5,
        );
    }
    if selected {
        icon(
            ui,
            r.right_center() - vec2(24., 0.),
            Icon::Check,
            ACCENT,
            16.,
        );
    }
}

fn model_count(ui: &Ui, field: Rect, shown: usize, total: usize, filter: &str) {
    let count = if filter.trim().is_empty() {
        let unit = if shown == 1 {
            tr("model")
        } else {
            tr("models")
        };
        format!("{shown} {unit}")
    } else {
        format!("{shown} / {total}")
    };
    let inset = if filter.is_empty() { 14. } else { 36. };
    ui.painter().text(
        field.right_center() - vec2(inset, 0.),
        Align2::RIGHT_CENTER,
        count,
        body(12.),
        SECONDARY,
    );
}

// True once the user picks a model.
fn model_list(
    ui: &mut Ui,
    matches: &[&roomkit_auth::Model],
    model: &mut String,
    visible: usize,
    reveal: bool,
) -> bool {
    // Show complete rows on first open. Reposition a saved selection once,
    // then leave scrolling to the user until the search changes.
    const ROW: f32 = 36.;
    let panel = block(ui, ROW * visible.min(matches.len()) as f32 + 8.);
    card(ui, panel, 8, CLEAR, BORDER);
    let inner = panel.shrink(4.);
    let mut list = ui.new_child(UiBuilder::new().id_salt("models").max_rect(inner));
    list.set_clip_rect(inner.intersect(ui.clip_rect()));
    list.spacing_mut().scroll = style::ScrollStyle::thin();
    let mut scroll = ScrollArea::vertical()
        .scroll_source(
            scroll_area::ScrollSource::MOUSE_WHEEL | scroll_area::ScrollSource::SCROLL_BAR,
        )
        .auto_shrink([false, false]);
    if reveal {
        let index = matches
            .iter()
            .position(|m| m.id == *model)
            .unwrap_or_default();
        let first = index
            .saturating_sub(1)
            .min(matches.len().saturating_sub(visible));
        scroll = scroll.vertical_scroll_offset(first as f32 * ROW);
    }
    let mut chosen = false;
    scroll.show_rows(&mut list, ROW, matches.len(), |ui, range| {
        for i in range {
            let m = matches[i];
            let r = block(ui, ROW);
            let selected = *model == m.id;
            let response = hit(ui, r, &m.id, &m.name).on_hover_text(&m.id);
            if selected || response.hovered() {
                ui.painter()
                    .rect_filled(r, 6, if selected { SELECTED } else { SOFT });
            }
            model_name(ui, r, m, selected);
            if response.clicked() {
                model.clone_from(&m.id);
                chosen = true;
            }
        }
    });
    chosen
}

impl App {
    pub(super) fn openai_model(&self) -> String {
        if self.demo() {
            self.preferences.model.clone()
        } else {
            providers::model_name(&self.preferences.model)
                .unwrap_or_else(|_| tr("Invalid model ID").into())
        }
    }
    pub(super) fn openai_settings(&mut self, ui: &mut Ui) {
        catalog::Logo::OpenAI.heading(
            ui,
            "OpenAI",
            tr("Sign in with ChatGPT or add an OpenAI API key."),
        );
        let override_active = !self.demo() && providers::model_override().is_some();
        let model = self.openai_model();
        let mut preview: String = model.chars().take(34).collect();
        if model.len() > preview.len() {
            preview.push('…');
        }
        let key_hint = if matches!(self.credentials.account, Ok(Some(_))) {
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
        let (status, color) = if self.credentials.openai_key == Ok(true) {
            (tr("Saved"), SUCCESS)
        } else if self.credentials.openai_key.is_err() {
            (tr("Unavailable"), WARNING)
        } else {
            (tr("Add key"), ACCENT)
        };
        let icon = if self.credentials.openai_key == Ok(true) {
            Icon::Lock
        } else {
            Icon::Chevron
        };
        if self.credentials.account_task.is_some() {
            value(ui, key, status, SECONDARY);
        } else if link_row(ui, key, "OpenAI", status, color, icon) {
            self.navigate(Page::Edit(Provider::OpenAI));
            return;
        }
        if self.credentials.account_task.is_some() {
            value(ui, selection, tr("Working"), SECONDARY);
        } else if link_row(
            ui,
            selection,
            model_label(),
            if override_active {
                "OSKV_MODEL"
            } else {
                tr("Change")
            },
            ACCENT,
            Icon::Chevron,
        ) {
            self.navigate(Page::Model);
        }
    }

    pub(super) fn model_editor(&mut self, ui: &mut Ui) {
        heading(
            ui,
            model_label(),
            if platform::DESKTOP_CONTROL {
                tr("Choose a Responses model with vision, tool calls and streaming.")
            } else {
                tr("Choose a Responses model with tool calls and streaming.")
            },
        );
        if !self.demo() && providers::model_override().is_some() {
            rows(
                ui,
                [(
                    "OSKV_MODEL",
                    connections::preview(&self.openai_model(), 40).as_str(),
                )],
            );
            effort_control(ui, &mut self.draft.effort);
            return;
        }
        section(ui, tr("OpenAI model ID"));
        if self.model_id_field(ui) {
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
            self.draft.effort = Effort::default();
            self.settings.reveal_model = true;
            self.notice = None;
        }
        self.poll_catalogue();
        if self.settings.listing.is_some() {
            value(ui, actions, tr("Loading models…"), ACCENT);
        } else if !self.demo()
            && button(
                ui,
                actions.with_min_x(actions.right() - 216.),
                tr("Load account models"),
                Kind::Normal,
            )
        {
            if !self.configured() {
                self.notice = self
                    .credentials
                    .openai_key
                    .err()
                    .or(Some("Sign in with ChatGPT or add an OpenAI API key."));
                return;
            }
            self.load_account_models();
        }
        self.model_options(ui);
    }

    // True once Enter was pressed.
    fn model_id_field(&mut self, ui: &mut Ui) -> bool {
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
        response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    }

    fn load_account_models(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.clear_catalogue();
        self.settings.listing = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(providers::list_models());
        });
    }

    pub(super) fn clear_catalogue(&mut self) {
        self.settings.listing = None;
        self.settings.models.clear();
        self.settings.filter.clear();
        self.notice = None;
    }

    pub(super) fn poll_catalogue(&mut self) {
        if let Some(rx) = &self.settings.listing {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(models)) if !models.is_empty() => {
                    self.settings.models = models;
                    self.settings.reveal_model = true;
                }
                Ok(Err(error)) => self.notice = Some(error),
                _ => self.notice = Some("No models listed. Enter an ID manually."),
            }
            self.settings.listing = None;
        }
    }

    pub(super) fn model_options(&mut self, ui: &mut Ui) {
        if self.page == Page::Model {
            effort_control(ui, &mut self.draft.effort);
        } else {
            effort_control(ui, &mut self.settings.connection.effort);
        }
        ui.add_space(14.);
        if self.settings.models.is_empty() {
            if !self.demo() {
                let hint = block(ui, 20.);
                label(
                    ui,
                    hint.left_center(),
                    tr("Loading models sends no screenshots or transcripts."),
                    body(12.5),
                    SECONDARY,
                );
            }
            return;
        }

        let field = block(ui, 36.);
        let search = search_field(
            ui,
            field,
            Id::new("model-filter"),
            &mut self.settings.filter,
            tr("Filter by name or ID"),
            86.,
        );
        let query = self.settings.filter.trim().to_lowercase();
        let matches: Vec<_> = self
            .settings
            .models
            .iter()
            .filter(|m| {
                query.is_empty()
                    || m.id.to_lowercase().contains(&query)
                    || m.name.to_lowercase().contains(&query)
            })
            .collect();
        let total = self.settings.models.len();
        model_count(ui, field, matches.len(), total, &self.settings.filter);
        ui.add_space(6.);
        if matches.is_empty() {
            let empty = block(ui, 42.);
            center(
                ui,
                empty.center(),
                tr("No matching models."),
                body(13.),
                SECONDARY,
            );
            return;
        }

        let model = if self.page == Page::Model {
            &mut self.draft.model
        } else {
            &mut self.settings.connection.model
        };
        let visible = if self.settings.connection.id.is_nil() {
            4
        } else {
            3
        };
        let reveal = std::mem::take(&mut self.settings.reveal_model) || search.changed();
        if model_list(ui, &matches, model, visible, reveal) {
            self.notice = None;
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
                self.preferences.effort = self.draft.effort;
                self.navigate(Page::Keys);
            }
            Err(message) => self.notice = Some(message),
        }
    }
}

fn effort_control(ui: &mut Ui, effort: &mut Effort) {
    ui.add_space(16.);
    let r = block(ui, 38.);
    label(
        ui,
        r.left_top() + vec2(0., 9.),
        tr("Reasoning effort"),
        strong(13.),
        TEXT,
    );
    let hint = match effort {
        Effort::Low => tr("Recommended for faster responses."),
        Effort::Auto => tr("The provider chooses the effort."),
        _ => tr("Support varies by model."),
    };
    label(ui, r.left_top() + vec2(0., 29.), hint, body(12.), SECONDARY);
    segmented(
        ui,
        r.with_min_x(r.right() - 352.),
        effort,
        [
            (Effort::Low, tr("Low")),
            (Effort::Medium, tr("Medium")),
            (Effort::High, tr("High")),
            (Effort::Auto, tr("Auto")),
        ],
    );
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
        app.draft.effort = Effort::High;
        app.save_model();
        assert_eq!(app.page, Page::Model);
        assert!(app.notice.is_some());
        app.navigate(Page::Keys);
        assert_eq!(app.preferences.model, providers::DEFAULT_MODEL);
        app.navigate(Page::Model);
        assert_eq!(app.draft.effort, Effort::Low);
        app.draft.effort = Effort::Medium;
        app.draft.model = " example-1 ".into();
        app.save_model();
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.preferences.model, "example-1");
        assert_eq!(app.preferences.effort, Effort::Medium);
        assert_eq!(app.preferences.instructions, "Brief");
    }
}
