mod approval;
mod bar;
mod focus;
mod overlay;
mod permissions;
mod personalize;
mod repair;
mod settings;
mod theme;
use super::{
    caption::Caption,
    config::{Damaged, Preferences, Profile, Provider, Result, Secret},
    dictation::Prepared,
    i18n::tr,
    planner::Command,
    platform::{self, Binding},
    session::{Approval, Event, Job, Outcome},
    voice::Mic,
};
use eframe::egui::*;
use global_hotkey::{
    GlobalHotKeyEvent, HotKeyState,
    hotkey::{Code, HotKey},
};
use std::{
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};
use theme::*;

#[derive(Debug, PartialEq, Clone, Copy, Eq, Hash)]
pub enum Page {
    Bar,
    Permissions,
    Repair,
    Settings,
    Keys,
    Voice,
    Usage,
    Model,
    Compatible,
    Personalize,
    About,
    Edit(Provider),
    Feedback,
    Confirm,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Readiness {
    DamagedSettings,
    MissingCredentials,
    MissingAccess,
    Ready,
}

impl Readiness {
    fn check(has_provider: bool, access: Option<(bool, bool)>) -> Self {
        match (has_provider, access) {
            (false, _) => Self::MissingCredentials,
            (true, None | Some((true, true))) => Self::Ready,
            _ => Self::MissingAccess,
        }
    }

    fn on_launch(self, requested: Page) -> Page {
        match self {
            Self::DamagedSettings if requested == Page::Bar => Page::Repair,
            Self::DamagedSettings => requested.unless_damaged(true),
            Self::MissingCredentials if requested == Page::Bar => Page::Keys,
            _ => requested,
        }
    }
}

const PAD: f32 = 12.;
impl Page {
    fn level(self) -> WindowLevel {
        match self {
            Self::Bar | Self::Confirm => WindowLevel::AlwaysOnTop,
            _ => WindowLevel::Normal,
        }
    }

