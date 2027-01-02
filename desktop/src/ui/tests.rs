use super::turn::Lookahead;
use super::*;
use crate::{
    delivery::{Origin, Request},
    session::{Approval, Event},
};
use std::sync::mpsc::TryRecvError;

#[test]
fn voice_jobs_reuse_the_conversation_provider_until_hangup() {
    use std::sync::Arc;
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (call, _) = crate::dictation::Conversation::test_input(1);
    let session = Arc::downgrade(&call.provider);
    app.call.dictation = Some(call);
    let preview = app.provider_session();
    assert!(Arc::ptr_eq(&preview, &session.upgrade().unwrap()));
    assert!(Arc::ptr_eq(&preview, &app.provider_session()));
    drop(preview);
    app.cancel();
    assert!(session.upgrade().is_none());
    app.preferences.model = "new-model".to_string();
    assert_eq!(app.provider_session().preferences().model, "new-model");
}

#[test]
fn voice_control_revokes_pending_input_and_approval_but_keeps_the_microphone() {
    for review in [false, true] {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.call.mic = Some(mic);
        let (conversation, tx) = crate::dictation::Conversation::test_input(1);
        app.call.dictation = Some(conversation);
        app.video = Some(crate::frames::LiveScreen::produce(|| Ok(None)));
        app.turn.job = Some(Job::demo("old".into()));
        app.turn.aimed = Some(Instant::now());
        let (reply, sent) = std::sync::mpsc::channel();
        if review {
            let Ok(Event::Approval(a)) = app.turn.job.as_ref().unwrap().events.recv() else {
                panic!()
            };
            present(&mut app, a);
        } else {
            app.turn.pending = Some(Delivery::new(Request {
                first_in_call: true,
                action: Action::Click { x: 12, y: 34 },
                pid: 5,
                display: None,
                control: None,
                observed: None,
                secret: None,
                name: None,
                created: Instant::now(),
                trace: Default::default(),
                origin: Origin::Task(reply),
            }));
        }
        app.turn.lookahead = Some(Lookahead {
            pid: 5,
            started: Instant::now(),
            job: Job::demo("stale".into()),
        });
        app.turn.queued = Some(Command::Transcript {
            text: "follow-up".into(),
            receipts: vec![],
            trace: Default::default(),
            dialogue: String::new(),
        });
        tx.send((true, "Stop!".into())).unwrap();
        app.tick(&Context::default());
        assert!(app.turn.job.is_none() && app.turn.pending.is_none() && app.turn.aimed.is_none());
        assert!(
            app.turn.queued.is_none()
                && app.turn.lookahead.is_none()
                && app.turn.approval.is_none()
        );
        if !review {
            assert_eq!(sent.try_recv().unwrap_err(), TryRecvError::Disconnected);
        }
        assert_eq!(app.page, Page::Bar);
        assert!(!app.call.dictation.as_ref().unwrap().pending());
        app.caption.advance(Instant::now(), true);
        assert_eq!(app.caption.visible(), tr("Task stopped. Still listening."));
        source.feed(vec![0; 1024].into()).unwrap();
        assert!(app.call.mic.as_mut().unwrap().tick().unwrap().is_none());
    }
}

#[test]
fn a_spoken_click_that_was_taken_back_is_dropped_without_an_error() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (conversation, _words) = crate::dictation::Conversation::test_input(1);
    app.call.dictation = Some(conversation);
    app.turn.pending = Some(Delivery::new(Request {
        first_in_call: true,
        action: Action::Click { x: 12, y: 34 },
        pid: 5,
        display: None,
        control: None,
        observed: None,
        secret: None,
        name: None,
        created: Instant::now(),
        trace: Default::default(),
        origin: Origin::Speech,
    }));
    app.tick(&Context::default());
    assert!(app.turn.pending.is_none());
    app.caption.advance(Instant::now(), true);
    assert!(app.caption.visible().is_empty());
}

