use super::{
    rolling::{Reply, Rolling},
    turn::{Pending, live_clicks, post_input_delay},
    *,
};
use crate::{
    action::{Screen, Surfaces},
    session::PostInput,
};
use image::RgbImage;
pub(crate) fn frame(number: u64) -> Frame {
    Frame {
        pid: 5,
        number,
        started: Instant::now(),
        screen: Screen {
            display: None,
            keyboard_owner: None,
            pixels: RgbImage::new(120, 120),
            surfaces: Surfaces::Listed,
            windows: vec![],
            background: vec![],
            panels: vec![],
        },
    }
}

#[test]
#[ignore = "requires RoomKit, cached Cohere weights and a synthetic OSKV_TEST_PCM phrase"]
fn roomkit_streams_before_the_endpoint_across_turns() {
    let bytes = std::fs::read(std::env::var("OSKV_TEST_PCM").unwrap()).unwrap();
    let (samples, rest) = bytes.as_chunks::<2>();
    assert!(rest.is_empty() && samples.len() >= 32_000);
    let pcm: Vec<_> = samples.iter().copied().map(i16::from_le_bytes).collect();
    let (prefix, tail) = pcm.split_at(pcm.len() / 2);
    let worker = Decoder::start().unwrap();
    for _ in 0..2 {
        // Hold the end back until the actual RoomKit worker sends a hypothesis.
        worker
            .input
            .blocking_send((false, prefix.to_vec(), Default::default()))
            .unwrap();
        let (end, text) = worker.output.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(!end && !text.is_empty());
        worker
            .input
            .blocking_send((true, tail.to_vec(), Default::default()))
            .unwrap();
        let (end, text) = worker.output.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(end && !text.is_empty());
    }
}

#[test]
#[ignore = "requires RoomKit, cached Cohere weights and a synthetic OSKV_TEST_PCM phrase"]
fn discarded_final_cannot_become_the_next_command() {
    let bytes = std::fs::read(std::env::var("OSKV_TEST_PCM").unwrap()).unwrap();
    let pcm: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect();
    let logs = tempfile::tempdir().unwrap();
    let recording = crate::telemetry::Recording::in_dir(logs.path(), Default::default()).unwrap();
    let mut session = Conversation::start(recording.trace.clone(), Default::default()).unwrap();
    let child = session.decoder.task.as_ref().unwrap().id();
    session.feed(&pcm[..pcm.len() / 2], None, Some(1)).unwrap();
    session.turns[0].receipts.push("discard me".into());
    session.discard_pending();
    session
        .feed(&pcm, Some((Instant::now(), Instant::now())), Some(1))
        .unwrap();
    session
        .feed(&pcm, Some((Instant::now(), Instant::now())), Some(2))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut commands = 0;
    while session.pending() {
        assert!(Instant::now() < deadline);
        match session.poll(None, Mode::Off, false).unwrap() {
            None => thread::sleep(Duration::from_millis(10)),
            Some(Event::Final(Command::Transcript { text, receipts, .. }, None)) => {
                assert!(!text.is_empty() && receipts.is_empty());
                commands += 1;
            }
            _ => panic!("unexpected preview"),
        }
    }
    assert_eq!(session.decoder.task.as_ref().unwrap().id(), child);
    assert_eq!(commands, 1);
    drop(recording);
    let rows = crate::telemetry::read_test_session(logs.path());
    let streams = rows
        .iter()
        .filter(|r| r["event"] == "stt.stream")
        .collect::<Vec<_>>();
    assert_eq!(streams.len(), 2);
    assert_ne!(streams[0]["turn"], streams[1]["turn"]);
    let final_text = rows.iter().find(|r| r["event"] == "stt.final").unwrap();
    assert_eq!(final_text["turn"], streams[1]["turn"]);
}

