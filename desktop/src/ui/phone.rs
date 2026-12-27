//! A phone on WhatsApp in place of the microphone and of the screen.
use super::*;
use crate::whatsapp::{Event as LinkEvent, Line, Link, Offer, Phase, View};
use chrono::{DateTime, Local, TimeDelta};
use roomkit_providers_whatsapp_personal::PendingText;

// The message that carries an approval holds 1024 characters.
const REVIEWABLE: usize = 900;
// WhatsApp leaves it to the caller to give up, and the line is busy until then.
const RING: Duration = Duration::from_secs(60);
// Time to walk to the computer after a first call. An older one could be that
// of a stranger, and an identifier does not tell.
const RECENT: TimeDelta = TimeDelta::minutes(5);
const REFUSED: usize = 3;

/// A call that OSKV left unanswered, for the user to recognize and allow.
#[derive(Clone)]
pub(super) struct Refused {
    pub(super) caller: String,
    pub(super) at: DateTime<Local>,
}

/// The linked account, for as long as OSKV runs.
pub(super) struct Phone {
    pub(super) link: Link,
    /// The last callers turned away. A new one never takes the place of another
    /// that the user is about to allow.
    pub(super) refused: Vec<Refused>,
    /// WhatsApp did not confirm the last request to unlink.
    pub(super) still_linked: bool,
    questions: u64,
}

impl Phone {
    pub(super) fn new(dir: std::path::PathBuf) -> Self {
        Self {
            link: Link::new(dir),
            refused: vec![],
            still_linked: false,
            questions: 0,
        }
    }

    pub(super) fn refuse(&mut self, caller: &str, at: DateTime<Local>) {
        if let Some(known) = self.refused.iter_mut().find(|r| r.caller == caller) {
            known.at = at;
            return;
        }
        if self.refused.len() == REFUSED {
            self.refused.remove(0);
        }
        let caller = caller.to_owned();
        self.refused.push(Refused { caller, at });
    }

    pub(super) fn forget_refused(&mut self, caller: &str) {
        self.refused.retain(|refused| refused.caller != caller);
    }

    // A time in the future comes from a clock that was set back.
    fn expire_refused(&mut self, now: DateTime<Local>) {
        self.refused
            .retain(|refused| (TimeDelta::zero()..RECENT).contains(&(now - refused.at)));
    }
}

/// The other end of the current call.
pub(super) struct Remote {
    line: Line,
    caller: String,
    since: Instant,
    /// The call was picked up and OSKV started to listen.
    joined: bool,
    question: Option<Question>,
}

impl Remote {
    pub(super) fn new(line: Line, caller: String) -> Self {
        Self {
            line,
            caller,
            since: Instant::now(),
            joined: false,
            question: None,
        }
    }

    pub(super) fn ringing(&self) -> bool {
        !self.joined
    }

    pub(super) fn microphone(&self) -> std::sync::Arc<dyn roomkit::voice::AudioCaptureSource> {
        self.line.microphone()
    }
}

/// The message about one gesture. Its two buttons answer nothing else.
struct Question {
    gesture: Instant,
    number: u64,
    message: Message,
}

enum Message {
    Sending(PendingText),
    Sent,
    /// Only the computer can answer.
    Missing,
}

#[derive(Clone, Copy)]
enum Answer {
    Approve,
    Cancel,
}

impl Question {
    fn data(&self, answer: Answer) -> String {
        let word = match answer {
            Answer::Approve => "approve",
            Answer::Cancel => "cancel",
        };
        format!("{word}:{}", self.number)
    }

    fn read(&self, data: &str) -> Option<Answer> {
        [Answer::Approve, Answer::Cancel]
            .into_iter()
            .find(|answer| self.data(*answer) == data)
    }

    // A failed message leaves the approval to the computer.
    fn check(&mut self) {
        let Message::Sending(pending) = &self.message else {
            return;
        };
        // The result can be read once.
        if let Some((status, _)) = pending.poll() {
            self.message = if status.starts_with("acknowledged") {
                Message::Sent
            } else {
                crate::cause::note("whatsapp · approval", status);
                Message::Missing
            };
        }
    }
}