#[test]
fn consuming_a_followup_keeps_a_newer_segment_and_drops_the_old_plan() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mut dictation, _tx) = crate::dictation::Conversation::test_input(0);
    dictation.dialogue.begin(&Command::Transcript {
        text: "Open the page.".into(),
        receipts: vec![],
        trace: Default::default(),
        dialogue: String::new(),
    });
    app.call.dictation = Some(dictation);
    app.turn.queued = Some(Command::Transcript {
        text: "First detail. What next?".into(),
        receipts: vec![],
        trace: Default::default(),
        dialogue: String::new(),
    });
    app.turn.lookahead = Some(Lookahead {
        pid: 5,
        started: Instant::now(),
        job: Job::demo("stale".into()),
    });
    app.incorporated("First detail.");
    assert!(app.turn.lookahead.is_none());
    let Some(Command::Transcript { text, dialogue, .. }) = &app.turn.queued else {
        panic!()
    };
    assert_eq!(text, "What next?");
    assert!(dialogue.contains("Open the page.") && dialogue.contains("First detail."));
    assert!(!dialogue.contains("What next?"));
    app.incorporated("What next?");
    assert!(app.turn.queued.is_none());
    let context = app.call.dictation.as_ref().unwrap().dialogue.snapshot();
    assert_eq!(context.matches("First detail.").count(), 1);
    assert_eq!(context.matches("What next?").count(), 1);
}

#[test]
fn queued_and_overlapping_speech_keep_the_topic_but_not_hidden_replies() {
    use crate::dictation::Conversation;
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, _source) = Mic::test_input();
    app.call.mic = Some(mic);
    let (mut dictation, _tx) = Conversation::test_input(0);
    dictation.dialogue.begin(&Command::Transcript {
        text: "Edit the first video.".into(),
        receipts: vec![],
        trace: Default::default(),
        dialogue: String::new(),
    });
    app.turn.job = Some(Job::demo("first".into()));
    app.turn.queued = Some(Command::Transcript {
        text: "The title.".into(),
        receipts: vec![],
        trace: Default::default(),
        dialogue: dictation.dialogue.snapshot(),
    });
    app.call.dictation = Some(dictation);
    app.finish(Ok("Hidden reply".into()));
    assert!(app.turn.queued.is_none() && app.turn.job.is_some());
    app.finish(Ok("Which title?".into()));
    let context = app.call.dictation.as_ref().unwrap().dialogue.snapshot();
    assert!(context.contains("first video") && context.contains("The title."));
    assert!(context.contains("Which title?") && !context.contains("Hidden"));
    app.toggle_mute();
    assert!(app.call.dictation.is_none());

    let (mut dictation, _tx) = Conversation::test_input(1);
    assert!(dictation.dialogue.snapshot().is_empty());
    dictation.dialogue.begin(&Command::Transcript {
        text: "The description.".into(),
        receipts: vec![],
        trace: Default::default(),
        dialogue: String::new(),
    });
    app.call.dictation = Some(dictation);
    app.turn.job = Some(Job::demo("second".into()));
    app.finish(Ok("Already speaking".into()));
    let context = app.call.dictation.as_ref().unwrap().dialogue.snapshot();
    assert!(context.contains("The description.") && !context.contains("Already"));
    app.cancel();
    assert!(app.call.dictation.is_none());
}

fn spoken(text: impl ToString) -> Command {
    Command::Transcript {
        text: text.to_string(),
        receipts: vec![],
        trace: Default::default(),
        dialogue: String::new(),
    }
}
#[test]
fn successful_turns_keep_the_same_microphone_and_show_the_reply() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, source) = Mic::test_input();
    app.call.mic = Some(mic);
    for value in [1, 2] {
        app.submit(spoken(value));
        assert!(app.turn.job.is_some());
        app.finish(Ok("Reply".into()));
        app.caption.advance(Instant::now(), true);
        assert_eq!(app.caption.visible(), "Reply");
        source.feed(vec![0; 1024].into()).unwrap();
        assert!(app.call.mic.as_mut().unwrap().tick().unwrap().is_none());
    }
    app.voice();
    assert!(!source.started());
    assert!(app.turn.job.is_none() && app.call.mic.is_none());
}