#[test]
fn missing_post_click_image_interrupts_the_command_but_keeps_the_decoder() {
    let video = crate::frames::LiveScreen::produce(|| Ok(None));
    let (mut session, words) = Conversation::test_input(2);
    let first = &mut session.turns[0];
    first.ended = Some(Instant::now() - Duration::from_secs(11));
    first.wait = Some(PostInput::new(
        Instant::now() - crate::frames::FRAME_TIMEOUT,
        1,
        true,
        None,
    ));
    words.send((true, "Find Calculator".into())).unwrap();
    let result = session.poll(Some(&video.reader()), Mode::Live, false);
    assert!(matches!(
        result,
        Ok(Some(Event::Interrupted(NO_POST_INPUT_FRAME)))
    ));
    session.discard_pending();
    words.send((true, "Earlier follow-up".into())).unwrap();
    session.turns.push_back(Turn::new(Some(5)));
    words.send((true, "Next command".into())).unwrap();
    let result = session.poll(Some(&video.reader()), Mode::Off, false);
    assert!(
        matches!(result, Ok(Some(Event::Final(Command::Transcript {text, ..}, None))) if text == "Next command")
    );
}

// Keep the planner's click or complete sequence on the same input path.
fn propose(actions: &[Action]) -> Rolling {
    Rolling::proposing(Arc::new(frame(1)), live_clicks(actions))
}

#[test]
fn an_ordinary_click_needs_no_native_control_or_second_prediction() {
    for action in [
        Action::Click { x: 42, y: 43 },
        Action::DoubleClick { x: 45, y: 52 },
    ] {
        let mut live = propose(std::slice::from_ref(&action));
        live.update(false, "Click here and then".into());
        live.aim.as_mut().unwrap().0 -= platform::AIM_TIME;
        assert_eq!(live.ready(&frame(2), None), Some(action.clone()));
        live.commit(action);
        assert!(!live.is_final && live.aim.is_none());
    }
    assert!(
        propose(&[Action::Press {
            key: "enter".into()
        }])
        .aim
        .is_none()
    );
}

#[test]
fn context_gestures_wait_for_the_final_transcript() {
    for action in [
        Action::RightClick { x: 50, y: 50 },
        Action::LongPress { x: 50, y: 50 },
    ] {
        assert!(live_clicks(&[action]).is_empty());
    }
}

#[test]
fn live_sequence_keeps_its_next_aim_but_requires_a_new_frame() {
    let first = Action::Click { x: 25, y: 33 };
    let second = Action::Click { x: 83, y: 48 };
    let mut live = propose(&[first.clone(), second.clone()]);
    live.commit(first);
    assert_eq!(post_input_delay(None, &live), Duration::ZERO);
    let mut previous = frame(2);
    live.aim.as_mut().unwrap().0 -= platform::AIM_TIME;
    previous.started = live.aim.as_ref().unwrap().0 - Duration::from_millis(1);
    assert_eq!(live.ready(&previous, None), None);
    assert_eq!(live.ready(&frame(3), None), Some(second.clone()));
    live.commit(second);
    assert_eq!(post_input_delay(None, &live), Duration::from_millis(110));
}

#[test]
fn one_proposal_can_press_repeated_buttons_while_listening() {
    let one = Action::Click { x: 25, y: 33 };
    let two = Action::Click { x: 83, y: 48 };
    let pad = [one.clone(), one, two];
    let mut live = propose(&pad);
    for (i, action) in pad.iter().enumerate() {
        live.aim.as_mut().unwrap().0 -= platform::AIM_TIME;
        assert_eq!(
            live.ready(&frame(i as u64 + 2), None).as_ref(),
            Some(action)
        );
        live.commit(action.clone());
    }
    assert_eq!(live.history, pad);
    assert!(!live.is_final && live.aim.is_none());
}

#[test]
fn changing_the_next_button_invalidates_the_rest_of_a_sequence() {
    let first = Action::Click { x: 15, y: 15 };
    let mut live = propose(&[first.clone(), Action::Click { x: 80, y: 80 }]);
    live.aim.as_mut().unwrap().0 -= platform::AIM_TIME;
    let action = live.ready(&frame(2), None).unwrap();
    live.commit(action);
    let mut next = frame(3);
    for y in 70..90 {
        for x in 70..90 {
            next.screen.pixels.put_pixel(x, y, image::Rgb([255; 3]));
        }
    }
    live.aim.as_mut().unwrap().0 -= platform::AIM_TIME;
    assert!(live.ready(&next, None).is_none());
    assert!(live.aim.is_none());
    assert_eq!(live.history, [first]);
}

