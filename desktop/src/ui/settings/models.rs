//! Model discovery and voice installation run only on an explicit user action.
use super::*;
use crate::{
    providers::{self, Setup},
    speech_setup,
};
use std::sync::mpsc;

#[derive(Default)]
pub(crate) struct SetupTask {
    task: Option<mpsc::Receiver<SetupEvent>>,
    status: Option<Result<&'static str>>,
}

enum SetupEvent {
    Progress(&'static str),
    Complete(Result<&'static str>),
}

impl SetupTask {
    pub(crate) fn busy(&self) -> bool {
        self.task.is_some()
    }

    fn start(
        &mut self,
        task: impl FnOnce(&dyn Fn(&'static str)) -> Result<&'static str> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        self.status = None;
        std::thread::spawn(move || {
            let result = task(&|msg| {
                let _ = tx.send(SetupEvent::Progress(msg));
            });
            let _ = tx.send(SetupEvent::Complete(result));
        });
    }

    fn message(&self, ui: &mut Ui) {
        if let Some(status) = self.status {
            let (message, color) = match status {
                Ok(msg) => (msg, SUCCESS),
                Err(error) => (error, WARNING),
            };
            ui.add(Label::new(RichText::new(tr(message)).font(body(13.)).color(color)).wrap());
        }
    }

    pub(crate) fn poll(&mut self) {
        while let Some(rx) = &self.task {
            match rx.try_recv() {
                Ok(SetupEvent::Progress(message)) => self.status = Some(Ok(message)),
                Ok(SetupEvent::Complete(result)) => {
                    self.status = Some(result);
                    self.task = None;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.status = Some(Err("Setup interrupted. Try again."));
                    self.task = None;
                }
            }
        }
    }
}

impl App {
    pub(super) fn providers(&mut self, ui: &mut Ui) {
        let override_active = !self.demo() && providers::model_override().is_some();
        let Ok((backend, model)) = self.active_model() else {
            heading(ui, tr("Providers and keys"), tr("Invalid model ID"));
            return;
        };
        heading(ui, tr("Providers and keys"), tr(backend.privacy));
        section(ui, tr("Desktop control"));
        let mut preview: String = model.chars().take(34).collect();
        if model.len() > preview.len() {
            preview.push('…');
        }
        match backend.setup {
            Setup::Account(p, _) => {
                let [key] = rows(ui, [(p.name, tr("API key"))]);
                let (status, color, icon) = match (self.key_saved, self.configured(p)) {
                    (true, _) => (tr("Saved"), SUCCESS, Icon::Lock),
                    (_, true) => (tr("Environment"), SUCCESS, Icon::Chevron),
                    _ => (tr("Add key"), ACCENT, Icon::Chevron),
                };
                if link_row(ui, key, p.name, status, color, icon) {
                    self.navigate(Page::Edit(p));
                    return;
                }
            }
            Setup::Local {
                action, install, ..
            } => {
                let [row] = rows(ui, [(backend.label, tr("On this Mac"))]);
                let setup = &mut self.model_setup;
                if self.profile.is_none() {
                    value(ui, row, tr("Demo"), SECONDARY);
                } else if setup.busy() {
                    value(ui, row, tr("Working"), ACCENT);
                } else if link_row(ui, row, tr(action), tr(action), ACCENT, Icon::Chevron) {
                    setup.start(move |_| install().map(|()| "Local model ready."));
                }
                setup.message(ui);
            }
        }
        let [selection] = rows(ui, [(tr("Planning model"), &preview)]);
        if override_active {
            value(ui, selection, "OSKV_MODEL", SECONDARY);
        } else if link_row(
            ui,
            selection,
            tr("Planning model"),
            tr("Change"),
            ACCENT,
            Icon::Chevron,
        ) {
            self.navigate(Page::Model);
            return;
        }
        section(ui, tr("Local dictation · optional"));
        let installed = !self.demo()
            && speech_setup::Installation::discover()
                .and_then(|files| files.require_files())
                .is_ok();
        let subtitle = if installed {
            tr("Files found. Test without the microphone.")
        } else {
            tr("Requires uv. About 2.1 GB plus the runtime.")
        };
        let [voice] = rows(
            ui,
            [(
                if installed {
                    tr("Local speech")
                } else {
                    "Cohere Transcribe 2.0 · MLX"
                },
                subtitle,
            )],
        );
        let setup = &mut self.speech_setup;
        if self.profile.is_none() {
            value(ui, voice, tr("Demo"), SECONDARY);
        } else if setup.busy() {
            value(ui, voice, tr("Working"), ACCENT);
        } else {
            let action = if installed {
                tr("Test voice")
            } else {
                tr("Install voice")
            };
            if link_row(ui, voice, action, action, ACCENT, Icon::Chevron) {
                self.notice = None;
                setup.start(move |progress| {
                    speech_setup::check(!installed, progress).map(|()| "Local transcription ready.")
                });
            }
        }
        setup.message(ui);
        if !installed && !self.demo() {
            ui.add_space(8.);
            ui.hyperlink_to(
                tr("How to install uv"),
                "https://docs.astral.sh/uv/getting-started/installation/",
            );
        }
    }

    pub(super) fn model_editor(&mut self, ui: &mut Ui) {
        let selected = providers::backend(self.draft.model.trim()).unwrap_or(&providers::OPENAI);
        heading(ui, tr("Planning model"), tr(selected.privacy));
        let choices = block(ui, 36.);
        let width = (choices.width() + 10.) / providers::BACKENDS.len() as f32;
        for (i, &backend) in providers::BACKENDS.iter().enumerate() {
            let left = choices.left() + i as f32 * width;
            let r = choices.with_min_x(left).with_max_x(left + width - 10.);
            let active = selected.label == backend.label;
            if button(
                ui,
                r,
                backend.label,
                if active { Kind::Primary } else { Kind::Normal },
            ) && !active
            {
                self.draft.model = backend.model.into();
                self.settings.listing = None;
                self.settings.models.clear();
                self.notice = None;
                return;
            }
        }
        let list = match selected.setup {
            Setup::Local { requirements, .. } => {
                section(ui, selected.model);
                ui.add(
                    Label::new(
                        RichText::new(tr(requirements))
                            .font(body(14.))
                            .color(SECONDARY),
                    )
                    .wrap(),
                );
                return;
            }
            Setup::Account(_, list) => list,
        };
        section(ui, tr("Model ID"));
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
            self.draft.model = selected.model.into();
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
            let (tx, rx) = mpsc::channel();
            self.notice = None;
            self.settings.listing = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(list());
            });
        }
        ui.add_space(16.);
        ui.add(Label::new(RichText::new(tr("Loading the list sends no screenshot or transcript. Listed models may lack required capabilities.")).font(body(12.5)).color(SECONDARY)).wrap());
        ui.add_space(8.);
        for id in &self.settings.models {
            if ui
                .selectable_label(self.draft.model == *id, RichText::new(id).font(body(14.)))
                .clicked()
            {
                self.draft.model.clone_from(id);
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
                if !self.demo() {
                    self.reload();
                }
            }
            Err(message) => self.notice = Some(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_setup_cannot_claim_success_after_the_worker_disconnects() {
        let (sender, receiver) = mpsc::channel();
        let mut setup = SetupTask {
            task: Some(receiver),
            status: None,
        };
        sender.send(SetupEvent::Progress("Loading…")).unwrap();
        setup.poll();
        assert!(setup.busy());
        drop(sender);
        setup.poll();
        assert!(!setup.busy());
        assert_eq!(setup.status, Some(Err("Setup interrupted. Try again.")));
    }

    #[test]
    fn demo_explains_the_models_without_offering_network_actions() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Keys, None, None);
        for (model, page, expected) in [
            (
                providers::DEFAULT_MODEL,
                Page::Keys,
                providers::DEFAULT_MODEL,
            ),
            (providers::DEFAULT_MODEL, Page::Model, tr("Model ID")),
            (providers::uzu::MODEL, Page::Keys, tr("On this Mac")),
            (providers::uzu::MODEL, Page::Model, "Uzu · Qwen4"),
        ] {
            app.preferences.model = model.into();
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
            assert!(!visible(tr("Install voice")));
            assert!(!visible(tr("Install or check · 32 GB")));
            assert!(!app.model_setup.busy());
            assert!(!visible(tr("Load account models")));
            assert!(!app.speech_setup.busy() && app.settings.listing.is_none());
        }
    }

    #[test]
    fn choosing_local_planning_needs_no_key_or_download() {
        let mut app = App::initialize(None, Page::Keys, None, None);
        app.navigate(Page::Model);
        app.draft.model = providers::uzu::MODEL.into();
        app.save_model();
        assert_eq!(app.page, Page::Keys);
        assert_eq!(app.credential(), Ok(None));
        assert!(!app.model_setup.busy() && !app.speech_setup.busy());
        let json = serde_json::to_string(&app.preferences).unwrap();
        let saved: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(saved.model, providers::uzu::MODEL);
        app.navigate(Page::Model);
        app.draft.model = "trymirai/misspelled".into();
        app.save_model();
        assert_eq!(app.page, Page::Model);
        assert_eq!(app.credential(), Ok(None));
        app.draft.model = providers::DEFAULT_MODEL.into();
        app.save_model();
        assert_eq!(app.credential(), Ok(Some(crate::providers::OPENAI_KEY)));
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