#[test]
fn interrupted_gestures_drop_the_followup_but_keep_the_same_mic() {
    for reason in [crate::session::FOCUS, crate::action::STALE] {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.call.mic = Some(mic);
        app.submit(spoken(1));
        app.turn.queued = Some(spoken(2));
        app.turn.lookahead = Some(Lookahead {
            pid: 7,
            started: Instant::now(),
            job: Job::demo("stale".into()),
        });
        app.finish(Err(reason));
        assert!(
            app.turn.job.is_none() && app.turn.queued.is_none() && app.turn.lookahead.is_none()
        );
        assert!(app.in_call() && !app.call.muted);
        app.caption.advance(Instant::now(), true);
        assert!(
            app.caption
                .visible()
                .contains(tr(" Still listening.").trim())
        );
        source.feed(vec![0; 1024].into()).unwrap();
        app.poll_mic(&Context::default());
        app.submit(spoken(3));
        assert!(app.turn.job.is_some() && app.call.mic.is_some());
        app.toggle_mute();
        app.finish(Err(reason));
        assert!(app.in_call() && app.call.muted && app.call.mic.is_none());
    }
}

#[test]
fn dictation_without_desktop_control_never_starts_screen_capture() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, _source) = Mic::test_input();
    let (session, words) = crate::dictation::Conversation::test_input(1);
    app.call.mic = Some(mic);
    app.call.dictation = Some(session);
    words.send((false, "Could you explain".into())).unwrap();
    app.poll_dictation(&Context::default()).unwrap();
    assert!(app.video.is_none());
    assert!(app.turn.job.is_none());
}

#[test]
fn a_sound_without_a_pause_ends_neither_the_call_nor_the_task() {
    for busy in [false, true] {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mut mic, source) = Mic::test_input();
        mic.test_endless();
        app.call.mic = Some(mic);
        let (conversation, _words) = crate::dictation::Conversation::test_input(0);
        app.call.dictation = Some(conversation);
        if busy {
            let mut job = Job::demo("spoken".into());
            job.spoken = true;
            app.turn.job = Some(job);
        }
        source.feed(vec![0; 512].into()).unwrap();
        app.poll_mic(&Context::default());
        assert!(source.started() && app.call.mic.is_some());
        assert_eq!(app.turn.job.is_some(), busy);
        app.caption.advance(Instant::now(), true);
        let mut shown =
            tr("OSKV ignored over 30 seconds of sound without a pause. Pause, then try again.")
                .to_owned();
        if busy {
            shown.push_str(tr(" The current task continues."));
        }
        assert_eq!(app.caption.visible(), shown);
    }
}

#[test]
fn a_sentence_lost_by_the_recognizer_ends_neither_the_call_nor_the_task() {
    for busy in [false, true] {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.call.mic = Some(mic);
        let (mut conversation, _words) = crate::dictation::Conversation::test_input(1);
        conversation.test_late();
        app.call.dictation = Some(conversation);
        if busy {
            let mut job = Job::demo("spoken".into());
            job.spoken = true;
            app.turn.job = Some(job);
        }
        source.feed(vec![0; 512].into()).unwrap();
        app.poll_mic(&Context::default());
        assert!(source.started() && app.call.dictation.is_some());
        assert_eq!(app.turn.job.is_some(), busy);
        // The task does not wait for words that no longer count.
        assert!(!app.speaking());
        app.caption.advance(Instant::now(), true);
        let mut shown =
            tr("OSKV could not transcribe a sentence in time. Say it again.").to_owned();
        if busy {
            shown.push_str(tr(" The current task continues."));
        }
        assert_eq!(app.caption.visible(), shown);
    }
}

#[test]
fn audio_device_failure_still_ends_the_call() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, source) = Mic::test_input();
    app.call.mic = Some(mic);
    app.submit(spoken(1));
    app.turn.queued = Some(spoken(2));
    roomkit::voice::AudioCaptureSource::close(&*source);
    app.poll_mic(&Context::default());
    assert!(!app.in_call() && app.turn.job.is_none() && app.turn.queued.is_none());
}

#[test]
fn audio_device_failure_keeps_a_typed_task_and_its_approval() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, source) = Mic::test_input();
    app.call.mic = Some(mic);
    app.submit(Command::typed("typed"));
    let Event::Approval(approval) = app.turn.job.as_ref().unwrap().events.recv().unwrap() else {
        panic!();
    };
    present(&mut app, approval);
    app.turn.queued = Some(spoken(2));
    roomkit::voice::AudioCaptureSource::close(&*source);
    app.poll_mic(&Context::default());
    assert!(!app.in_call() && app.turn.queued.is_none());
    assert!(app.turn.job.is_some() && app.turn.approval.is_some());
    assert_eq!(app.page, Page::Confirm);
}