fn partial() -> Turn {
    let mut turn = Turn::new(Some(5));
    turn.live.update(false, "Open folder".into());
    let (plan, deliver) = Prepared::new(Arc::new(frame(1)), Default::default());
    turn.pending = Some(Pending {
        ticket: turn.live.ticket(),
        text: turn.text(),
        plan,
    });
    deliver(Decision::Act(
        "go".into(),
        vec![Action::DoubleClick { x: 35, y: 45 }],
        false,
    ));
    turn
}

#[test]
fn closure_takes_over_before_the_next_gesture_even_with_a_queued_followup() {
    let poll = |session: &mut Conversation, busy| session.poll(None, Mode::Off, busy).unwrap();
    let (mut session, tx) = Conversation::test_input(2);
    for text in ["Ok.", "OK, can you..."] {
        tx.send((false, text.into())).unwrap();
        assert!(poll(&mut session, true).is_none());
    }
    let close = "OK, can you close the game please.";
    for text in ["OK, can you close...", close] {
        tx.send((false, text.into())).unwrap();
        assert!(poll(&mut session, true).is_none());
        assert!(session.redirecting());
    }
    tx.send((true, close.into())).unwrap();
    tx.send((true, "You can delete it.".into())).unwrap();
    assert!(matches!(
        poll(&mut session, true),
        Some(Event::Preempt {
            stop: false,
            is_final: true
        })
    ));
    assert!(!session.redirecting());
    for expected in [close, "You can delete it."] {
        let Some(Event::Final(Command::Transcript { text, .. }, None)) = poll(&mut session, false)
        else {
            panic!()
        };
        assert_eq!(text, expected);
    }
    assert!(!session.pending());
}

// Each partial result could end the sentence.
#[test]
fn a_request_to_close_later_never_ends_the_task() {
    for sentence in [
        [
            "Ferme le",
            "Ferme le document",
            "Ferme le document une fois que tu as terminé.",
        ],
        [
            "Close",
            "Close the file",
            "Close the file when you are done.",
        ],
    ] {
        let (mut session, words) = Conversation::test_input(1);
        let [first, second, whole] = sentence;
        for text in [first, second] {
            words.send((false, text.into())).unwrap();
            assert!(hear(&mut session, true).is_none(), "{text}");
            assert!(session.redirecting(), "{text}");
        }
        words.send((false, whole.into())).unwrap();
        assert!(hear(&mut session, true).is_none());
        assert!(!session.redirecting());
        words.send((true, whole.into())).unwrap();
        assert_eq!(command(hear(&mut session, true)), whole);
    }
}

#[test]
fn a_request_to_close_keeps_the_plan_made_for_the_whole_sentence() {
    let (mut session, words) = Conversation::test_input(1);
    let turn = &mut session.turns[0];
    turn.live.update(false, "Close the file".into());
    let (plan, _) = Prepared::new(Arc::new(frame(1)), Default::default());
    turn.pending = Some(Pending {
        ticket: turn.live.ticket(),
        text: turn.text(),
        plan,
    });
    words.send((true, "Close the file".into())).unwrap();
    let event = session.poll(None, Mode::Prepare, true).unwrap();
    assert!(matches!(event, Some(Event::Preempt { stop: false, .. })));
    assert!(session.turns[0].take_plan().is_some());
}

// The click of the first words can still be moving after a short pause.
#[test]
fn a_correction_after_a_pause_takes_back_the_click_said_before_it() {
    for (text, kept) in [
        ("and then the next one", true),
        ("no, not that one", false),
        ("close the window", false),
    ] {
        let (mut session, words, _) = on_its_way();
        session.turns[0].live.update(true, "Click here".into());
        session.turns.push_back(Turn::new(Some(5)));
        words.send((false, text.into())).unwrap();
        session.read_transcripts(false).unwrap();
        assert_eq!(session.sending(), kept, "{text}");
        // The words said before the pause still count.
        assert_eq!(session.turns.len(), 2);
        assert_eq!(session.turns[0].text(), "Click here");
    }
}

