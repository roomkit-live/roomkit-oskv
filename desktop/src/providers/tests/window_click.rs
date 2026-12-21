//! End-to-end check of the real RoomKit Cua backend against a throwaway GTK
//! window. The model is local and scripted. No account or microphone is used.
use super::*;
use crate::{
    observation::{self, Selection},
    session::{Event, Job, Outcome},
};
use tokio_util::sync::CancellationToken;

fn fixture_selection() -> (Selection, u32) {
    let title = std::env::var("OSKV_TEST_WINDOW_TITLE").unwrap();
    assert_eq!(title, "OSKV Test Calendar");
    let pid = std::env::var("OSKV_FIXTURE_PID")
        .unwrap()
        .parse::<u32>()
        .unwrap();
    let prefix = format!("{pid}:");
    let cancel = CancellationToken::new();
    let window = crate::runtime()
        .block_on(observation::list(&cancel))
        .unwrap()
        .into_iter()
        .find(|w| w.title == title && w.window_id.starts_with(&prefix))
        .expect("missing isolated GTK fixture");
    let check = Selection {
        window: window.clone(),
        screenshot: false,
        allow_click: false,
    };
    let snapshot = crate::runtime().block_on(check.read(&cancel)).unwrap();
    assert!(snapshot.text.contains("RoomKit fixture text"));
    let row = snapshot
        .text
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("- [")?
                .strip_suffix("] button \"Add item\" [actions=[click]]")?
                .parse()
                .ok()
        })
        .expect("missing fixture control");
    (
        Selection {
            window,
            screenshot: false,
            allow_click: true,
        },
        row,
    )
}

#[test]
#[ignore = "Sends real clicks only to the disposable OSKV Test Calendar fixture"]
fn click_fixture_window() {
    let events = std::env::var("OSKV_FIXTURE_RESULT").unwrap();
    let clicks = || std::fs::read_to_string(&events).unwrap_or_default();
    let mut expected = String::new();
    for (voice, approve) in [(false, false), (false, true), (true, true)] {
        let (selection, row) = fixture_selection();
        let job = Job::conversation(
            move || Ok(conversation(voice, false, Attachment::Click(row))),
            Some(selection),
        );
        let receive = || job.events.recv_timeout(Duration::from_secs(8)).unwrap();
        let Event::Approval(prompt) = receive() else {
            panic!("expected an approval request")
        };
        assert!(prompt.label.contains("Add item") && prompt.label.contains("OSKV Test Calendar"));
        assert_eq!(clicks(), expected);
        if approve {
            prompt.reply.send(()).unwrap();
            expected.push_str("clicked\n");
        }
        drop(prompt);
        match receive() {
            Event::Finished(Ok(Outcome::Reply(text))) if approve => assert!(!text.is_empty()),
            Event::Finished(Err(_)) if !approve => {}
            Event::Finished(Err(reason)) => panic!("{reason}"),
            _ => panic!("unexpected event after review"),
        }
        assert_eq!(clicks(), expected);
    }
}