#[test]
fn an_oversized_followup_is_refused_without_ending_the_call_or_the_task() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, _source) = Mic::test_input();
    app.call.mic = Some(mic);
    app.submit(spoken("first"));
    app.queue_followup(spoken("second"), None).unwrap();
    app.queue_followup(spoken("x".repeat(8192)), None).unwrap();
    assert_eq!(app.turn.queued, Some(spoken("second")));
    assert!(app.turn.job.is_some() && app.in_call());
    app.caption.advance(Instant::now(), true);
    assert!(!app.caption.visible().is_empty());
}

#[test]
fn approval_remains_available_during_continuous_listening() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, _source) = Mic::test_input();
    app.call.mic = Some(mic);
    app.submit(Command::typed("first"));
    let Event::Approval(approval) = app.turn.job.as_ref().unwrap().events.recv().unwrap() else {
        panic!();
    };
    present(&mut app, approval);
    app.queue_followup(spoken(1), None).unwrap();
    app.queue_followup(spoken(2), None).unwrap();
    assert_eq!(app.turn.queued, Some(spoken("1 2")));
    app.toggle_mute();
    assert!(app.call.mic.is_none() && app.call.muted);
    assert!(app.turn.approval.is_some());
    assert_eq!(app.page, Page::Confirm);
    app.toggle_mute();
    assert!(app.call.simulated && !app.call.muted && app.turn.approval.is_some());
    app.voice();
    assert!(!app.in_call());
    assert!(app.turn.queued.is_none() && app.turn.approval.is_none());
}

#[test]
fn mute_disconnects_capture_discards_preview_and_survives_job_completion() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let (mic, source) = Mic::test_input();
    app.call.mic = Some(mic);
    app.call.dictation = Some(crate::dictation::Conversation::test_input(1).0);
    app.toggle_mute();
    assert!(!source.started());
    assert!(app.call.dictation.is_none() && app.turn.job.is_none());
    app.finish(Ok("Done".into()));
    assert!(app.in_call() && app.call.muted);
    app.voice();
    assert!(!app.in_call());
}
#[test]
fn remote_hang_up_discards_queued_audio_and_late_replies() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    app.voice();
    app.submit(spoken(1));
    app.turn.queued = Some(spoken(2));
    let (tx, rx) = std::sync::mpsc::channel();
    app.turn.hang_up_check = Some(rx);
    app.remote_hang_up();
    assert!(tx.send(()).is_err());
    assert!(app.turn.job.is_none() && !app.in_call() && app.turn.queued.is_none());
    assert_eq!(app.page, Page::Bar);
}
fn present(app: &mut App, request: Approval) {
    let ctx = Context::default();
    setup(&ctx);
    let mut request = Some(request);
    let _ = run_frame(&ctx, RawInput::default(), |ui| {
        app.show_approval(ui, request.take().unwrap());
    });
}

#[test]
fn the_bar_is_ready_while_reading_the_result_or_an_error() {
    for result in [Ok("**Done**".to_owned()), Err("Interrupted")] {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.submit(Command::typed("test"));
        app.finish(result);
        app.caption.advance(Instant::now(), true);
        assert!(!app.caption.visible().is_empty());
        assert_eq!(app.page, Page::Bar);
        assert_eq!(app.dimensions(), size(Page::Bar));
        app.voice();
        assert!(app.call.simulated);
        assert!(app.caption.visible().is_empty());
        app.cancel();
    }
}

#[test]
fn speculative_followup_is_bound_to_foreground_age_and_desktop() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    let mut next = Lookahead {
        pid: 7,
        started: Instant::now(),
        job: Job::demo("preview".into()),
    };
    assert!(next.fresh(Some(7)));
    assert!(!next.fresh(Some(8)));
    next.started -= Duration::from_secs(4);
    assert!(!next.fresh(Some(7)));
    app.turn.queued = Some(spoken(1));
    app.turn.lookahead = Some(next);
    app.turn.planning = Some(7);
    app.invalidate_lookahead();
    assert!(app.turn.lookahead.is_none() && app.turn.planning.is_none());
    assert_eq!(app.turn.queued, Some(spoken(1)));
}
#[test]
fn a_follow_up_waits_for_success_and_is_discarded_on_stop_or_failure() {
    for mode in 0..3 {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.submit(Command::typed("first"));
        app.queue_followup(spoken(1), None).unwrap();
        assert!(app.turn.queued.is_some());
        let Ok(Event::Approval(a)) = app.turn.job.as_ref().unwrap().events.recv() else {
            panic!()
        };
        assert_eq!(a.label, "first");
        match mode {
            0 => app.cancel(),
            1 => app.finish(Err("test")),
            _ => app.finish(Ok("done".into())),
        };
        assert!(app.turn.queued.is_none());
        assert_eq!(app.turn.job.is_some(), mode == 2);
        assert_ne!(app.page, Page::Confirm);
    }
}

