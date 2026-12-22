//! First-run setup and settings share one cancellable job across page changes.
use super::*;
use crate::{
    providers,
    speech_setup::{self, Failure, Installation, Operation, Outcome, Part, Progress},
};
use futures_util::FutureExt;
use tokio::{sync::watch, task::JoinHandle};

struct SetupJob {
    progress: watch::Receiver<Progress>,
    task: JoinHandle<Outcome>,
}

impl Drop for SetupJob {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Files {
    #[default]
    Missing,
    ModelOnly,
    Installed,
}

#[derive(Default)]
pub(crate) struct VoiceSetup {
    files: Files,
    job: Option<SetupJob>,
    result: Option<Outcome>,
}

impl VoiceSetup {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(crate) fn refresh(&mut self) {
        if self.busy() {
            return;
        }
        self.files = match Installation::discover() {
            Ok(f) if f.require_files().is_ok() => Files::Installed,
            Ok(f) if f.weights_present() => Files::ModelOnly,
            _ => Files::Missing,
        };
    }

    pub(crate) fn available(&self) -> bool {
        self.files == Files::Installed && !self.busy() && !matches!(self.result, Some(Err(_)))
    }

    fn start(&mut self, operation: Operation) {
        if self.busy() {
            return;
        }
        let (tx, progress) = watch::channel(Progress::Stage("Preparing voice input…"));
        let task = crate::runtime().spawn(speech_setup::check(operation, move |state| {
            tx.send_replace(state);
        }));
        self.job = Some(SetupJob { progress, task });
    }

    pub(crate) fn poll(&mut self) {
        let Some(job) = &mut self.job else { return };
        let Some(outcome) = (&mut job.task).now_or_never() else {
            return;
        };
        self.job = None;
        self.refresh();
        match outcome {
            Ok(result) => self.result = Some(result),
            Err(error) if error.is_cancelled() => {}
            Err(_) => self.result = Some(Err(providers::SPEECH_ERROR.into())),
        }
    }
}

impl App {
    pub(super) fn voice_settings(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Voice input"),
            if platform::DESKTOP_CONTROL {
                tr("Speech is transcribed locally. Audio stays on this computer.")
            } else {
                tr("Audio stays on this computer. The selected provider receives text only.")
            },
        );
        section(ui, tr("Transcription provider"));
        self.speech_setup.show(ui, self.demo());
        ui.add_space(12.);
        let [shortcut, _] = rows(
            ui,
            [
                (
                    tr("Voice shortcut"),
                    tr("Start or end a conversation from the bar."),
                ),
                (
                    tr("Microphone"),
                    tr("Access is requested when you first start listening."),
                ),
            ],
        );
        if link_row(
            ui,
            shortcut,
            tr("Change shortcut"),
            &self.shortcut_status(),
            ACCENT,
            Icon::Chevron,
        ) {
            self.navigate(Page::Personalize);
        }

        self.data_handling(ui);
    }

    fn data_handling(&self, ui: &mut Ui) {
        section(ui, tr("Data handling"));
        let data = block(ui, 84.);
        card(ui, data, 10, CLEAR, BORDER);
        let audio = data.with_max_y(data.center().y);
        let requests = data.with_min_y(data.center().y);
        line(ui, data.left_center(), data.right_center(), BORDER);
        let title = if platform::DESKTOP_CONTROL {
            tr("Text and screenshots")
        } else {
            tr("Text")
        };
        label(
            ui,
            audio.left_center() + vec2(20., 0.),
            tr("Microphone audio"),
            body(13.),
            TEXT,
        );
        label(
            ui,
            requests.left_center() + vec2(20., 0.),
            title,
            body(13.),
            TEXT,
        );
        value(ui, audio, &format!("Cohere · {}", tr("Local")), SECONDARY);
        let destination = match self.preferences.selected() {
            Ok(Some(connection)) => connection.name.as_str(),
            Ok(None) => "OpenAI",
            Err(_) => tr("Unavailable"),
        };
        value(
            ui,
            requests,
            &connections::preview(destination, 24),
            SECONDARY,
        );
    }
}

fn progress_bar(ui: &mut Ui, track: Rect, percent: Option<u8>) {
    ui.painter().rect_filled(track, 3, BORDER);
    if let Some(n) = percent {
        let end = track.left() + track.width() * n as f32 / 100.;
        ui.painter().rect_filled(track.with_max_x(end), 3, ACCENT);
    } else {
        let x = if platform::reduce_motion() {
            0.5
        } else {
            ui.input(|i| i.time.sin() as f32) * 0.5 + 0.5
        };
        let w = track.width() * 0.25;
        let start = track.left() + (track.width() - w) * x;
        ui.painter()
            .rect_filled(rect(start, track.top(), w, 5.), 3, ACCENT);
    }
}

