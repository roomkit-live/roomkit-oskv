//! Transfer one inference to the final voice job. Neither request owns a writer.
use super::*;

enum Output {
    Preview(Decision),
    Text(String),
    Final(Result<Decision>),
}

pub struct Prepared {
    trace: crate::telemetry::Trace,
    frame: Arc<Frame>,
    send: Sender<Output>,
    results: Receiver<Output>,
}

impl Prepared {
    pub(super) fn new(
        frame: Arc<Frame>,
        trace: crate::telemetry::Trace,
    ) -> (Self, impl FnOnce(Decision) + Send + 'static) {
        let (send, results) = mpsc::channel();
        let preview = send.clone();
        (
            Self {
                trace,
                frame,
                send,
                results,
            },
            move |decision| {
                let _ = preview.send(Output::Preview(decision));
            },
        )
    }

    fn valid(before: &Frame, decision: &Decision, now: &Frame) -> bool {
        let (_, Decision::Act(_, actions, _)) = decision.parts() else {
            return false;
        };
        before.pid == now.pid
            && before.started.elapsed() < MAX_AGE
            && !actions.is_empty()
            && actions.iter().all(|a| {
                !matches!(a, Action::Observe)
                    && a.validate(before.screen.pixels.dimensions()).is_ok()
                    && a.change(&before.screen, &now.screen, a.control(&before.screen))
                        .is_none()
            })
    }

    pub(crate) fn decide(
        self,
        model: &Planner,
        current: Arc<Frame>,
        mut text: impl FnMut(&str) -> Result<()>,
    ) -> Result<(Arc<Frame>, Decision)> {
        if self.frame.pid != current.pid || self.frame.started.elapsed() >= MAX_AGE {
            return model
                .decide(&current.screen.pixels, text)
                .map(|d| (current, d));
        }
        // A completed preview costs no extra request. If it is still in
        // flight at the endpoint, start the normal request immediately.
        if let Ok(Output::Preview(d)) = self.results.try_recv() {
            if Self::valid(&self.frame, &d, &current) {
                timing!(
                    "OSKV voice · handoff ready frame={} current={}",
                    self.frame.number,
                    current.number
                );
                self.trace.mark("preview.ready");
                return Ok((self.frame, d));
            }
            return model
                .decide(&current.screen.pixels, text)
                .map(|d| (current, d));
        }
        self.trace.mark("preview.race");
        let model = model.clone();
        let frame = current.clone();
        let tx = self.send.clone();
        thread::spawn(move || {
            let decision = model.decide(&frame.screen.pixels, |s| {
                tx.send(Output::Text(s.to_owned()))
                    .map_err(|_| "Command cancelled.")
            });
            let _ = tx.send(Output::Final(decision));
        });
        self.select(current, &mut text)
    }

    fn select(
        self,
        current: Arc<Frame>,
        mut text: impl FnMut(&str) -> Result<()>,
    ) -> Result<(Arc<Frame>, Decision)> {
        // Once the final answer starts streaming, a preview cannot replace
        // it. Dropping the losing channel cannot cancel the winning job.
        drop(self.send);
        let mut streaming = false;
        while let Ok(output) = self.results.recv() {
            match output {
                Output::Text(s) => {
                    streaming = true;
                    text(&s)?;
                }
                Output::Preview(d) if !streaming && Self::valid(&self.frame, &d, &current) => {
                    timing!(
                        "OSKV voice · handoff in_flight frame={} current={}",
                        self.frame.number,
                        current.number
                    );
                    self.trace.mark("preview.won");
                    return Ok((self.frame, d));
                }
                Output::Preview(_) => {}
                Output::Final(result) => {
                    self.trace.mark("full.won");
                    return result.map(|d| (current, d));
                }
            }
        }
        Err("Response interrupted.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation::tests::frame;

    fn clicks() -> Decision {
        Decision::Act(
            "test".into(),
            vec![
                Action::Click { x: 20, y: 25 },
                Action::Click { x: 90, y: 80 },
            ],
            false,
        )
    }

    #[test]
    fn partial_cannot_commit_an_action_that_needs_consent() {
        use crate::confirmation::{Confirmation, Effect};
        let req = Confirmation::parse(Effect::Discard, "the game")
            .unwrap()
            .unwrap();
        let decision = Decision::Confirm("test".into(), Action::Click { x: 20, y: 25 }, req);
        assert!(!Prepared::valid(&frame(1), &decision, &frame(2)));
    }

    #[test]
    fn whole_sequence_must_match_the_original_screen() {
        let mut before = frame(1);
        let mut now = frame(14);
        assert!(Prepared::valid(&before, &clicks(), &now));
        // The real desktop answers slowly on a busy computer.
        before.started = Instant::now();
        let noted = Decision::Noted("4417".into(), Box::new(clicks()));
        assert!(Prepared::valid(&before, &noted, &now));
        now.pid += 1;
        assert!(!Prepared::valid(&before, &clicks(), &now));
        now.pid = before.pid;
        for x in 86..96 {
            for y in 75..85 {
                now.screen.pixels.put_pixel(x, y, image::Rgb([255; 3]));
            }
        }
        assert!(!Prepared::valid(&before, &clicks(), &now));
        before.started -= MAX_AGE;
        assert!(!Prepared::valid(&before, &clicks(), &frame(15)));
    }

    #[test]
    fn pending_gesture_can_win_once_without_leaking_a_later_response() {
        let logs = tempfile::tempdir().unwrap();
        let recording =
            crate::telemetry::Recording::in_dir(logs.path(), Default::default()).unwrap();
        let turn = recording.trace.turn("voice");
        let preview = turn.request("llm.preview");
        let (prepared, deliver) = Prepared::new(Arc::new(frame(1)), preview);
        let _other = turn.request("llm.full");
        deliver(clicks());
        prepared.send.send(Output::Text("late".into())).unwrap();
        prepared
            .send
            .send(Output::Final(Ok(Decision::HangUp)))
            .unwrap();
        let (source, result) = prepared
            .select(Arc::new(frame(11)), |_| panic!("late text"))
            .unwrap();
        assert_eq!(source.number, 1);
        assert!(matches!(result, Decision::Act(_, a, _) if a.len()==2));
        drop(recording);
        let rows = crate::telemetry::read_test_session(logs.path());
        let request =
            |name: &str| rows.iter().find(|r| r["event"] == name).unwrap()["request"].clone();
        assert_eq!(request("preview.won"), request("llm.preview"));
        assert_ne!(request("preview.won"), request("llm.full"));
        assert!(
            !rows
                .iter()
                .any(|r| r["event"] == "full.won" || r["event"] == "input.sent")
        );
    }

    #[test]
    fn a_preview_cannot_end_listening_or_replace_a_streaming_answer() {
        let (prepared, deliver) = Prepared::new(Arc::new(frame(1)), Default::default());
        prepared
            .send
            .send(Output::Preview(Decision::HangUp))
            .unwrap();
        prepared.send.send(Output::Text("ok".into())).unwrap();
        deliver(clicks());
        prepared
            .send
            .send(Output::Final(Ok(Decision::Done("ok".into()))))
            .unwrap();
        let mut shown = String::new();
        let (source, result) = prepared
            .select(Arc::new(frame(2)), |s| {
                shown.push_str(s);
                Ok(())
            })
            .unwrap();
        assert_eq!(source.number, 2);
        assert_eq!(shown, "ok");
        assert!(matches!(result, Decision::Done(_)));
    }
}
