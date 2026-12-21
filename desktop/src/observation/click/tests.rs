use super::*;
use crate::confirmation::Effect;
use roomkit_tools_computer_use::{
    ComputerActResult, ComputerFuture, ComputerInspectWindowResult, ComputerListWindowsInput,
    ComputerListWindowsResult,
};
use roomkit_tools_core::Output;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const TREE: &str = "  - [0] button \"Add item\" [actions=[click]]";

fn click() -> Click {
    Click {
        row: 0,
        label: "Add item".into(),
        confirmation: None,
    }
}

fn window() -> Window {
    Window {
        window_id: "12:34".into(),
        title: "Schedule".into(),
        application: Some("Calendar".into()),
    }
}

#[test]
fn require_an_unambiguous_named_click_action() {
    assert!(matches_control(TREE, 0, "Add item"));
    let duplicate = format!("{TREE}\n{}", TREE.replace("[0]", "[1]"));
    assert!(!matches_control(&duplicate, 0, "Add item"));
    assert!(!matches_control(TREE, 1, "Add item"));
    assert!(!matches_control(TREE, 0, "Add"));
    assert!(!matches_control(&format!("{TREE}\n{TREE}"), 0, "Add item"));
    assert!(!matches_control(
        &TREE.replace("[click]", "[activate]"),
        0,
        "Add item"
    ));
    assert!(!matches_control(
        &TREE.replace("[click]", "[double_click]"),
        0,
        "Add item"
    ));
    assert!(!matches_control(
        &TREE.replace("Add item", "A\\u202e"),
        0,
        "A\u{202e}"
    ));
    assert!(matches_control(
        r#"- [3] check box "Enable \"Auto\"" [actions=[click]]"#,
        3,
        "Enable \"Auto\""
    ));
}

#[test]
fn local_approval_names_the_control_and_window_and_checks_sensitive_labels() {
    let mut request = click();
    let label = request.review_label(&window(), TREE).unwrap();
    assert!(label.contains("Add item") && label.contains("Calendar") && label.contains("Schedule"));
    request.label = "Supprimer".into();
    let tree = TREE.replace("Add item", &request.label);
    let prompt = request.review_label(&window(), &tree).unwrap();
    assert!(prompt.contains(tr("Confirm deletion")));
    request.confirmation = Confirmation::parse(Effect::SendEmail, "Alice").unwrap();
    assert!(request.review_label(&window(), &tree).is_err());
}

#[derive(Debug)]
struct Fixture {
    current: &'static str,
    count: Arc<AtomicUsize>,
}

impl ComputerBackend for Fixture {
    fn list_windows<'a>(
        &'a self,
        _: ComputerListWindowsInput,
        _: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerListWindowsResult> {
        Box::pin(async {
            Ok(Output::new(
                ComputerListWindowsResult {
                    windows: vec![window()],
                    truncated: false,
                },
                "",
            ))
        })
    }

    fn inspect_window<'a>(
        &'a self,
        input: ComputerInspectWindowInput,
        _: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerInspectWindowResult> {
        assert_eq!(input.window_id, window().window_id);
        assert!(!input.include_screenshot);
        Box::pin(async move {
            Ok(Output::new(
                ComputerInspectWindowResult {
                    window_id: input.window_id,
                    accessibility_tree: self.current.into(),
                    truncated: false,
                    screenshot: None,
                },
                "",
            ))
        })
    }

    fn act<'a>(
        &'a self,
        input: ComputerActInput,
        _: &'a CancellationToken,
    ) -> ComputerFuture<'a, ComputerActResult> {
        self.count.fetch_add(1, Ordering::SeqCst);
        assert_eq!(input.window_id, window().window_id);
        assert!(matches!(
            input.delivery_mode,
            Some(ComputerDeliveryMode::Background)
        ));
        assert!(
            matches!(input.action, ComputerAction::ClickElement { row:0, name } if name=="Add item")
        );
        assert!(matches!(input.observe, Some(ComputerObservation::Tree)));
        Box::pin(async move {
            Ok(Output::new(
                ComputerActResult {
                    window_id: input.window_id,
                    effect: Some("unverifiable".into()),
                    message: "untrusted".into(),
                    observation: None,
                },
                "",
            ))
        })
    }
}

fn fixture(current: &'static str, count: Arc<AtomicUsize>) -> Observation {
    Observation {
        text: TREE.into(),
        truncated: false,
        image_url: None,
        controls: Some(Controls {
            driver: Box::new(Fixture { current, count }),
            window: window(),
        }),
    }
}

#[test]
fn refusal_cancellation_and_changes_cannot_dispatch_or_reuse_consent() {
    let folder = tempfile::tempdir().unwrap();
    let recording = crate::telemetry::Recording::in_dir(folder.path()).unwrap();
    let trace = recording.trace.turn("text");
    let counter = Arc::new(AtomicUsize::new(0));
    let cancel = CancellationToken::new();
    let fresh = || fixture(TREE, counter.clone());
    let mut read_only = fresh();
    read_only.controls = None;
    assert!(
        read_only
            .click(click(), &cancel, &trace, |_| panic!())
            .is_err()
    );
    assert!(
        fresh()
            .click(click(), &cancel, &trace, |_| Err("declined"))
            .is_err()
    );
    let changed = fixture("new recipient", counter.clone());
    assert!(changed.click(click(), &cancel, &trace, |_| Ok(())).is_err());
    let stopped = cancel.child_token();
    assert!(
        fresh()
            .click(click(), &stopped, &trace, |_| {
                stopped.cancel();
                Ok(())
            })
            .is_err()
    );
    assert_eq!(counter.load(Ordering::SeqCst), 0);
    let message = fresh()
        .click(click(), &cancel, &trace, |_| {
            assert_eq!(counter.load(Ordering::SeqCst), 0);
            Ok(())
        })
        .unwrap();
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    assert_eq!(
        message,
        tr("Approved click sent once. I couldn't check the result on screen.")
    );
    drop(recording);
    let events = crate::telemetry::read_test_session(folder.path());
    for name in ["input.begin", "input.sent"] {
        assert_eq!(events.iter().filter(|r| r["event"] == name).count(), 1);
    }
    for text in ["Schedule", "Calendar", "Add item", "12:34"] {
        assert!(!format!("{events:?}").contains(text));
    }
}
