//! Model discovery and voice installation run only on an explicit user action.
use super::*;
use crate::{providers, speech_setup};
use std::sync::mpsc;

#[derive(Default)]
pub(crate) struct VoiceSetup {
    task: Option<mpsc::Receiver<SetupEvent>>,
    status: Option<Result<&'static str>>,
}

enum SetupEvent {
    Progress(&'static str),
    Complete(Result<()>),
}

impl VoiceSetup {
    pub(crate) fn busy(&self) -> bool {
        self.task.is_some()
    }

    fn start(&mut self, install: bool) {
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        self.status = None;
        std::thread::spawn(move || {
            let result = speech_setup::check(install, |msg| {
                let _ = tx.send(SetupEvent::Progress(msg));
            });
            let _ = tx.send(SetupEvent::Complete(result));
        });
    }

    pub(crate) fn poll(&mut self) {
        while let Some(rx) = &self.task {
            match rx.try_recv() {
                Ok(SetupEvent::Progress(message)) => self.status = Some(Ok(message)),
                Ok(SetupEvent::Complete(result)) => {
                    self.status = Some(result.map(|_| "Local transcription ready."));
                    self.task = None;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.status = Some(Err(providers::SPEECH_ERROR));
                    self.task = None;
                }
            }
        }
    }
}

impl App {
    pub(super) fn providers(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Providers and keys"),
            tr("OpenAI receives text and screen images. Audio stays on this Mac."),
        );
        section(ui, tr("Desktop control"));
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
        let [key, selection] = rows(
            ui,
            [("OpenAI", tr("API key")), (tr("Planning model"), &preview)],
        );
        let (status, color) = if self.key_saved {
            (tr("Saved"), SUCCESS)
        } else if self.configured(Provider::OpenAI) {
            (tr("Environment"), SUCCESS)
        } else {
            (tr("Add key"), ACCENT)
        };
        let icon = if self.key_saved {
            Icon::Lock
        } else {
            Icon::Chevron
        };
        if link_row(ui, key, "OpenAI", status, color, icon) {
            self.navigate(Page::Edit(Provider::OpenAI));
            return;
        }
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
                setup.start(!installed);
            }
        }
        if let Some(status) = setup.status {
            let (message, color) = match status {
                Ok(msg) => (msg, SUCCESS),
                Err(error) => (error, WARNING),
            };
            ui.add(Label::new(RichText::new(tr(message)).font(body(13.)).color(color)).wrap());
        }
        if !installed && !self.demo() {
            ui.add_space(8.);
            ui.hyperlink_to(
                tr("How to install uv"),
                "https://docs.astral.sh/uv/getting-started/installation/",
            );
        }
    }

    pub(super) fn model_editor(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Planning model"),
            tr("Use a Responses model with vision, strict tools and low reasoning effort."),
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
                self.notice = Some("Add an OpenAI key to get started.");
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
        let mut setup = VoiceSetup {
            task: Some(receiver),
            status: None,
        };
        sender.send(SetupEvent::Progress("Loading…")).unwrap();
        setup.poll();
        assert!(setup.busy());
        drop(sender);
        setup.poll();
        assert!(!setup.busy());
        assert_eq!(setup.status, Some(Err(providers::SPEECH_ERROR)));
    }

    #[test]
    fn demo_explains_the_models_without_offering_network_actions() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Keys, None, None);
        for (page, expected) in [
            (Page::Keys, providers::DEFAULT_MODEL),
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
            assert!(!visible(tr("Install voice")));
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