impl App {
    /// Follow the saved settings: online, or not connected at all.
    pub(super) fn connect_phone(&mut self) {
        let settings = &self.preferences.whatsapp;
        let online = settings.opted_in && settings.enabled;
        let account = settings.account.clone().filter(|_| online);
        if let Some(phone) = &mut self.phone
            && !phone.link.unlinking()
        {
            phone.link.serve(account);
        }
    }

    pub(super) fn save_whatsapp(&mut self, settings: crate::config::WhatsApp) -> Result<()> {
        let mut preferences = self.preferences.clone();
        preferences.whatsapp = settings.clone();
        preferences.validate()?;
        if let Some(profile) = &self.profile {
            profile.save_preferences(&preferences)?;
        }
        self.preferences = preferences;
        // Another page may be editing a copy of the same file.
        self.draft.whatsapp = settings;
        self.connect_phone();
        let settings = &self.preferences.whatsapp;
        let allowed = |caller| settings.opted_in && settings.callers.contains(caller);
        let remote = self.call.phone.as_ref();
        if remote.is_some_and(|remote| !allowed(&remote.caller)) {
            // A phone that lost its access does not finish its call.
            self.cancel();
        }
        Ok(())
    }

    pub(super) fn poll_phone(&mut self) {
        let Some(phone) = &mut self.phone else { return };
        phone.expire_refused(Local::now());
        if let Some(event) = phone.link.poll() {
            self.link_changed(event);
        }
        if let Some(offer) = self.phone.as_ref().and_then(|phone| phone.link.offer()) {
            self.ringing(&offer);
        }
        self.poll_question();
        self.poll_line();
    }

    fn link_changed(&mut self, event: LinkEvent) {
        if let Some(phone) = &mut self.phone {
            phone.still_linked = event == LinkEvent::StillLinked;
        }
        let mut settings = self.preferences.whatsapp.clone();
        (settings.account, settings.enabled) = match event {
            LinkEvent::Linked(account) => (Some(account), true),
            LinkEvent::Unlinked => (None, false),
            // Go back online. If the phone removed this computer already,
            // WhatsApp says so then.
            LinkEvent::StillLinked => return self.connect_phone(),
        };
        self.notice = self.save_whatsapp(settings).err();
    }

    fn ringing(&mut self, offer: &Offer) {
        if !self.preferences.whatsapp.callers.contains(&offer.caller) {
            if let Some(phone) = &mut self.phone {
                phone.refuse(&offer.caller, Local::now());
            }
            return;
        }
        let line = if offer.video {
            self.phone_ready().and_then(|()| match &self.phone {
                Some(phone) => phone.link.answer(offer),
                None => Err("WhatsApp is not connected."),
            })
        } else {
            Err("Call with video. OSKV does not answer voice calls.")
        };
        match line {
            Ok(line) => self.join(Remote::new(line, offer.caller.clone())),
            Err(reason) if !self.engaged() && self.turn.job.is_none() => {
                self.caption.finish(tr(reason).into(), true);
            }
            Err(_) => {}
        }
    }

    /// Call one of the allowed phones, for instance before leaving the desk.
    pub(super) fn dial(&mut self, number: String) -> Result<()> {
        self.phone_ready()?;
        let phone = self.phone.as_ref().ok_or("WhatsApp is not connected.")?;
        let line = phone.link.dial(number.clone())?;
        self.join(Remote::new(line, number));
        Ok(())
    }

    // Name what is missing now. Nobody may be at the computer to repair it.
    fn phone_ready(&mut self) -> Result<()> {
        self.refresh_access();
        self.speech_setup.refresh();
        if self.engaged() {
            Err("A call is already in progress.")
        } else if self.readiness() != Readiness::Ready {
            Err("Check the provider and the permissions before a WhatsApp call.")
        } else if !self.speech_setup.available() {
            Err("Set up voice input before a WhatsApp call.")
        } else {
            Ok(())
        }
    }

    pub(super) fn join(&mut self, remote: Remote) {
        if self.page.is_settings() {
            self.navigate(Page::Bar);
        }
        self.caption.clear();
        // The phone replaces the microphone of the computer. That one stays
        // closed after the call, since nobody may be at the desk.
        if self.in_call() {
            self.end_call();
        }
        self.held = None;
        self.call.phone = Some(remote);
    }