    fn is_settings(self) -> bool {
        !matches!(
            self,
            Self::Bar | Self::Permissions | Self::Repair | Self::Confirm
        )
    }
}
pub fn size(page: Page) -> Vec2 {
    match page {
        Page::Bar => vec2(337., 70.),
        Page::Permissions => vec2(568., 258.),
        Page::Repair => vec2(568., 306.),
        Page::Confirm => vec2(224., 60.),
        _ => vec2(972., 666.),
    }
}
fn panel_clear(ctx: &Context, point: Option<(u32, u32)>) -> bool {
    point.is_none_or(|(x, y)| {
        ctx.input(|i| i.viewport().outer_rect)
            .is_some_and(|r| !r.expand(4.).contains(pos2(x as f32, y as f32)))
    })
}

fn intervening(ctx: &Context) -> bool {
    ctx.input(|i| i.pointer.any_down() || i.pointer.any_released())
}

struct Dispatch {
    hold: Option<platform::PointerHold>,
    travel: Option<platform::Travel>,
    first_in_call: bool,
    action: crate::action::Action,
    control: Option<crate::action::Control>,
    observed: Option<crate::confirmation::Observed>,
    pid: i32,
    created: Instant,
    reply: std::sync::mpsc::Sender<Result<crate::action::InputReceipt>>,
}

struct Lookahead {
    job: Job,
    pid: i32,
    started: Instant,
}
impl Lookahead {
    fn fresh(&self, front: Option<i32>) -> bool {
        front == Some(self.pid) && self.started.elapsed() < Duration::from_secs(3)
    }
}
pub struct App {
    profile: Option<Profile>,
    page: Page,
    settings: settings::State,
    speech_setup: settings::VoiceSetup,
    previous_size: Vec2,
    previous_target: Option<Pos2>,
    bar_pos: Option<Pos2>,
    text: String,
    secret: Secret,
    feedback: String,
    copied: bool,
    review: bool,
    recording: crate::telemetry::Recording,
    ledger: Option<crate::usage::Ledger>,
    key_saved: bool,
    key_error: Option<&'static str>,
    account: Result<Option<roomkit_auth::Account>>,
    account_task: Option<settings::AccountTask>,
    access: (bool, bool),
    checked_access: Instant,
    remove: bool,
    notice: Option<&'static str>,
    target: Option<i32>,
    recovery: focus::Recovery,
    hotkey: Option<Binding>,
    voice_key: platform::VoiceKey,
    preferences: Preferences,
    damaged: Option<Damaged>,
    draft: Preferences,
    recording_shortcut: bool,
    muted: bool,
    mic: Option<Mic>,
    video: Option<crate::frames::LiveScreen>,
    queued: Option<Command>,
    dictation: Option<crate::dictation::Conversation>,
    planning: Option<i32>,
    lookahead: Option<Lookahead>,
    attempts: u8,
    hang_up_check: Option<std::sync::mpsc::Receiver<()>>,
    cursor: Option<overlay::Cursor>,
    avoid: Option<Pos2>,
    aimed: Option<Instant>,
    pending: Option<Dispatch>,
    simulated: bool,
    job: Option<Job>,
    approval: Option<approval::Prompt>,
    caption: Caption,
}
impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        profile: Option<Profile>,
        page: Page,
        front: Option<i32>,
    ) -> Self {
        setup(&cc.egui_ctx);
        let mut app = Self::initialize(profile, page, front, None);
        app.cursor = overlay::Cursor::new(cc);
        #[cfg(target_os = "linux")]
        platform::register(cc, app.page == Page::Bar);
        if !app.demo() {
            #[cfg(target_os = "linux")]
            platform::resume();
            if app.damaged.is_none() {
                app.hotkey = Binding::register(app.preferences.shortcut, None);
            }
        }
        app
    }
    fn initialize(
        profile: Option<Profile>,
        page: Page,
        front: Option<i32>,
        hotkey: Option<Binding>,
    ) -> Self {
        let review = profile.as_ref().is_none_or(Profile::review);
        let (preferences, damaged) = match profile.as_ref().map(Profile::preferences) {
            Some(Err(damaged)) => (Preferences::default(), Some(damaged)),
            Some(Ok(preferences)) => (preferences, None),
            None => Default::default(),
        };
        let mut app = Self {
            profile,
            page,
            settings: settings::State::default(),
            speech_setup: Default::default(),
            previous_size: Vec2::ZERO,
            previous_target: None,
            bar_pos: None,
            text: String::new(),
            secret: Secret::default(),
            feedback: String::new(),
            copied: false,
            review,
            recording: Default::default(),
            ledger: None,
            key_saved: false,
            key_error: None,
            account: Ok(None),
            account_task: None,
            access: (true, true),
            checked_access: Instant::now(),
            remove: false,
            notice: None,
            target: front,
            recovery: focus::Recovery::default(),
            hotkey,
            voice_key: platform::VoiceKey::default(),
            preferences,
            damaged,
            draft: Preferences::default(),
            recording_shortcut: false,
            muted: false,
            mic: None,
            video: None,
            queued: None,
            dictation: None,
            planning: None,
            lookahead: None,
            attempts: 0,
            hang_up_check: None,
            cursor: None,
            avoid: None,
            aimed: None,
            pending: None,
            simulated: false,
            job: None,
            approval: None,
            caption: Caption::default(),
        };
        if !app.demo() {
            app.ledger = Profile::directory()
                .ok()
                .and_then(|dir| crate::usage::Ledger::open(dir).ok());
            app.speech_setup.refresh();
            app.refresh_access();
            if app.damaged.is_none() {
                app.start_services();
            }
            app.page = app.readiness().on_launch(page);
        }
        app
    }
    // What depends on the saved settings: the provider and local timings.
    fn start_services(&mut self) {
        self.reload();
        match crate::telemetry::Recording::open(self.preferences.telemetry) {
            Ok(recording) => self.recording = recording,
            Err(error) => self.notice = Some(error),
        }
    }
    fn command_trace(&self) -> crate::telemetry::Trace {
        let mut trace = self.recording.trace.clone();
        trace.meter = self.ledger.as_ref().map(|l| l.sender.clone());
        trace
    }
    fn demo(&self) -> bool {
        self.profile.is_none()
    }
    fn controls_desktop(&self) -> bool {
        platform::DESKTOP_CONTROL && !self.demo()
    }
    fn configured(&self) -> bool {
        self.account_task.is_none()
            && match &self.account {
                Ok(Some(account)) => crate::chatgpt::active(account).is_ok(),
                Ok(None) => self.key_saved,
                Err(_) => false,
            }
    }
    fn provider_ready(&self) -> bool {
        match self.preferences.connections.active {
            Some(_) => self.key_saved,
            None => self.configured(),
        }
    }
    fn refresh_access(&mut self) {
        if self.controls_desktop() {
            self.access = platform::access();
            self.checked_access = Instant::now();
        }
    }
    fn readiness(&self) -> Readiness {
        if self.damaged.is_some() {
            Readiness::DamagedSettings
        } else if self.demo() {
            Readiness::Ready
        } else {
            Readiness::check(
                self.provider_ready(),
                self.controls_desktop().then_some(self.access),
            )
        }
    }
    fn reload(&mut self) {
        self.key_saved = false;
        if self.notice == self.key_error.take() {
            self.notice = None;
        }
        let result = match self.preferences.selected() {
            Ok(Some(provider)) => {
                self.account = Ok(None);
                provider.saved()
            }
            Ok(None) => {
                self.account = crate::chatgpt::account();
                Provider::OpenAI.saved()
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(saved) => self.key_saved = saved,
            Err(e) => {
                self.key_error = Some(e);
                self.notice = Some(e);
            }
        }
    }
    // A locked keychain is not a missing key. Name the actual problem.
    fn credential_problem(&self) -> &'static str {
        match &self.account {
            Err(error) => Some(*error),
            Ok(Some(account)) => crate::chatgpt::active(account).err(),
            Ok(None) => self.key_error,
        }
        .unwrap_or("Choose a provider and check its credentials.")
    }
    fn navigate(&mut self, page: Page) {
        let page = page.unless_damaged(self.damaged.is_some());
        if page != Page::Bar {
            self.caption.clear();
        }
        if self.page != page {
            if let Some(task) = &mut self.account_task {
                task.cancel_login();
            }
            if matches!(page, Page::Voice | Page::Keys) && !self.demo() {
                self.speech_setup.refresh();
            }
            if page == Page::Keys
                && !self.demo()
                && self.account_task.is_none()
                && self.preferences.connections.active.is_none()
            {
                self.account = crate::chatgpt::account();
            }
            self.settings = settings::State::default();
        }
        self.recording_shortcut = false;
        self.draft = if matches!(page, Page::Personalize | Page::Model) {
            self.preferences.clone()
        } else {
            Preferences::default()
        };
        self.notice = self.key_error.filter(|_| page == Page::Keys);
        self.secret = Secret::default();
        self.remove = false;
        self.copied = false;
        self.page = page;
    }
    fn invalidate_lookahead(&mut self) {
        self.planning = None;
        if self.lookahead.take().is_some() {
            timing!("OSKV lookahead · discarded");
        }
    }
    fn provider_session(&self) -> std::sync::Arc<crate::providers::Session> {
        self.dictation.as_ref().map_or_else(
            || crate::providers::Session::new(&self.preferences),
            |call| call.provider.clone(),
        )
    }
    fn anticipate_followup(&mut self, initial: Option<Prepared>) {
        if !self.controls_desktop()
            || self.review
            || self.lookahead.is_some()
            || self.attempts >= 2
            || self.approval.is_some()
            || self.pending.is_some()
        {
            return;
        }
        let (Some(pid), Some(command), Some(video)) = (self.planning, &self.queued, &self.video)
        else {
            return;
        };
        if platform::front() != Some(pid) {
            return;
        }
        timing!(
            "OSKV lookahead · planning · frame={}",
            video.reader().number()
        );
        self.attempts += 1;
        self.lookahead = Some(Lookahead {
            pid,
            started: Instant::now(),
            job: Job::prepare(
                command.clone(),
                false,
                initial,
                self.provider_session(),
                video.reader(),
            ),
        });
    }
    fn clear_turn(&mut self) {
        self.invalidate_lookahead();
        self.hang_up_check = None;
        if let Some(job) = &self.job {
            job.trace.mark("job.closed");
        }
        self.job = None;
        self.pending = None;
        self.avoid = None;
        self.aimed = None;
        self.approval = None;
    }
    fn speaking(&self) -> bool {
        if self.dictation.as_ref().is_some_and(|s| s.pending()) {
            return true;
        }
        self.mic.as_ref().is_some_and(Mic::active)
    }
    fn finish(&mut self, outcome: Result<String>) {
        if let Some(job) = &self.job {
            job.trace.mark(if outcome.is_ok() {
                "job.ok"
            } else {
                "job.error"
            });
        }
        timing!(
            "OSKV turn · success={} queued={} speaking={}",
            outcome.is_ok(),
            self.queued.is_some(),
            self.speaking()
        );
        let interrupted = self.job.is_some() && (self.speaking() || self.queued.is_some());
        if let Some(dictation) = &mut self.dictation {
            // The early returns below suppress the reply, not the user's words.
            let displayed = outcome.as_deref().ok().filter(|_| !interrupted);
            dictation.dialogue.finish(outcome.is_ok(), displayed);
        }
        let prepared = self.lookahead.take();
        self.clear_turn();
        let next = self.queued.take();
        if outcome.is_ok() {
            if let Some(command) = next {
                if self.available() {
                    if let Some(dictation) = &mut self.dictation {
                        dictation.dialogue.begin(&command);
                    }
                    if let Some(plan) = prepared.filter(|p| p.fresh(platform::front())) {
                        timing!(
                            "OSKV lookahead · committed · overlap_ms={}",
                            plan.started.elapsed().as_millis()
                        );
                        self.caption.clear();
                        self.job = Some(plan.job.commit());
                    } else {
                        self.submit(command);
                    }
                } else {
                    self.mic = None;
                    self.dictation = None;
                }
                return;
            }
            if self.speaking() {
                // A following dictation is in progress. Keep the microphone
                // indicator visible and let that utterance finish normally.
                return;
            }
        }

        let error = outcome.is_err();
        if let Err(reason) = &outcome {
            self.discard_followup();
            timing!(
                "OSKV turn · interrupted · listening={} muted={} reason={reason}",
                self.mic.is_some(),
                self.muted
            );
        }
        let mut text = outcome.unwrap_or_else(|reason| tr(reason).into());
        if interrupted {
            text.push_str(tr(" The next utterance was cancelled."));
        }
        if error && self.mic.is_some() {
            text.push_str(tr(" Still listening."));
        }
        if !error && *crate::timings::REPLIES {
            timing!("OSKV voice · reply text={text:?}");
        }
        self.caption.finish(text, error);
        self.navigate(Page::Bar);
    }
    fn discard_followup(&mut self) {
        if let Some(dictation) = &mut self.dictation {
            // Dictation needs the rest of the segment to line up decoder replies.
            dictation.discard_pending();
            return;
        }
        if let Some(mic) = &mut self.mic {
            mic.discard_current();
        }
    }
    fn voice_failure(&mut self, reason: &'static str) {
        timing!("OSKV audio · session_failed · reason={reason}");
        let mut text = String::from(tr(reason));
        if self.job.as_ref().is_some_and(|job| !job.spoken) {
            self.end_call();
            text.push_str(tr(" The current task continues."));
        } else {
            self.cancel();
        }
        self.caption.finish(text, true);
    }
    // Drop everything that was spoken. A typed task keeps its approval and
    // the space cleared around its target.
    fn end_call(&mut self) {
        self.invalidate_lookahead();
        self.hang_up_check = None;
        self.queued = None;
        self.dictation = None;
        self.mic = None;
        self.simulated = false;
        self.muted = false;
        if self.aimed.is_none() {
            self.avoid = None;
        }
    }
    fn decline(&mut self) {
        timing!("OSKV approval · cancelled");
        self.finish(Err("Gesture cancelled."));
    }
    fn cancel(&mut self) {
        self.dictation = None;
        self.clear_turn();
        self.caption.clear();
        self.mic = None;
        self.simulated = false;
        self.muted = false;
        self.queued = None;
        self.navigate(Page::Bar);
    }
    fn available(&mut self) -> bool {
        self.refresh_access();
        if self.readiness() == Readiness::MissingCredentials
            && (self.key_error.is_some() || self.account.is_err())
        {
            // The user may have unlocked the keychain since the last attempt.
            self.reload();
        }
        match self.readiness() {
            Readiness::Ready => return true,
            Readiness::DamagedSettings => self.navigate(Page::Repair),
            Readiness::MissingCredentials => {
                self.navigate(Page::Keys);
                self.notice = Some(self.credential_problem());
            }
            Readiness::MissingAccess => self.navigate(Page::Permissions),
        }
        false
    }
    fn video(&mut self) -> crate::frames::Reader {
        self.video
            .get_or_insert_with(|| crate::frames::LiveScreen::start(self.recording.trace.clone()))
            .reader()
    }
    fn submit(&mut self, command: Command) {
        self.submit_with_plan(command, None);
    }
    fn submit_with_plan(&mut self, command: Command, initial: Option<Prepared>) {
        if self.job.is_some() {
            return;
        }
        self.caption.clear();
        let spoken = command.spoken();
        let mut job = if self.demo() {
            Job::demo(match command {
                Command::Text(label, _) => label,
                _ => tr("Try approval").into(),
            })
        } else if !self.controls_desktop() {
            let session = self.provider_session();
            let trace = command.trace();
            let mut job =
                Job::conversation(move || crate::planner::Planner::configured(command, &session));
            job.trace = trace;
            job
        } else {
            // A new spoken command needs the same focus restoration as a
            // typed one. Never undo an app switch initiated by a live click.
            if !matches!(&command, Command::Transcript { receipts, .. } if !receipts.is_empty()) {
                platform::restore(self.target);
            }
            Job::prepare(
                command,
                self.review,
                initial,
                self.provider_session(),
                self.video(),
            )
            .commit()
        };
        job.spoken = spoken;
        self.job = Some(job);
        self.navigate(Page::Bar);
    }
    fn in_call(&self) -> bool {
        self.dictation.is_some() || self.mic.is_some() || self.simulated || self.muted
    }
    fn voice(&mut self) {
        if self.in_call() {
            self.cancel();
        } else if self.page == Page::Bar && self.text.is_empty() {
            if !self.demo() {
                self.speech_setup.refresh();
            }
            if !self.demo() && !self.speech_setup.available() {
                if self.job.is_none() {
                    self.navigate(Page::Voice);
                }
            } else if self.job.is_some() || self.available() {
                self.caption.clear();
                self.start_listening();
            }
        }
    }
    fn start_listening(&mut self) {
        self.muted = false;
        if self.demo() {
            self.simulated = true;
            return;
        }
        match crate::dictation::Conversation::start(
            self.command_trace(),
            crate::providers::Session::new(&self.preferences),
        ) {
            Ok(session) => {
                self.dictation = Some(session);
                platform::restore(self.target);
            }
            Err(e) => self.voice_failure(e),
        }
    }
    fn toggle_mute(&mut self) {
        timing!("OSKV audio · mute={}", !self.muted);
        if self.muted {
            self.start_listening();
        } else if self.in_call() {
            // Release the device and discard the partial phrase, pre-roll and
            // outstanding guesses. A committed command keeps its approval.
            self.mic = None;
            self.simulated = false;
            self.muted = true;
            self.dictation = None;
            self.avoid = None;
            if !self.demo() {
                platform::restore(self.target);
            }
        }
    }
    fn remote_hang_up(&mut self) {
        timing!("OSKV audio · hang_up");
        self.cancel();
        self.caption.finish(tr("Listening ended.").into(), false);
    }
    fn preempt(&mut self, stop: bool, is_final: bool) {
        timing!(
            "OSKV voice · preempt kind={} is_final={is_final} busy={} queued={} pending={} approval={}",
            if stop { "stop" } else { "redirect" },
            self.job.is_some(),
            self.queued.is_some(),
            self.pending.is_some(),
            self.approval.is_some()
        );
        // poll_mic runs before dispatch. Disconnect the old writer, including
        // any gesture already travelling, before the event loop can send it.
        // Keep the decoder and the interrupting utterance alive.
        if let Some(dictation) = &mut self.dictation {
            dictation.dialogue.finish(false, None);
        }
        self.clear_turn();
        self.queued = None;
        self.attempts = 0;
        self.caption.clear();
        self.navigate(Page::Bar);
        if stop {
            self.caption
                .finish(tr("Task stopped. Still listening.").into(), false);
        }
    }
    fn incorporated(&mut self, segment: &str) {
        // Another final may have arrived since the worker read this one.
        // Only remove the acknowledged prefix, never the next instruction.
        let Some(Command::Transcript { text, trace, .. }) = self.queued.as_mut() else {
            return;
        };
        let previous = trace.clone();
        if text == segment {
            self.queued = None;
        } else if text
            .strip_prefix(segment)
            .is_some_and(|s| s.starts_with(' '))
        {
            text.drain(..=segment.len());
        } else {
            return;
        }
        if let Some(job) = &self.job {
            previous.link("incorporated", &job.trace);
        }
        if let Some(dictation) = &mut self.dictation {
            dictation.dialogue.incorporate(segment);
            dictation.dialogue.refresh(&mut self.queued);
        }
        self.lookahead = None;
        self.hang_up_check = None;
        timing!("OSKV voice · incorporated queued={}", self.queued.is_some());
    }
    fn dictation_mode(&self) -> crate::dictation::Mode {
        use crate::dictation::Mode;
        if !self.controls_desktop()
            || self.review
            || self.page != Page::Bar
            || self.queued.is_some()
        {
            Mode::Off
        } else if self.job.is_none() {
            Mode::Live
        } else {
            Mode::Prepare
        }
    }

    fn poll_dictation(&mut self, ctx: &Context) -> Result<()> {
        use crate::dictation::{Event as LiveEvent, Mode};
        if self.mic.is_none()
            && !self.demo()
            && let Some(session) = &mut self.dictation
        {
            if !session.ready()? {
                return Ok(());
            }
            self.mic = Some(Mic::start()?);
            self.recording.trace.mark("mic.listening");
        }
        let mode = self.dictation_mode();
        let desktop = self.controls_desktop();
        let Some(mic) = self.mic.as_mut() else {
            return Ok(());
        };
        let was_active = mic.active();
        let utterance = mic.tick()?;
        let Some(conversation) = self.dictation.as_mut() else {
            return Ok(());
        };
        if let Some(utterance) = utterance {
            conversation.feed(&utterance.pcm, Some(utterance.speech), self.target)?;
        } else if mic.active() {
            if !was_active {
                self.caption.clear();
            }
            let (_, _, audio) = mic.progress();
            conversation.feed(audio, None, self.target)?;
        }
        if !conversation.pending() {
            return Ok(());
        }
        let video = desktop.then(|| {
            self.video
                .get_or_insert_with(|| {
                    crate::frames::LiveScreen::start(self.recording.trace.clone())
                })
                .reader()
        });
        let update = conversation.poll(video.as_ref(), mode, self.job.is_some(), |p| {
            !intervening(ctx) && panel_clear(ctx, Some(p))
        })?;
        if mode == Mode::Live && !conversation.aiming() {
            self.avoid = None;
        }
        match update {
            Some(LiveEvent::Preempt { stop, is_final }) => self.preempt(stop, is_final),
            Some(LiveEvent::Interrupted(reason)) => self.finish(Err(reason)),
            Some(LiveEvent::Aim(point)) => {
                self.avoid = Some(pos2(point.0 as f32, point.1 as f32));
                self.previous_size = Vec2::ZERO;
                if let Some(c) = &mut self.cursor {
                    c.aim(point, tr("Target"));
                }
            }
            Some(LiveEvent::Sent) => {
                self.avoid = None;
                if let Some(c) = &mut self.cursor {
                    c.pulse(tr("Click"));
                }
            }
            Some(LiveEvent::Final(command, plan)) => {
                if self.job.is_some() {
                    self.queue_followup(command, plan)?;
                } else {
                    self.avoid = None;
                    conversation.dialogue.begin(&command);
                    self.submit_with_plan(command, plan);
                }
            }
            None => {}
        }
        Ok(())
    }
    fn queue_followup(&mut self, command: Command, initial: Option<Prepared>) -> Result<()> {
        let job = self.job.as_ref().ok_or("No active command.")?;
        let Command::Transcript { text: extra, .. } = &command else {
            unreachable!()
        };
        // Refuse it before the worker or the next turn can see a part of it.
        if let Some(Command::Transcript { text, .. }) = &self.queued
            && text.len() + 1 + extra.len() > 8192
        {
            let refused = tr("Follow-up too long. The current task continues.");
            self.caption.finish(refused.into(), true);
            return Ok(());
        }
        command.trace().link("queued", &job.trace);
        job.follow_up(extra);
        if let Some(Command::Transcript { text, trace, .. }) = &mut self.queued {
            command.trace().link("merged", trace);
            text.push(' ');
            text.push_str(extra);
        } else {
            self.queued = Some(command);
        }
        self.lookahead = None;
        self.attempts = 0;
        self.hang_up_check = None;
        self.anticipate_followup(initial);
        Ok(())
    }
    fn preview_aiming(&self) -> bool {
        self.dictation.as_ref().is_some_and(|s| s.aiming())
    }
    fn poll_mic(&mut self, ctx: &Context) {
        if let Err(error) = self.poll_dictation(ctx) {
            self.voice_failure(error);
        }
    }
    fn poll_shortcuts(&mut self) {
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if let Some(prompt) = self.approval.as_mut() {
                prompt.shortcut(event);
            }
            if self
                .hotkey
                .as_ref()
                .is_none_or(|b| b.key.id() != event.id())
            {
                continue;
            }
            let down = event.state() == HotKeyState::Pressed;
            let defer = platform::shortcuts_require_focus()
                && self.page == Page::Bar
                && self.text.is_empty()
                && !self.in_call()
                && !self.recording_shortcut;
            if self.voice_key.trigger(down, defer) {
                if self.recording_shortcut {
                    self.draft.shortcut = self.preferences.shortcut;
                    self.recording_shortcut = false;
                    self.notice = None;
                } else {
                    self.voice()
                }
            }
        }
    }
    fn tick(&mut self, ctx: &Context) {
        self.poll_account(ctx);
        self.speech_setup.poll();
        if self.controls_desktop()
            && matches!(self.page, Page::Bar | Page::Permissions | Page::Settings)
            && (self.checked_access.elapsed() >= Duration::from_secs(1)
                || ctx.input(|i| i.events.contains(&eframe::egui::Event::WindowFocused(true))))
        {
            self.refresh_access();
        }
        if self.page == Page::Permissions && self.readiness() == Readiness::Ready {
            // The user may have switched applications while granting access.
            // Keep the draft and require a fresh send before acting.
            self.navigate(Page::Bar);
        }
        let front = platform::front();
        self.target = front.or(self.target);
        let missing = front.is_none()
            && self.controls_desktop()
            && self.page == Page::Bar
            && self.text.is_empty()
            && (self.job.is_some() || self.speaking())
            && !intervening(ctx);
        if let Some(previous) = self.recovery.poll(
            self.target.filter(|_| missing),
            Instant::now(),
            platform::application_exited,
        ) {
            let requested = platform::restore_desktop();
            timing!("OSKV focus · previous={previous} exited=true desktop_requested={requested}");
        }
        self.poll_shortcuts();
        if self.planning.is_some() && self.planning != platform::front() {
            self.invalidate_lookahead();
        }
        self.poll_mic(ctx);
        if self.job.is_none() && !self.speaking() {
            self.video = None;
        }
        if !self.demo()
            && self.approval.is_some()
            && let (Some(job), Some(queued)) = (&self.job, &self.queued)
        {
            // One check per queued revision. It can only cancel the pending
            // gesture. Its receiver is discarded with the owning turn.
            let session = self.provider_session();
            let check = self
                .hang_up_check
                .get_or_insert_with(|| job.check_hang_up(queued.clone(), session));
            if check.try_recv().is_ok() {
                queued.trace().mark("hang_up");
                self.remote_hang_up();
                return;
            }
        }
        if self.approval.is_some() {
            self.poll_approval(ctx, front);
            return;
        }
        if let Some(request) = self.pending.take() {
            self.dispatch(ctx, request);
            return;
        }
        // Drain available text before painting so a burst of small deltas
        // cannot delay an approval, gesture or completed turn.
        while let Some(job) = &self.job {
            let event = match job.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Disconnected) => {
                    self.finish(Err("The command was interrupted."));
                    return;
                }
                Err(TryRecvError::Empty) => return,
            };
            match event {
                Event::Incorporated(segment) => {
                    self.incorporated(&segment);
                    continue;
                }
                Event::Planning(pid) => {
                    // An observation with no intervening input does not
                    // retire a follow-up already planned on this desktop.
                    if self.planning != Some(pid) {
                        self.invalidate_lookahead();
                        self.planning = Some(pid);
                    }
                    self.anticipate_followup(None);
                    continue;
                }
                Event::Text(text) => {
                    if !self.speaking() && self.queued.is_none() {
                        self.caption.append(&text);
                    }
                    continue;
                }
                Event::ClearText => {
                    self.caption.clear();
                    continue;
                }
                Event::Finished(Ok(Outcome::HangUp)) => {
                    job.trace.mark("hang_up");
                    self.remote_hang_up()
                }
                Event::Finished(Ok(Outcome::Reply(text))) => self.finish(Ok(text)),
                Event::Finished(Err(error)) => self.finish(Err(error)),
                Event::Aim(point) => self.aim(point, false),
                Event::Approval(request) => self.show_approval(ctx, request),
                Event::Dispatch(action, control, observed, pid, created, first_in_call, reply) => {
                    self.invalidate_lookahead();
                    self.dispatch(
                        ctx,
                        Dispatch {
                            first_in_call,
                            hold: None,
                            travel: None,
                            action,
                            control,
                            observed,
                            pid,
                            created,
                            reply,
                        },
                    );
                }
            }
            break;
        }
    }
    fn aim(&mut self, point: (u32, u32), review: bool) {
        self.invalidate_lookahead();
        self.avoid = Some(pos2(point.0 as f32, point.1 as f32));
        self.previous_size = Vec2::ZERO;
        if let Some(job) = &self.job {
            job.trace
                .mark(if review { "approval.shown" } else { "aim" });
        }
        timing!("OSKV pointer · aim · point={point:?} review={review}");
        self.aimed = Some(Instant::now());
        if let Some(c) = self.cursor.as_mut() {
            c.aim(point, tr("Target"));
        }
    }

    fn dispatch(&mut self, ctx: &Context, mut request: Dispatch) {
        use crate::action::{ActionExt, Delivery, InputReceipt};
        let clear = panel_clear(ctx, request.action.point());
        let traveling = request.action.point().is_some()
            && self.aimed.is_some_and(|t| t.elapsed() < platform::AIM_TIME);
        let result = if !self.controls_desktop() || self.page != Page::Bar || intervening(ctx) {
            Err("Gesture interrupted by desktop activity.")
        } else if let crate::action::Action::Press { key } = &request.action
            && platform::shortcut_matches(key, self.preferences.shortcut)
        {
            Err("This shortcut is reserved for the OSKV microphone.")
        } else if platform::front() != Some(request.pid) {
            Err(crate::session::FOCUS)
        } else if let Some(mut hold) = request.hold.take() {
            match hold.poll() {
                Ok(false) => Ok(Delivery::Holding(hold)),
                Ok(true) => Ok(Delivery::Complete(InputReceipt::Sent)),
                Err(_) => Err("Gesture interrupted by desktop activity."),
            }
        } else if request.created.elapsed() > Duration::from_millis(500) {
            Err(if clear {
                "Gesture expired. No input sent."
            } else {
                "Area still obscured. Click cancelled."
            })
        } else if clear
            && let Some(point) = request.action.point()
            && match platform::Travel::advance(&mut request.travel, point) {
                Ok(arrived) => !arrived,
                Err(error) => {
                    self.aimed = None;
                    let _ = request.reply.send(Err(error));
                    return;
                }
            }
        {
            self.pending = Some(request);
            ctx.request_repaint_after(Duration::from_millis(8));
            return;
        } else if !clear || traveling {
            if !clear {
                self.previous_size = Vec2::ZERO;
            }
            self.pending = Some(request);
            ctx.request_repaint();
            return;
        } else {
            if let Some(job) = &self.job {
                job.trace.mark("input.begin");
            }
            request
                .action
                .begin(request.pid, request.control, request.observed)
        };
        let result = match result {
            Ok(Delivery::Holding(hold)) => {
                request.hold = Some(hold);
                self.pending = Some(request);
                ctx.request_repaint_after(Duration::from_millis(8));
                return;
            }
            Ok(Delivery::Complete(receipt)) => Ok(receipt),
            Err(error) => {
                request.hold = None;
                Err(error)
            }
        };
        if result.is_ok()
            && let Some(job) = &self.job
        {
            job.trace
                .input(request.action.kind(), request.first_in_call, false);
        }
        if result.is_ok()
            && let Some(session) = &mut self.dictation
        {
            session.dialogue.sent();
            session.dialogue.refresh(&mut self.queued);
            session.desktop_changed();
        }
        if result.is_ok()
            && request.action.point().is_some()
            && let Some(c) = self.cursor.as_mut()
        {
            use crate::action::Action;
            c.pulse(match request.action {
                Action::Click { .. } => tr("Click"),
                Action::DoubleClick { .. } => tr("Double-click"),
                Action::RightClick { .. } => tr("Right-click"),
                Action::LongPress { .. } => tr("Long press"),
                Action::Move { .. } => tr("Pointer"),
                _ => tr("Scroll"),
            });
        }
        self.aimed = None;
        let _ = request.reply.send(result);
    }

    fn dimensions(&self) -> Vec2 {
        match self.page {
            Page::Confirm => self
                .approval
                .as_ref()
                .map_or(size(self.page), |p| p.size(self.in_call())),
            Page::Bar if self.job.is_some() && !self.speaking() && !self.has_inline_reply() => {
                vec2(if self.in_call() { 216. } else { 176. }, 60.)
            }
            _ => size(self.page),
        }
    }
    fn bar_anchor(&self, screen: Vec2) -> Pos2 {
        self.bar_pos.map_or(pos2(screen.x * 0.5, 32.), |p| {
            p + vec2(size(Page::Bar).x * 0.5, 0.)
        })
    }

    // Reserve the full input even while the working indicator is compact.
    fn input_bounds(&self, ctx: &Context) -> Rect {
        let screen = monitor_size(ctx);
        let size = size(Page::Bar);
        Rect::from_min_size(
            place_panel(screen, size, self.bar_anchor(screen), None),
            size,
        )
    }

    fn layout(&mut self, ctx: &Context, reply_height: f32) {
        let screen = monitor_size(ctx);
        let current = ctx.input(|i| i.viewport().outer_rect);
        let mut next = self.dimensions() + vec2(0., reply_height);
        if self.page.is_settings() {
            next = next.min((screen - vec2(16., 56.)).max(vec2(820., 535.)));
        }
        if self.previous_size == next && self.previous_target == self.avoid {
            if self.page == Page::Bar
                && self.avoid.is_none()
                && !self.in_call()
                && self.job.is_none()
                && let Some(pos) = current
                && (pos.size() - next).length() < 1.
            {
                self.bar_pos = Some(pos.min)
            }
            return;
        }
        let mut pos = (screen - next) * 0.5;
        if let Some(prompt) = &self.approval {
            pos = prompt.position(screen, next).to_vec2();
        } else if matches!(self.page, Page::Bar | Page::Permissions | Page::Repair) {
            pos = place_panel(screen, next, self.bar_anchor(screen), self.avoid).to_vec2();
        } else {
            pos = pos.max(vec2(0., 28.)).min((screen - next).max(Vec2::ZERO));
        }
        // The same native window hosts settings, the bar and approvals.
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(self.page.level()));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(next));
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos.to_pos2()));
        self.previous_size = next;
        self.previous_target = self.avoid;
        ctx.request_repaint();
    }
}
fn monitor_size(ctx: &Context) -> Vec2 {
    ctx.input(|i| i.viewport().monitor_size.unwrap_or(vec2(1024., 768.)))
}