#[test]
fn a_segment_without_an_end_is_dropped_without_the_one_before_it() {
    let (mut session, words) = Conversation::test_input(2);
    session.discard_last();
    words.send((true, "Open the report.".into())).unwrap();
    words.send((true, "Close it, and then".into())).unwrap();
    assert_eq!(command(hear(&mut session, false)), "Open the report.");
    assert!(hear(&mut session, true).is_none());
    assert!(!session.pending() && !session.redirecting());
}

#[test]
fn a_sentence_without_words_in_time_is_dropped_and_the_next_one_is_heard() {
    let (mut session, words) = Conversation::test_input(1);
    session.test_late();
    session.turns.push_back(Turn::new(Some(5)));
    assert!(matches!(hear(&mut session, true), Some(Event::Lost)));
    // Said once, and the second sentence still counts.
    assert!(hear(&mut session, true).is_none());
    assert!(session.pending());
    words.send((false, "Open the".into())).unwrap();
    words.send((true, "Open the report.".into())).unwrap();
    assert!(hear(&mut session, true).is_none());
    words.send((true, "Open the calendar.".into())).unwrap();
    assert_eq!(command(hear(&mut session, true)), "Open the calendar.");
    assert!(!session.unanswered());
}

#[test]
fn a_lost_sentence_no_longer_counts_as_speech_but_keeps_its_place() {
    let (mut session, words) = Conversation::test_input(1);
    session.test_late();
    assert!(matches!(hear(&mut session, true), Some(Event::Lost)));
    assert!(!session.pending() && session.unanswered());
    // The task it was meant for can have ended since then.
    words.send((true, "Stop!".into())).unwrap();
    assert!(hear(&mut session, false).is_none());
    assert!(!session.unanswered());

    session.turns.push_back(Turn::new(Some(5)));
    session.turns[0].ended = Some(Instant::now() - SILENT - Duration::from_secs(1));
    let silent = session.poll(None, Mode::Off, false);
    assert!(matches!(silent, Err(ERROR)));
}

#[test]
fn a_stop_that_comes_late_still_stops_the_task() {
    for (text, stops) in [
        ("Stop!", true),
        ("Arrête.", true),
        ("Close the window.", false),
        ("Open the report.", false),
    ] {
        let (mut session, words) = Conversation::test_input(1);
        session.test_late();
        assert!(matches!(hear(&mut session, true), Some(Event::Lost)));
        words.send((true, text.into())).unwrap();
        assert_eq!(stopped(hear(&mut session, true)), stops, "{text}");
        assert!(hear(&mut session, true).is_none());
        assert!(!session.unanswered());
    }
    // The first words already stopped the task.
    let (mut session, words) = Conversation::test_input(1);
    words.send((false, "Stop!".into())).unwrap();
    assert!(stopped(hear(&mut session, true)));
    session.test_late();
    assert!(hear(&mut session, false).is_none());
    assert!(!session.pending());
}

#[test]
fn a_late_recognizer_gets_a_waiting_utterance_from_its_start() {
    let (mut session, words) = Conversation::test_input(WAITING);
    let pcm = [1; 640];
    assert_eq!(session.feed(&pcm[..320], None, Some(5)), Ok(false));
    assert_eq!((session.turns.len(), session.sent), (WAITING, 0));
    words.send((true, "Open the report.".into())).unwrap();
    assert_eq!(command(hear(&mut session, false)), "Open the report.");
    assert_eq!(session.feed(&pcm[..480], None, Some(5)), Ok(true));
    assert_eq!((session.turns.len(), session.sent), (WAITING, 480));
    let now = Instant::now();
    assert_eq!(session.feed(&pcm, Some((now, now)), Some(5)), Ok(true));
    assert_eq!((session.turns.len(), session.sent), (WAITING, 0));
}