impl VoiceSetup {
    fn show(&mut self, ui: &mut Ui, demo: bool) {
        let card_rect = block(ui, if self.busy() { 102. } else { 80. });
        card(ui, card_rect, 10, SOFT, BORDER);
        let origin = card_rect.min + vec2(20., 40.);
        catalog::Logo::Cohere.paint(ui, origin + vec2(14., 0.));
        let text = origin + vec2(44., 0.);
        let button_rect =
            Rect::from_center_size(pos2(card_rect.right() - 104., origin.y), vec2(176., 34.));
        let title = speech_setup::MODEL_TITLE;
        label(ui, text - vec2(0., 11.), title, strong(14.), TEXT);
        let detail = |message: &str, color| {
            let width = button_rect.left() - text.x - 10.;
            let galley = ui
                .painter()
                .layout(message.to_owned(), body(12.5), color, width);
            ui.painter().galley(text + vec2(0., 3.), galley, color);
        };
        if demo {
            detail(tr(speech_setup::MODEL_DETAIL), SECONDARY);
            value(ui, card_rect, tr("Demo"), SECONDARY);
            return;
        }
        if let Some(job) = &self.job {
            let progress = *job.progress.borrow();
            let mut status = tr(progress.label()).to_owned();
            if let Some(n) = progress.percent() {
                status.push_str(&format!("  {n}%"));
            }
            detail(&status, ACCENT);
            if button(ui, button_rect, tr("Cancel"), Kind::Normal) {
                job.task.abort();
            }
            let track = rect(origin.x, origin.y + 38., card_rect.width() - 40., 5.);
            progress_bar(ui, track, progress.percent());
            return;
        }
        let (hint, color, action, op) = self.offer();
        detail(tr(hint), color);
        if button(
            ui,
            button_rect,
            tr(action),
            if op == Operation::Check {
                Kind::Normal
            } else {
                Kind::Primary
            },
        ) {
            self.start(op);
        }
        if let Some(Err(error)) = self.result {
            ui.add_space(8.);
            ui.add(
                Label::new(
                    RichText::new(tr(error.into()))
                        .font(body(13.))
                        .color(WARNING),
                )
                .wrap(),
            );
        }
    }

    // What to say about the installed files, and the next step.
    fn offer(&self) -> (&'static str, Color32, &'static str, Operation) {
        let installed = self.files == Files::Installed;
        match self.result {
            Some(Err(Failure::Damaged(part))) => (
                match part {
                    Part::Model => "Model verification failed",
                    Part::Runtime => "Voice test failed",
                },
                WARNING,
                "Repair",
                Operation::Repair(part),
            ),
            Some(Err(Failure::Other(_))) => {
                ("Setup interrupted", WARNING, "Retry", Operation::Install)
            }
            Some(Ok(())) if installed => (
                "Local transcription ready.",
                SUCCESS,
                "Test voice",
                Operation::Check,
            ),
            _ if installed => (
                "Installed · test without the microphone",
                SECONDARY,
                "Test voice",
                Operation::Check,
            ),
            _ if self.files == Files::ModelOnly => (
                "Model found · set up the runtime",
                SECONDARY,
                "Set up voice",
                Operation::Install,
            ),
            _ => (
                speech_setup::MODEL_DETAIL,
                SECONDARY,
                "Download model",
                Operation::Install,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_survives_navigation_and_cancels_without_starting_another_job() {
        let mut app = App::initialize(None, Page::Keys, None, None);
        let (send, progress) = watch::channel(Progress::Download(42));
        let task = crate::runtime().spawn(std::future::pending());
        let id = task.id();
        app.speech_setup.job = Some(SetupJob { progress, task });
        app.navigate(Page::Bar);
        assert!(!app.speech_setup.available());
        app.navigate(Page::Voice);
        app.speech_setup.start(Operation::Install);
        let job = app.speech_setup.job.as_mut().unwrap();
        assert_eq!(job.task.id(), id);
        assert_eq!(job.progress.borrow().percent(), Some(42));
        send.send_replace(Progress::Verify(7));
        assert_eq!(*job.progress.borrow(), Progress::Verify(7));
        job.task.abort();
        assert!(
            crate::runtime()
                .block_on(&mut job.task)
                .unwrap_err()
                .is_cancelled()
        );
    }

    #[test]
    fn missing_cached_verified_and_failed_models_offer_the_right_action() {
        let ctx = Context::default();
        setup(&ctx);
        for (files, result, expected) in [
            (Files::Missing, None, "Download model"),
            (Files::ModelOnly, None, "Set up voice"),
            (Files::Installed, None, "Test voice"),
            (Files::Installed, Some(Ok(())), "Local transcription ready."),
            (
                Files::Installed,
                Some(Err(Failure::Damaged(Part::Model))),
                "Repair",
            ),
            (
                Files::Installed,
                Some(Err(Failure::Damaged(Part::Runtime))),
                "Repair",
            ),
            (
                Files::Missing,
                Some(Err(Failure::Other(providers::SPEECH_ERROR))),
                "Retry",
            ),
        ] {
            let mut state = VoiceSetup {
                files,
                result,
                job: None,
            };
            let frame = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(505., 180.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| state.show(ui, false));
                },
            );
            assert!(
                frame.shapes.iter().any(|s| matches!(&s.shape,
                Shape::Text(t) if t.galley.text() == tr(expected))),
                "{expected}"
            );
            assert!(!state.busy());
            if let Some(Err(Failure::Damaged(part))) = result {
                assert_eq!(state.offer().3, Operation::Repair(part));
            }
            assert_eq!(
                state.available(),
                files == Files::Installed && !matches!(result, Some(Err(_)))
            );
        }
    }
}