// Only a gesture target can displace the bar. Replies avoid the input instead.
fn place_panel(screen: Vec2, size: Vec2, anchor: Pos2, target: Option<Pos2>) -> Pos2 {
    let limit = (screen - size).max(Vec2::ZERO).to_pos2();
    let base = pos2(anchor.x - size.x / 2., anchor.y)
        .max(pos2(0., 28.))
        .min(limit);
    let Some(obstacle) = target else { return base };
    let candidates = [
        base,
        pos2(0., base.y),
        pos2(limit.x, base.y),
        pos2(base.x, limit.y),
        pos2(base.x, 28.),
    ];
    candidates
        .into_iter()
        .find(|&origin| {
            !Rect::from_min_size(origin, size)
                .expand(38.)
                .contains(obstacle)
        })
        .unwrap_or(base)
}
impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.; 4]
    }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.cancel();
            return;
        }
        let editing = matches!(self.page, Page::Edit(_) | Page::Compatible);
        if self.page != Page::Confirm && ctx.input(|i| i.key_pressed(Key::Escape) && i.focused) {
            match self.page {
                Page::Personalize if self.recording_shortcut => {
                    self.recording_shortcut = false;
                    self.notice = None;
                }
                _ if !self.settings.query.is_empty() => self.settings.query.clear(),
                Page::Edit(_) | Page::Model | Page::Compatible => self.navigate(Page::Keys),
                Page::Personalize => self.navigate(Page::Settings),
                Page::About if self.settings.license_open => self.settings.license_open = false,
                Page::Feedback => self.navigate(Page::About),
                Page::Bar if self.job.is_none() && !self.in_call() => {
                    self.caption.clear();
                    self.text.clear()
                }
                _ => self.cancel(),
            }
        }
        self.tick(ctx);
        #[cfg(target_os = "linux")]
        platform::voice_panel(self.voice_panel(ctx));
        let reduced = platform::reduce_motion();
        self.caption.advance(Instant::now(), reduced);
        let bubble = self.update_overlay(ctx, reduced);
        let reply_height = bubble.as_ref().map_or(0., |b| b.height());
        self.layout(ctx, reply_height);
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let bounds = Rect::from_min_size(
                pos2(PAD, PAD),
                self.previous_size - vec2(0., reply_height) - Vec2::splat(2. * PAD),
            );
            let time = (!reduced).then(|| ui.input(|i| i.time) as f32);
            if self.page == Page::Bar {
                self.bar_surface(ui, bounds, time);
            } else if self.page == Page::Confirm {
                surface(ui, bounds, 18, INDIGO.lerp_to_gamma(EDGE, 0.5));
            } else if !self.page.is_settings() {
                surface(ui, bounds, 22, EDGE);
            }
            let mut inner = ui.new_child(UiBuilder::new().max_rect(bounds));
            inner.set_clip_rect(bounds);

            if !self.page.is_settings() {
                let drag = rect(PAD, PAD, bounds.width(), bounds.height().min(60.));
                let grab = inner.interact(drag, Id::new("move"), Sense::drag());
                if grab.drag_started_by(PointerButton::Primary) && self.job.is_none() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag)
                }
            }
            if let Some(bubble) = bubble {
                bubble.show(ui, bounds);
            }
            match self.page {
                Page::Bar => self.bar(&mut inner, time),
                Page::Permissions => self.permissions(&mut inner),
                Page::Repair => self.repair(&mut inner),
                Page::Confirm => self.confirm(&mut inner, bounds),
                _ => self.settings_panel(&mut inner, bounds),
            }
        });
        if editing && !matches!(self.page, Page::Edit(_) | Page::Compatible) {
            ctx.data_mut(|d| d.remove::<text_edit::TextEditState>(Id::new("secret")));
        }
        let live = self.job.is_some()
            || self.mic.is_some()
            || self.simulated
            || self.caption.revealing()
            || (self.cursor.is_some() && !self.caption.visible().is_empty());
        ctx.request_repaint_after(Duration::from_millis(if live { 16 } else { 85 }));
        if self.dimensions() + vec2(0., reply_height) != self.previous_size {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_jobs_reuse_the_conversation_provider_until_hangup() {
        use std::sync::Arc;
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (call, _) = crate::dictation::Conversation::test_input(1);
        let session = Arc::downgrade(&call.provider);
        app.dictation = Some(call);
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
            app.mic = Some(mic);
            let (conversation, tx) = crate::dictation::Conversation::test_input(1);
            app.dictation = Some(conversation);
            app.video = Some(crate::frames::LiveScreen::produce(|| Ok(None)));
            app.job = Some(Job::demo("old".into()));
            app.aimed = Some(Instant::now());
            let (reply, sent) = std::sync::mpsc::channel();
            if review {
                let Ok(Event::Approval(a)) = app.job.as_ref().unwrap().events.recv() else {
                    panic!()
                };
                present(&mut app, a);
            } else {
                app.pending = Some(Dispatch {
                    first_in_call: true,
                    action: crate::action::Action::Click { x: 12, y: 34 },
                    pid: 5,
                    control: None,
                    observed: None,
                    hold: None,
                    travel: None,
                    created: Instant::now(),
                    reply,
                });
            }
            app.lookahead = Some(Lookahead {
                pid: 5,
                started: Instant::now(),
                job: Job::demo("stale".into()),
            });
            app.queued = Some(Command::Transcript {
                text: "follow-up".into(),
                receipts: vec![],
                trace: Default::default(),
                dialogue: String::new(),
            });
            tx.send((true, "Stop!".into())).unwrap();
            app.tick(&Context::default());
            assert!(app.job.is_none() && app.pending.is_none() && app.aimed.is_none());
            assert!(app.queued.is_none() && app.lookahead.is_none() && app.approval.is_none());
            if !review {
                assert_eq!(sent.try_recv().unwrap_err(), TryRecvError::Disconnected);
            }
            assert_eq!(app.page, Page::Bar);
            assert!(!app.dictation.as_ref().unwrap().pending());
            app.caption.advance(Instant::now(), true);
            assert_eq!(app.caption.visible(), tr("Task stopped. Still listening."));
            source.feed(vec![0; 1024].into()).unwrap();
            assert!(app.mic.as_mut().unwrap().tick().unwrap().is_none());
        }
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
        app.dictation = Some(dictation);
        app.queued = Some(Command::Transcript {
            text: "First detail. What next?".into(),
            receipts: vec![],
            trace: Default::default(),
            dialogue: String::new(),
        });
        app.lookahead = Some(Lookahead {
            pid: 5,
            started: Instant::now(),
            job: Job::demo("stale".into()),
        });
        app.incorporated("First detail.");
        assert!(app.lookahead.is_none());
        let Some(Command::Transcript { text, dialogue, .. }) = &app.queued else {
            panic!()
        };
        assert_eq!(text, "What next?");
        assert!(dialogue.contains("Open the page.") && dialogue.contains("First detail."));
        assert!(!dialogue.contains("What next?"));
        app.incorporated("What next?");
        assert!(app.queued.is_none());
        let context = app.dictation.as_ref().unwrap().dialogue.snapshot();
        assert_eq!(context.matches("First detail.").count(), 1);
        assert_eq!(context.matches("What next?").count(), 1);
    }

    #[test]
    fn queued_and_overlapping_speech_keep_the_topic_but_not_hidden_replies() {
        use crate::dictation::Conversation;
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, _source) = Mic::test_input();
        app.mic = Some(mic);
        let (mut dictation, _tx) = Conversation::test_input(0);
        dictation.dialogue.begin(&Command::Transcript {
            text: "Edit the first video.".into(),
            receipts: vec![],
            trace: Default::default(),
            dialogue: String::new(),
        });
        app.job = Some(Job::demo("first".into()));
        app.queued = Some(Command::Transcript {
            text: "The title.".into(),
            receipts: vec![],
            trace: Default::default(),
            dialogue: dictation.dialogue.snapshot(),
        });
        app.dictation = Some(dictation);
        app.finish(Ok("Hidden reply".into()));
        assert!(app.queued.is_none() && app.job.is_some());
        app.finish(Ok("Which title?".into()));
        let context = app.dictation.as_ref().unwrap().dialogue.snapshot();
        assert!(context.contains("first video") && context.contains("The title."));
        assert!(context.contains("Which title?") && !context.contains("Hidden"));
        app.toggle_mute();
        assert!(app.dictation.is_none());

        let (mut dictation, _tx) = Conversation::test_input(1);
        assert!(dictation.dialogue.snapshot().is_empty());
        dictation.dialogue.begin(&Command::Transcript {
            text: "The description.".into(),
            receipts: vec![],
            trace: Default::default(),
            dialogue: String::new(),
        });
        app.dictation = Some(dictation);
        app.job = Some(Job::demo("second".into()));
        app.finish(Ok("Already speaking".into()));
        let context = app.dictation.as_ref().unwrap().dialogue.snapshot();
        assert!(context.contains("The description.") && !context.contains("Already"));
        app.cancel();
        assert!(app.dictation.is_none());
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
        app.mic = Some(mic);
        for value in [1, 2] {
            app.submit(spoken(value));
            assert!(app.job.is_some());
            app.finish(Ok("Reply".into()));
            app.caption.advance(Instant::now(), true);
            assert_eq!(app.caption.visible(), "Reply");
            source.feed(vec![0; 1024].into()).unwrap();
            assert!(app.mic.as_mut().unwrap().tick().unwrap().is_none());
        }
        app.voice();
        assert!(!source.started());
        assert!(app.job.is_none() && app.mic.is_none());
    }

    #[test]
    fn interrupted_gestures_drop_the_followup_but_keep_the_same_mic() {
        for reason in [crate::session::FOCUS, crate::action::STALE] {
            let mut app = App::initialize(None, Page::Bar, None, None);
            let (mic, source) = Mic::test_input();
            app.mic = Some(mic);
            app.submit(spoken(1));
            app.queued = Some(spoken(2));
            app.lookahead = Some(Lookahead {
                pid: 7,
                started: Instant::now(),
                job: Job::demo("stale".into()),
            });
            app.finish(Err(reason));
            assert!(app.job.is_none() && app.queued.is_none() && app.lookahead.is_none());
            assert!(app.in_call() && !app.muted);
            app.caption.advance(Instant::now(), true);
            assert!(
                app.caption
                    .visible()
                    .contains(tr(" Still listening.").trim())
            );
            source.feed(vec![0; 1024].into()).unwrap();
            app.poll_mic(&Context::default());
            app.submit(spoken(3));
            assert!(app.job.is_some() && app.mic.is_some());
            app.toggle_mute();
            app.finish(Err(reason));
            assert!(app.in_call() && app.muted && app.mic.is_none());
        }
    }

    #[test]
    fn dictation_without_desktop_control_never_starts_screen_capture() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, _source) = Mic::test_input();
        let (session, words) = crate::dictation::Conversation::test_input(1);
        app.mic = Some(mic);
        app.dictation = Some(session);
        words.send((false, "Could you explain".into())).unwrap();
        app.poll_dictation(&Context::default()).unwrap();
        assert!(app.video.is_none());
        assert!(app.job.is_none());
    }

    #[test]
    fn audio_device_failure_still_ends_the_call() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.mic = Some(mic);
        app.submit(spoken(1));
        app.queued = Some(spoken(2));
        roomkit::voice::AudioCaptureSource::close(&*source);
        app.poll_mic(&Context::default());
        assert!(!app.in_call() && app.job.is_none() && app.queued.is_none());
    }

    #[test]
    fn audio_device_failure_keeps_a_typed_task_and_its_approval() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.mic = Some(mic);
        app.submit(Command::Text("typed".into(), Default::default()));
        let Event::Approval(approval) = app.job.as_ref().unwrap().events.recv().unwrap() else {
            panic!();
        };
        present(&mut app, approval);
        app.queued = Some(spoken(2));
        roomkit::voice::AudioCaptureSource::close(&*source);
        app.poll_mic(&Context::default());
        assert!(!app.in_call() && app.queued.is_none());
        assert!(app.job.is_some() && app.approval.is_some());
        assert_eq!(app.page, Page::Confirm);
    }

    #[test]
    fn an_oversized_followup_is_refused_without_ending_the_call_or_the_task() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, _source) = Mic::test_input();
        app.mic = Some(mic);
        app.submit(spoken("first"));
        app.queue_followup(spoken("second"), None).unwrap();
        app.queue_followup(spoken("x".repeat(8192)), None).unwrap();
        assert_eq!(app.queued, Some(spoken("second")));
        assert!(app.job.is_some() && app.in_call());
        app.caption.advance(Instant::now(), true);
        assert!(!app.caption.visible().is_empty());
    }

    #[test]
    fn approval_remains_available_during_continuous_listening() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, _source) = Mic::test_input();
        app.mic = Some(mic);
        app.submit(Command::Text("first".into(), Default::default()));
        let Event::Approval(approval) = app.job.as_ref().unwrap().events.recv().unwrap() else {
            panic!();
        };
        present(&mut app, approval);
        app.queue_followup(spoken(1), None).unwrap();
        app.queue_followup(spoken(2), None).unwrap();
        assert_eq!(app.queued, Some(spoken("1 2")));
        app.toggle_mute();
        assert!(app.mic.is_none() && app.muted);
        assert!(app.approval.is_some());
        assert_eq!(app.page, Page::Confirm);
        app.toggle_mute();
        assert!(app.simulated && !app.muted && app.approval.is_some());
        app.voice();
        assert!(!app.in_call());
        assert!(app.queued.is_none() && app.approval.is_none());
    }

    #[test]
    fn mute_disconnects_capture_discards_preview_and_survives_job_completion() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let (mic, source) = Mic::test_input();
        app.mic = Some(mic);
        app.dictation = Some(crate::dictation::Conversation::test_input(1).0);
        app.toggle_mute();
        assert!(!source.started());
        assert!(app.dictation.is_none() && app.job.is_none());
        app.finish(Ok("Done".into()));
        assert!(app.in_call() && app.muted);
        app.voice();
        assert!(!app.in_call());
    }
    #[test]
    fn remote_hang_up_discards_queued_audio_and_late_replies() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.voice();
        app.submit(spoken(1));
        app.queued = Some(spoken(2));
        let (tx, rx) = std::sync::mpsc::channel();
        app.hang_up_check = Some(rx);
        app.remote_hang_up();
        assert!(tx.send(()).is_err());
        assert!(app.job.is_none() && !app.in_call() && app.queued.is_none());
        assert_eq!(app.page, Page::Bar);
    }
    fn present(app: &mut App, request: Approval) {
        let ctx = Context::default();
        setup(&ctx);
        let mut request = Some(request);
        let _ = ctx.run(RawInput::default(), |ctx| {
            app.show_approval(ctx, request.take().unwrap());
        });
    }

    #[test]
    fn the_bar_is_ready_while_reading_the_result_or_an_error() {
        for result in [Ok("**Done**".to_owned()), Err("Interrupted")] {
            let mut app = App::initialize(None, Page::Bar, None, None);
            app.submit(Command::Text("test".into(), Default::default()));
            app.finish(result);
            app.caption.advance(Instant::now(), true);
            assert!(!app.caption.visible().is_empty());
            assert_eq!(app.page, Page::Bar);
            assert_eq!(app.dimensions(), size(Page::Bar));
            app.voice();
            assert!(app.simulated);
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
        app.queued = Some(spoken(1));
        app.lookahead = Some(next);
        app.planning = Some(7);
        app.invalidate_lookahead();
        assert!(app.lookahead.is_none() && app.planning.is_none());
        assert_eq!(app.queued, Some(spoken(1)));
    }
    #[test]
    fn a_follow_up_waits_for_success_and_is_discarded_on_stop_or_failure() {
        for mode in 0..3 {
            let mut app = App::initialize(None, Page::Bar, None, None);
            app.submit(Command::Text("first".into(), Default::default()));
            app.queue_followup(spoken(1), None).unwrap();
            assert!(app.queued.is_some());
            let Ok(Event::Approval(a)) = app.job.as_ref().unwrap().events.recv() else {
                panic!()
            };
            assert_eq!(a.label, "first");
            match mode {
                0 => app.cancel(),
                1 => app.finish(Err("test")),
                _ => app.finish(Ok("done".into())),
            };
            assert!(app.queued.is_none());
            assert_eq!(app.job.is_some(), mode == 2);
            assert_ne!(app.page, Page::Confirm);
        }
    }

    #[test]
    fn the_bar_starts_at_the_top_center_and_respects_a_manual_move() {
        let ctx = Context::default();
        let mut app = App::initialize(None, Page::Bar, None, None);
        let screen = vec2(1920., 1080.);
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .monitor_size = Some(screen);

        let initial = ctx.run(input.clone(), |ctx| app.layout(ctx, 0.));
        let commands = &initial.viewport_output[&ViewportId::ROOT].commands;
        let expected = pos2((screen.x - size(Page::Bar).x) / 2., 32.);
        assert!(
            commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::OuterPosition(pos) if *pos == expected))
        );
        assert!(
            commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop)))
        );

        let moved = pos2(200., 150.);
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .outer_rect = Some(Rect::from_min_size(moved, size(Page::Bar)));
        let next = ctx.run(input, |ctx| app.layout(ctx, 0.));
        assert_eq!(app.bar_pos, Some(moved));
        assert!(
            !next.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::OuterPosition(_)))
        );
    }

    #[test]
    fn panels_dodge_the_target_without_changing_the_anchor() {
        let screen = vec2(1512., 982.);
        let anchor = pos2(756., 32.);
        for size in [size(Page::Bar), vec2(176., 60.)] {
            let usual = place_panel(screen, size, anchor, None);
            assert_eq!(usual.y, 32.);
            for point in [pos2(756., 60.), pos2(850., 100.), pos2(345., 840.)] {
                let origin = place_panel(screen, size, anchor, Some(point));
                assert!(!Rect::from_min_size(origin, size).expand(4.).contains(point));
                assert!(
                    origin.x >= 0.
                        && origin.y >= 0.
                        && origin.x + size.x <= screen.x
                        && origin.y + size.y <= screen.y
                );
            }
            assert_eq!(place_panel(screen, size, anchor, None), usual);
        }
    }

    #[test]
    fn conversation_requires_credentials_but_no_desktop_permissions() {
        assert_eq!(
            Readiness::check(false, None).on_launch(Page::Bar),
            Page::Keys
        );
        assert_eq!(Readiness::check(true, None), Readiness::Ready);
    }

    #[test]
    fn saved_key_opens_the_bar_even_with_missing_system_access() {
        for access in [(false, false), (false, true), (true, false)] {
            let state = Readiness::check(true, Some(access));
            assert_eq!(state.on_launch(Page::Bar), Page::Bar);
            assert_eq!(state, Readiness::MissingAccess);
        }
        assert_eq!(Readiness::check(true, Some((true, true))), Readiness::Ready);
    }

    #[test]
    fn unreadable_settings_block_sending_and_every_page_that_would_save_defaults() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.damaged = Some(Damaged {
            files: vec!["preferences.json"],
            connections: false,
        });
        assert!(!app.available());
        assert_eq!(app.page, Page::Repair);
        app.navigate(Page::Bar);
        app.voice();
        assert!(app.page == Page::Repair && !app.in_call() && app.job.is_none());
        for page in [
            Page::Settings,
            Page::Personalize,
            Page::Keys,
            Page::Model,
            Page::Compatible,
            Page::Edit(Provider::OpenAI),
            Page::Voice,
            Page::Usage,
        ] {
            app.navigate(page);
            assert_eq!(app.page, Page::Repair);
            assert_eq!(app.readiness().on_launch(page), Page::Repair);
        }
        assert_eq!(app.readiness().on_launch(Page::Bar), Page::Repair);
        assert_eq!(app.readiness().on_launch(Page::About), Page::About);
        app.damaged = None;
        app.navigate(Page::Settings);
        assert_eq!(app.page, Page::Settings);
    }

    #[test]
    fn a_locked_keychain_is_reported_instead_of_a_missing_key() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let missing = app.credential_problem();
        app.key_error = Some(crate::config::VAULT_ERROR);
        assert!(!app.configured());
        assert_eq!(app.credential_problem(), crate::config::VAULT_ERROR);
        app.navigate(Page::Keys);
        assert_eq!(app.notice, app.key_error);
        app.navigate(Page::Settings);
        assert!(app.notice.is_none());
        app.account = Err("Unavailable");
        assert_eq!(app.credential_problem(), "Unavailable");
        app.account = Ok(None);
        app.key_error = None;
        assert_eq!(app.credential_problem(), missing);
    }

    #[test]
    fn first_run_and_explicit_views_keep_their_own_routes() {
        for access in [(false, false), (true, true)] {
            assert_eq!(
                Readiness::check(false, Some(access)).on_launch(Page::Bar),
                Page::Keys
            );
            for page in [Page::Settings, Page::About] {
                for key in [false, true] {
                    assert_eq!(Readiness::check(key, Some(access)).on_launch(page), page);
                }
            }
        }
    }
}