    fn poll_line(&mut self) {
        let Some(remote) = &mut self.call.phone else {
            return;
        };
        match remote.line.phase() {
            Phase::Ringing if remote.ringing() && remote.since.elapsed() >= RING => {
                self.phone_left("The WhatsApp call did not go through.");
            }
            Phase::Ringing => {}
            Phase::Live => {
                if !std::mem::replace(&mut remote.joined, true)
                    && !self.call.muted
                    && self.call.dictation.is_none()
                {
                    self.start_listening();
                }
                self.show_phone();
            }
            Phase::Ended => self.phone_left("WhatsApp call ended."),
        }
    }

    fn show_phone(&mut self) {
        let screen = self.controls_desktop().then(|| self.video());
        let view = self.phone_view();
        if let Some(remote) = &self.call.phone {
            remote.line.show(screen, view);
        }
    }

    // Like the microphone: what was spoken stops, what was typed goes on.
    fn phone_left(&mut self, reason: &'static str) {
        if self.turn.job.as_ref().is_some_and(|job| !job.spoken) {
            self.end_call();
        } else {
            self.cancel();
            self.caption.finish(tr(reason).into(), false);
        }
    }

    // OSKV's own windows are missing from the captures, so the phone needs
    // their words and the target of the gesture under review.
    fn phone_view(&self) -> View {
        if let Some(prompt) = &self.turn.approval {
            let question = self.call.phone.as_ref().and_then(|p| p.question.as_ref());
            let hint = match question.map(|question| &question.message) {
                Some(Message::Sending(_) | Message::Sent) => {
                    tr("Approve or cancel in the WhatsApp chat.")
                }
                _ => tr("Approve or cancel on the computer."),
            };
            return View {
                text: format!("{}\n{hint}", shorten(&prompt.request.label, 160)),
                target: prompt.request.point,
            };
        }
        let text = match self.caption.visible() {
            "" if self.call.muted => tr("Muted"),
            "" if self.turn.job.is_some() => tr("Working"),
            "" if self.call.mic.is_none() => tr("Loading…"),
            "" => tr("Listening"),
            reply => reply,
        };
        View {
            text: text.into(),
            target: None,
        }
    }

    // One message for each gesture under review. The spoken words never
    // approve anything, on the phone as at the computer.
    fn poll_question(&mut self) {
        let pressed = self.phone.as_ref().and_then(|phone| phone.link.pressed());
        if let Some(data) = pressed {
            self.answered(&data);
        }
        let (Some(phone), Some(remote)) = (&mut self.phone, &mut self.call.phone) else {
            return;
        };
        let Some(prompt) = &self.turn.approval else {
            remote.question = None;
            return;
        };
        let gesture = prompt.request.expires;
        let ringing = remote.ringing();
        match &mut remote.question {
            Some(question) if question.gesture == gesture => question.check(),
            _ if ringing => {}
            _ => {
                phone.questions += 1;
                let mut question = Question {
                    gesture,
                    number: phone.questions,
                    message: Message::Missing,
                };
                if let Some(text) = message(&prompt.request.label) {
                    let buttons = [
                        (tr("Approve"), question.data(Answer::Approve)),
                        (tr("Cancel"), question.data(Answer::Cancel)),
                    ];
                    if let Ok(pending) = phone.link.ask(&remote.caller, text, buttons) {
                        question.message = Message::Sending(pending);
                    }
                }
                remote.question = Some(question);
            }
        }
    }

    pub(super) fn answered(&mut self, data: &str) {
        let question = self.call.phone.as_ref().and_then(|p| p.question.as_ref());
        let current = self.turn.approval.as_ref().map(|p| p.request.expires);
        let answer = question
            .filter(|question| Some(question.gesture) == current)
            .and_then(|question| question.read(data));
        match answer {
            Some(Answer::Approve) => self.accept(),
            Some(Answer::Cancel) => self.decline(),
            None => {}
        }
    }
}