#[test]
fn stop_retires_a_live_sequence_without_waiting_for_its_frame_or_decoder_final() {
    let screen = crate::frames::LiveScreen::produce(|| Ok(None));
    let (mut session, tx) = Conversation::test_input(3);
    let first = &mut session.turns[0];
    first.live = propose(&[
        Action::Click { x: 25, y: 33 },
        Action::Click { x: 83, y: 48 },
    ]);
    first.aim = Some(((25, 33), None));
    first.live.update(true, "Click here".into());
    let mut poll = || {
        session
            .poll(Some(&screen.reader()), Mode::Live, false)
            .unwrap()
    };
    tx.send((false, "Can you stop?".into())).unwrap();
    assert!(matches!(
        poll(),
        Some(Event::Preempt {
            stop: true,
            is_final: false
        })
    ));
    assert!(poll().is_none());
    tx.send((true, "Can you stop?".into())).unwrap();
    assert!(poll().is_none());
    tx.send((true, "Open a document".into())).unwrap();
    assert!(
        matches!(poll(), Some(Event::Final(Command::Transcript { text, .. }, None)) if text == "Open a document")
    );
    assert!(!session.pending());
}

// A click that waits for the UI thread, as `Turn::advance` leaves it.
fn on_its_way() -> (Conversation, Sender<(bool, String)>, Request) {
    let click = Action::Click { x: 25, y: 33 };
    let (mut session, words) = Conversation::test_input(1);
    let turn = &mut session.turns[0];
    turn.live = propose(std::slice::from_ref(&click));
    turn.aim = Some(((25, 33), None));
    let Ok(Event::Dispatch(request)) = turn.request(click, None, 5) else {
        panic!("no click to send")
    };
    assert!(request.is_spoken() && session.sending());
    (session, words, request)
}

#[test]
fn a_click_sent_during_speech_keeps_what_the_model_read_before_it() {
    let (mut session, _words, request) = on_its_way();
    let turn = &mut session.turns[0];
    turn.live.aim.as_mut().unwrap().1.memo = Some("Invoice number: QX-4417".into());
    turn.sent(request);
    let [memo, click] = turn.receipts.as_slice() else {
        panic!("expected a memo, then the click")
    };
    assert_eq!(*memo, crate::planner::Note::memo("Invoice number: QX-4417"));
    assert_ne!(click, memo);
}

#[test]
fn a_click_on_its_way_is_recorded_only_once_it_was_sent() {
    let screen = crate::frames::LiveScreen::produce(|| Ok(None));
    let (mut session, words, request) = on_its_way();
    session.turns[0].ended = Some(Instant::now() - MAX_AGE);
    words.send((true, "Click here".into())).unwrap();
    let poll = |session: &mut Conversation| {
        let reader = screen.reader();
        session.poll(Some(&reader), Mode::Live, false).unwrap()
    };
    // The full request must not start while its first click is in transit.
    assert!(poll(&mut session).is_none());
    assert!(session.sending() && session.turns[0].receipts.is_empty());

    let action = request.action.clone();
    session.sent(request);
    let turn = &session.turns[0];
    assert!(!session.sending() && turn.wait.is_some());
    assert_eq!(turn.live.history, [action]);
    assert_eq!(turn.receipts.len(), 1);
}

#[test]
fn the_next_words_take_back_a_click_on_its_way() {
    let (mut session, words, _) = on_its_way();
    words.send((false, "Click here and".into())).unwrap();
    assert!(session.poll(None, Mode::Live, false).unwrap().is_none());
    assert!(session.sending());
    words.send((false, "Click there".into())).unwrap();
    assert!(session.poll(None, Mode::Live, false).unwrap().is_none());
    assert!(!session.sending());

    let (mut session, words, _) = on_its_way();
    words.send((false, "Stop".into())).unwrap();
    let event = session.poll(None, Mode::Live, false).unwrap();
    assert!(matches!(event, Some(Event::Preempt { stop: true, .. })));
    assert!(!session.sending());
}

#[test]
fn a_short_stop_can_turn_into_a_targeted_request_in_the_same_segment() {
    let screen = crate::frames::LiveScreen::produce(|| Ok(None));
    let (mut session, tx) = Conversation::test_input(1);
    tx.send((false, "Stop.".into())).unwrap();
    let close = "Stop the game, close the application.";
    tx.send((true, close.into())).unwrap();
    let mut poll = || {
        session
            .poll(Some(&screen.reader()), Mode::Prepare, true)
            .unwrap()
    };
    assert!(matches!(poll(), Some(Event::Preempt { stop: true, .. })));
    assert!(
        matches!(poll(), Some(Event::Final(Command::Transcript { text, .. }, None)) if text == close)
    );
    assert!(!session.pending());
}