#[test]
fn long_names_are_cut_between_two_characters() {
    assert_eq!(shorten("Montréal", 8), "Montréal");
    assert_eq!(shorten("Montréal", 5), "Montr…");
    assert_eq!(shorten("Montréal", 6), "Montré…");
}

/// The exchanges sent with this command, once it was typed in the bar.
fn typed(app: &mut App, text: &str) -> String {
    let command = app.typed_command(text.into());
    let Command::Text { dialogue, .. } = &command else {
        panic!("expected a typed command")
    };
    let dialogue = dialogue.clone();
    app.submit(command);
    assert!(app.turn.job.is_some());
    dialogue
}

#[test]
fn a_typed_answer_comes_with_the_question_but_not_with_what_was_stopped() {
    let mut app = App::initialize(None, Page::Bar, None, None);
    assert!(typed(&mut app, "Open the report").is_empty());
    app.finish(Ok("Which one?".into()));
    let context = typed(&mut app, "The second");
    assert!(context.contains("Open the report") && context.contains("Which one?"));
    assert!(!context.contains("The second"));
    app.finish(Err("Interrupted"));
    assert_eq!(typed(&mut app, "Delete it"), context);
    app.cancel();
    assert_eq!(typed(&mut app, "Close it"), context);
}

#[test]
fn typed_and_spoken_commands_share_the_open_microphone_until_it_closes() {
    use crate::dictation::Conversation;
    let mut app = App::initialize(None, Page::Bar, None, None);
    typed(&mut app, "Open the report");
    // The microphone opens while the command runs.
    app.converse(Conversation::test_input(0).0);
    app.finish(Ok("Which one?".into()));
    let spoken = app.call.dictation.as_ref().unwrap().dialogue.snapshot();
    assert!(spoken.contains("Open the report") && spoken.contains("Which one?"));
    assert_eq!(typed(&mut app, "The second"), spoken);
    app.finish(Ok("It is open.".into()));
    app.cancel();
    assert!(typed(&mut app, "Close it").is_empty());
}

#[test]
fn a_covered_window_still_gets_its_work_done() {
    let ctx = Context::default();
    setup(&ctx);
    let mut app = App::initialize(None, Page::Bar, None, None);
    let covered = |covered| {
        let mut input = RawInput::default();
        let window = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        window.minimized = Some(false);
        window.occluded = Some(covered);
        input
    };
    let asks =
        |commands: &[ViewportCommand]| commands.contains(&ViewportCommand::RequestPaintWhileHidden);
    // What eframe runs for a window that nobody can see.
    let logic = |app: &mut App| {
        let output = ctx.run_logic(&covered(true), |ctx| {
            eframe::App::logic(app, ctx, &mut eframe::Frame::_new_kittest());
        });
        output
            .viewport_commands
            .get(&ViewportId::ROOT)
            .is_some_and(|commands| asks(commands))
    };
    let whole = |app: &mut App, input| {
        let output = run_frame(&ctx, input, |ui| {
            let frame = &mut eframe::Frame::_new_kittest();
            eframe::App::logic(app, ui.ctx(), frame);
            eframe::App::ui(app, ui, frame);
        });
        asks(&output.viewport_output[&ViewportId::ROOT].commands)
    };
    assert!(!whole(&mut app, covered(false)));
    // Asking again during the frame it asked for would paint without a pause.
    for _ in 0..2 {
        assert!(logic(&mut app));
        assert!(!logic(&mut app));
        assert!(!whole(&mut app, covered(true)));
    }
    assert!(!whole(&mut app, covered(false)));
}