/// The whole gesture, or nothing. A cut text is not reviewable.
fn message(label: &str) -> Option<String> {
    let hint = tr("This request expires in 30 seconds.");
    (label.chars().count() <= REVIEWABLE).then(|| format!("{label}\n\n{hint}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whatsapp::TestPeer;

    const CALLER: &str = "+14185550123";

    fn call(phase: Phase) -> (App, TestPeer) {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.phone = Some(Phone::new(std::path::PathBuf::new()));
        let (line, peer) = Line::test(phase);
        app.join(Remote::new(line, CALLER.into()));
        (app, peer)
    }

    fn caption(app: &mut App) -> &str {
        app.caption.advance(Instant::now(), true);
        app.caption.visible()
    }

    fn review(app: &mut App, ctx: &Context) {
        app.turn.job = Some(Job::demo("Send".into()));
        while app.turn.approval.is_none() {
            app.poll_job(ctx);
        }
        app.poll_phone();
    }

    fn painted() -> Context {
        let ctx = Context::default();
        setup(&ctx);
        let _ = run_frame(&ctx, RawInput::default(), |_| {});
        ctx
    }

    #[test]
    fn oskv_listens_once_the_phone_picks_up_and_every_hang_up_reaches_it() {
        let (mut app, peer) = call(Phase::Ringing);
        app.poll_phone();
        assert!(app.in_call() && !app.call.simulated);
        peer.set(Phase::Live);
        app.poll_phone();
        assert!(app.call.simulated);
        assert_eq!(peer.view().text, tr("Loading…"));
        assert!(!peer.sees_the_screen(), "the demo never captures");
        // Muting keeps the line, and does not start to listen again.
        app.toggle_mute();
        app.poll_phone();
        assert!(app.call.muted && !app.call.simulated && !peer.hung_up());
        assert_eq!(peer.view().text, tr("Muted"));
        app.toggle_mute();
        assert!(app.call.simulated && !peer.hung_up());
        app.cancel();
        assert!(peer.hung_up() && !app.in_call());
    }

    #[test]
    fn a_call_that_nobody_answers_frees_the_line() {
        let wait = |app: &mut App, time: Duration| {
            app.call.phone.as_mut().unwrap().since = Instant::now().checked_sub(time).unwrap();
            app.poll_phone();
        };
        let (mut app, peer) = call(Phase::Ringing);
        wait(&mut app, RING - Duration::from_secs(5));
        assert!(app.engaged() && !peer.hung_up());
        wait(&mut app, RING);
        assert!(!app.engaged() && peer.hung_up());
        let shown = caption(&mut app);
        assert_eq!(shown, tr("The WhatsApp call did not go through."));
        // A call that was picked up lasts as long as it needs.
        let (mut app, peer) = call(Phase::Live);
        app.poll_phone();
        wait(&mut app, RING * 2);
        assert!(app.engaged() && !peer.hung_up());
    }

    #[test]
    fn an_unknown_phone_is_listed_with_the_time_of_its_call() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.phone = Some(Phone::new(std::path::PathBuf::new()));
        app.preferences.whatsapp.callers = vec![CALLER.into()];
        let listed = |app: &App| -> Vec<_> {
            let refused = &app.phone.as_ref().unwrap().refused;
            refused.iter().map(|r| r.caller.clone()).collect()
        };
        // A phone that is allowed hears why OSKV does not pick up.
        app.ringing(&Offer::test(CALLER, false));
        let video = "Call with video. OSKV does not answer voice calls.";
        assert_eq!(caption(&mut app), tr(video));
        assert!(listed(&app).is_empty());
        app.caption.clear();
        let before = Local::now();
        for video in [true, false] {
            app.ringing(&Offer::test("12025550199@lid", video));
        }
        assert_eq!(listed(&app), ["12025550199@lid"]);
        assert!(app.phone.as_ref().unwrap().refused[0].at >= before);
        assert!(caption(&mut app).is_empty() && !app.in_call());
    }

    #[test]
    fn a_stranger_never_takes_the_place_of_the_call_before() {
        let mut phone = Phone::new(std::path::PathBuf::new());
        let now = Local::now();
        let at = |minutes| now + TimeDelta::minutes(minutes);
        let listed = |phone: &Phone| -> Vec<_> {
            let refused = &phone.refused;
            refused.iter().map(|r| (r.caller.clone(), r.at)).collect()
        };
        phone.refuse("1@lid", at(0));
        phone.refuse("2@lid", at(1));
        // Another call of the same phone keeps its row.
        phone.refuse("1@lid", at(2));
        assert_eq!(
            listed(&phone),
            [("1@lid".into(), at(2)), ("2@lid".into(), at(1))]
        );
        phone.expire_refused(at(5));
        assert_eq!(phone.refused.len(), 2);
        phone.expire_refused(at(6));
        assert_eq!(listed(&phone), [("1@lid".into(), at(2))]);
        phone.expire_refused(at(1));
        assert!(phone.refused.is_empty(), "the clock went back");
        for i in 0..=REFUSED {
            phone.refuse(&format!("{i}@lid"), now);
        }
        assert_eq!(phone.refused.len(), REFUSED);
        assert_eq!(phone.refused[0].caller, "1@lid");
        phone.forget_refused("1@lid");
        assert_eq!(phone.refused[0].caller, "2@lid");
    }

    #[test]
    fn a_failed_unlink_goes_back_online_and_a_later_one_forgets_the_failure() {
        use crate::whatsapp::Status;
        let mut app = App::initialize(None, Page::WhatsApp, None, None);
        app.phone = Some(Phone::new(std::path::PathBuf::new()));
        let phone = |app: &App| {
            let phone = app.phone.as_ref().unwrap();
            (phone.link.status(), phone.still_linked)
        };
        for enabled in [true, false] {
            let settings = crate::config::WhatsApp {
                opted_in: true,
                enabled,
                account: Some("14185550100".into()),
                ..Default::default()
            };
            app.preferences.whatsapp = settings.clone();
            app.link_changed(LinkEvent::StillLinked);
            let status = if enabled {
                Status::Connecting
            } else {
                Status::Off
            };
            assert_eq!(phone(&app), (status, true));
            assert_eq!(app.preferences.whatsapp, settings);
        }
        app.link_changed(LinkEvent::Unlinked);
        assert_eq!(phone(&app), (Status::Off, false));
        assert_eq!(app.preferences.whatsapp.account, None);
    }

    #[test]
    fn a_phone_closes_the_microphone_of_the_computer_for_good() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.call.mic = Some(mic);
        app.phone = Some(Phone::new(std::path::PathBuf::new()));
        assert!(!app.engaged(), "a phone can take over");
        let (line, peer) = Line::test(Phase::Live);
        app.join(Remote::new(line, CALLER.into()));
        assert!(!source.started() && app.call.mic.is_none());
        assert!(app.engaged(), "a second phone cannot");
        app.poll_phone();
        peer.set(Phase::Ended);
        app.poll_phone();
        app.resume_call();
        assert!(!app.in_call() && !source.started());
    }

    #[test]
    fn a_phone_that_calls_during_a_command_keeps_the_microphone_closed_after_both() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.call.mic = Some(mic);
        app.hold_call();
        let (line, _peer) = Line::test(Phase::Live);
        app.join(Remote::new(line, CALLER.into()));
        app.resume_call();
        assert!(app.call.phone.is_some() && app.held.is_none() && !source.started());
    }

    #[test]
    fn a_phone_and_the_person_at_the_desk_share_no_exchange() {
        use crate::dictation::Conversation;
        let (mut app, _peer) = call(Phase::Live);
        let context = |app: &mut App, text: &str| match app.typed_command(text.into()) {
            Command::Text { dialogue, .. } => dialogue,
            _ => panic!("expected a typed command"),
        };
        let phone = app.call.phone.take();
        context(&mut app, "Open my report");
        app.finish(Ok("Which one?".into()));
        app.call.phone = phone;
        app.converse(Conversation::test_input(0).0);
        let heard = |app: &App| app.call.dictation.as_ref().unwrap().dialogue.snapshot();
        assert!(heard(&app).is_empty());
        assert!(context(&mut app, "The second").is_empty());
        app.finish(Ok("It is open.".into()));
        assert!(heard(&app).is_empty());
    }

    #[test]
    fn the_end_of_the_call_stops_spoken_work_only() {
        for spoken in [true, false] {
            let (mut app, peer) = call(Phase::Live);
            app.poll_phone();
            let mut job = Job::demo("Send".into());
            job.spoken = spoken;
            app.turn.job = Some(job);
            peer.set(Phase::Ended);
            app.poll_phone();
            assert!(!app.in_call());
            assert_eq!(app.turn.job.is_some(), !spoken);
        }
    }

    #[test]
    fn the_bar_names_whatsapp_during_its_calls_only() {
        let ctx = painted();
        let (mut app, _peer) = call(Phase::Live);
        // Where the label ends and where the logo of WhatsApp is.
        let bar = |app: &mut App| {
            let frame = run_frame(&ctx, RawInput::default(), |ui| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| app.bar(ui, None));
            });
            let shapes = || frame.shapes.iter().map(|shape| &shape.shape);
            let label = shapes().find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == tr("Controlled by") => {
                    Some(shape.visual_bounding_rect())
                }
                _ => None,
            });
            let logo = shapes()
                .find(|shape| {
                    !matches!(shape, Shape::Text(_)) && shape.texture_id() != TextureId::default()
                })
                .map(Shape::visual_bounding_rect);
            label.zip(logo)
        };
        let (label, logo) = bar(&mut app).unwrap();
        assert!(label.right() < logo.left());
        // The animation starts here.
        assert!(logo.right() + 4. < App::tool_bounds().left() - 65. - 48.);
        app.turn.job = Some(Job::demo("Send".into()));
        assert_eq!(bar(&mut app), Some((label, logo)));
        app.cancel();
        assert_eq!(bar(&mut app), None);
        app.voice();
        assert!(app.in_call());
        assert_eq!(bar(&mut app), None);
    }

    #[test]
    fn a_removed_phone_is_hung_up_at_once() {
        let (mut app, peer) = call(Phase::Live);
        let mut settings = crate::config::WhatsApp {
            opted_in: true,
            ..Default::default()
        };
        settings.allow(CALLER).unwrap();
        settings.allow("+14185550177").unwrap();
        app.save_whatsapp(settings.clone()).unwrap();
        assert!(!peer.hung_up());
        settings.callers.retain(|caller| caller != CALLER);
        app.save_whatsapp(settings).unwrap();
        assert!(peer.hung_up() && !app.in_call());
    }

    #[test]
    fn turning_whatsapp_off_hangs_up_and_keeps_the_account() {
        let (mut app, peer) = call(Phase::Live);
        let mut settings = crate::config::WhatsApp {
            opted_in: true,
            enabled: true,
            account: Some("14185550100".into()),
            ..Default::default()
        };
        settings.allow(CALLER).unwrap();
        let status = |app: &App| app.phone.as_ref().unwrap().link.status();
        app.save_whatsapp(settings.clone()).unwrap();
        assert!(!peer.hung_up());
        assert_eq!(status(&app), crate::whatsapp::Status::Connecting);
        settings.opted_in = false;
        app.save_whatsapp(settings.clone()).unwrap();
        assert!(peer.hung_up() && !app.in_call());
        assert_eq!(status(&app), crate::whatsapp::Status::Off);
        assert_eq!(app.preferences.whatsapp, settings);
    }

    #[test]
    fn the_buttons_answer_the_gesture_they_came_with() {
        let ctx = painted();
        let (mut app, peer) = call(Phase::Live);
        app.poll_phone();
        review(&mut app, &ctx);
        let shown = peer.view();
        assert!(
            shown
                .text
                .contains(&app.turn.approval.as_ref().unwrap().request.label)
        );
        // Offline, the message fails and the prompt stays on the computer.
        assert!(
            shown
                .text
                .ends_with(tr("Approve or cancel on the computer."))
        );

        for stale in ["approve:0", "approve:2", "approve", "yes", ""] {
            app.answered(stale);
            assert!(app.turn.approval.is_some(), "{stale}");
        }
        app.answered("cancel:1");
        assert!(app.turn.approval.is_none() && app.turn.job.is_none());
        assert!(app.in_call(), "declining keeps the call");

        // The second gesture has its own number.
        review(&mut app, &ctx);
        app.answered("approve:1");
        assert!(app.turn.approval.is_some());
        app.answered("approve:2");
        assert!(app.turn.approval.is_none() && app.turn.job.is_some());
    }

    #[test]
    fn a_gesture_too_long_for_the_message_is_reviewed_on_the_computer() {
        assert!(message(&"é".repeat(REVIEWABLE)).is_some());
        assert!(message(&"é".repeat(REVIEWABLE + 1)).is_none());
        assert!(message(&"é".repeat(REVIEWABLE)).unwrap().chars().count() <= 1024);
    }
}