#[test]
fn handoff_needs_the_same_utterance_and_desktop_generation() {
    let mut turn = partial();
    turn.live.update(true, "Open folder".into());
    assert!(turn.take_plan().is_some());
    assert!(turn.take_plan().is_none());
    for text in ["", "Close folder", "Open next folder", "Open folder?"] {
        let mut turn = partial();
        turn.live.update(true, text.into());
        assert!(turn.take_plan().is_none());
    }
    let mut turn = partial();
    turn.live.commit(Action::Click { x: 44, y: 56 });
    turn.live.update(true, "Open folder".into());
    assert!(turn.take_plan().is_none());
}

#[test]
fn continuing_to_speak_does_not_cancel_a_moving_pointer() {
    let mut first = Turn::new(Some(5));
    first.live = propose(&[Action::Click { x: 17, y: 31 }]);
    first.aim = Some(((17, 31), None));
    first.live.update(true, "Click here and then...".into());
    let now = Instant::now();
    first.ended = Some(now);
    let mut turns = VecDeque::from([first, Turn::new(Some(5))]);
    assert!(!join_fragment(&mut turns, now).unwrap());
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].aim, Some(((17, 31), None)));
    assert!(turns[0].live.aim.is_some());
}

#[test]
fn keeps_a_split_condition_with_its_live_continuation() {
    let now = Instant::now();
    let mut turn = partial();
    turn.live.update(true, "Close the window once...".into());
    turn.receipts.push("click already sent".into());
    turn.ended = Some(now);
    let mut turns = VecDeque::from([turn]);
    assert!(join_fragment(&mut turns, now).unwrap());
    assert!(turns[0].pending.is_none());
    let mut next = Turn::new(Some(5));
    next.started = now + Duration::from_millis(476);
    next.live.update(false, "the result is visible".into());
    turns.push_back(next);
    assert!(!join_fragment(&mut turns, now + Duration::from_secs(1)).unwrap());
    assert_eq!(turns.len(), 1);
    assert_eq!(
        turns[0].text(),
        "Close the window once the result is visible"
    );
    assert_eq!(turns[0].receipts.len(), 1);
    assert!(!turns[0].live.is_final);
}

#[test]
fn completed_discarded_or_distant_turns_are_independent() {
    let now = Instant::now();
    for (text, discarded, gap) in [
        ("Open a tab.", false, 10),
        ("Open…", true, 30),
        ("Open…", false, 1000),
    ] {
        let mut first = Turn::new(None);
        first.ended = Some(now);
        first.live.update(true, text.into());
        first.discarded = discarded;
        let mut turns = VecDeque::from([first]);
        let later = now + Duration::from_millis(gap);
        assert!(!join_fragment(&mut turns, later).unwrap());
        let mut next = Turn::new(None);
        next.started = later;
        turns.push_back(next);
        assert!(!join_fragment(&mut turns, later).unwrap());
        assert_eq!(turns.len(), 2);
    }
}

#[test]
fn microphone_waits_for_successful_warmup() {
    let (mut conversation, _) = Conversation::test_input(0);
    let (send, receive) = mpsc::channel();
    conversation.decoder.warming = Some(receive);
    assert_eq!(conversation.ready(), Ok(false));
    send.send(Ok(())).unwrap();
    drop(send);
    assert_eq!(conversation.ready(), Ok(true));
    assert_eq!(conversation.ready(), Ok(true));
    let (send, receive) = mpsc::channel();
    conversation.decoder.warming = Some(receive);
    send.send(Err(crate::speech_setup::CHECKSUM)).unwrap();
    assert_eq!(conversation.ready(), Err(crate::speech_setup::CHECKSUM));
    conversation.decoder.warming = Some(mpsc::channel().1);
    assert_eq!(conversation.ready(), Err(ERROR));
}

fn hear(session: &mut Conversation, busy: bool) -> Option<Event> {
    session.poll(None, Mode::Off, busy).unwrap()
}

fn stopped(event: Option<Event>) -> bool {
    matches!(event, Some(Event::Preempt { stop: true, .. }))
}

fn command(event: Option<Event>) -> String {
    match event {
        Some(Event::Final(Command::Transcript { text, .. }, None)) => text,
        _ => panic!("expected a command"),
    }
}

// The first segment ended on an ellipsis and the next one has just started.
fn unfinished(first: &str) -> (Conversation, Sender<(bool, String)>) {
    let (mut session, words) = Conversation::test_input(1);
    session.turns[0].ended = Some(Instant::now());
    words.send((true, first.into())).unwrap();
    assert!(hear(&mut session, true).is_none());
    session.turns.push_back(Turn::new(Some(5)));
    assert!(hear(&mut session, true).is_none());
    assert_eq!(session.turns.len(), 1);
    (session, words)
}

#[test]
fn a_stop_after_an_unfinished_sentence_drops_that_sentence() {
    let (mut session, words) = unfinished("Open the report...");
    words.send((true, "Stop!".into())).unwrap();
    assert!(stopped(hear(&mut session, true)));
    assert!(!session.pending());

    let (mut session, words) = unfinished("Open the report...");
    words.send((false, "Stop".into())).unwrap();
    assert!(stopped(hear(&mut session, true)));
    let close = "Stop the game, close the application.";
    words.send((true, close.into())).unwrap();
    assert_eq!(command(hear(&mut session, false)), close);
}

#[test]
fn a_condition_in_the_first_fragment_still_defers_the_stop() {
    for first in ["When the page is ready...", "Do not..."] {
        let (mut session, words) = unfinished(first);
        words.send((true, "stop".into())).unwrap();
        assert!(command(hear(&mut session, true)).ends_with(" stop"));
    }
}

#[test]
fn a_noise_after_an_unfinished_sentence_keeps_the_command() {
    let (mut session, words) = unfinished("Open the report...");
    words.send((true, String::new())).unwrap();
    assert_eq!(command(hear(&mut session, false)), "Open the report");
    assert!(!session.pending());
}

#[test]
fn stopping_an_activity_is_a_command_unless_a_task_is_running() {
    let phrase = "Arrête de lire la vidéo";
    let (mut session, words) = Conversation::test_input(1);
    words.send((true, phrase.into())).unwrap();
    assert_eq!(command(hear(&mut session, false)), phrase);

    // The first words already stopped the task. Do not send the rest.
    let (mut session, words) = Conversation::test_input(1);
    words.send((false, "Arrête".into())).unwrap();
    assert!(stopped(hear(&mut session, true)));
    words.send((true, phrase.into())).unwrap();
    assert!(hear(&mut session, false).is_none());
    assert!(!session.pending());
}

#[test]
fn wait_stops_the_task_only_as_a_complete_request() {
    for phrase in ["Attends", "Wait!", "Wait, not that one"] {
        let (mut session, words) = Conversation::test_input(1);
        words.send((false, phrase.into())).unwrap();
        assert!(hear(&mut session, true).is_none(), "{phrase}");
        words.send((true, phrase.into())).unwrap();
        assert!(stopped(hear(&mut session, true)), "{phrase}");
        assert!(!session.pending());
    }
    let phrase = "Attends que la page se charge";
    let (mut session, words) = Conversation::test_input(1);
    words.send((false, "Attends".into())).unwrap();
    words.send((true, phrase.into())).unwrap();
    assert_eq!(command(hear(&mut session, true)), phrase);
}

#[test]
fn a_retraction_cancels_an_early_click_and_its_late_proposals() {
    for words in ["non pas celui-là", "no not that one", "wait", "stop"] {
        let click = Action::Click { x: 42, y: 43 };
        let mut live = propose(std::slice::from_ref(&click));
        let late = live.ticket();
        live.update(false, format!("Click here {words}"));
        assert!(live.aim.is_none(), "{words}");
        live.in_flight += 1;
        live.receive(Reply {
            trace: Default::default(),
            ticket: late,
            frame: Arc::new(frame(2)),
            memo: None,
            actions: Ok(live_clicks(&[click])),
        });
        assert!(live.aim.is_none(), "{words}");
        // The corrected request can be planned at once.
        assert!(live.reserve(&frame(3)).is_some());
    }
}
