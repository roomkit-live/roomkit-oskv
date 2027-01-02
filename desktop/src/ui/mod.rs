mod agent;
mod approval;
mod bar;
#[cfg(all(test, target_os = "linux"))]
mod bench;
mod call;
mod display;
mod focus;
mod gestures;
mod overlay;
mod permissions;
mod personalize;
mod phone;
mod readiness;
mod repair;
mod settings;
mod theme;
mod turn;
mod window;
use super::{
    action::Action,
    caption::Caption,
    config::{Damaged, Preferences, Profile, Provider, Result, Secret},
    delivery::{Delivery, InputReceipt, Origin, Request, Step, Surroundings},
    dialogue::Dialogue,
    dictation::Prepared,
    i18n::tr,
    planner::Command,
    platform::{self, Binding},
    session::{Approval, Event, Job, Outcome},
    voice::Mic,
};
use call::Call;
use display::Display;
use eframe::egui::*;
use global_hotkey::{
    GlobalHotKeyEvent, HotKeyState,
    hotkey::{Code, HotKey},
};
use readiness::{Credentials, Readiness};
use std::{
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};
use theme::*;
use turn::Turn;
use window::PAD;
pub use window::size;

#[derive(Debug, PartialEq, Clone, Copy, Eq, Hash)]
pub enum Page {
    Bar,
    Permissions,
    Repair,
    Settings,
    Keys,
    OpenAI,
    Voice,
    Usage,
    Model,
    Connection,
    WhatsApp,
    Experimental,
    Personalize,
    About,
    Edit(Provider),
    Feedback,
    Confirm,
}

// How often the window is painted, and with it how often the work goes on.
const LIVE: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_millis(85);

fn intervening(ctx: &Context) -> bool {
    ctx.input(|i| i.pointer.any_down() || i.pointer.any_released())
}

pub struct App {
    profile: Option<Profile>,
    page: Page,
    settings: settings::State,
    speech_setup: settings::VoiceSetup,
    previous_size: Vec2,
    asked_for_ui: bool,
    previous_target: Option<Pos2>,
    bar_pos: Option<Pos2>,
    /// The screen that OSKV worked on when it last placed the bar for it.
    followed: Option<Rect>,
    text: String,
    secret: Secret,
    feedback: String,
    copied: bool,
    review: bool,
    recording: crate::telemetry::Recording,
    ledger: Option<crate::usage::Ledger>,
    credentials: Credentials,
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
    call: Call,
    // The listening that an agent interrupted. It comes back after the command.
    held: Option<Call>,
    // The exchanges typed while the microphone was closed.
    typed: Dialogue,
    phone: Option<phone::Phone>,
    turn: Turn,
    /// The agent that opened this window, until the person uses it.
    opener: Option<crate::mcp::Opener>,
    /// The commands of agents, while the option is on.
    agents: Option<crate::mcp::Inbox>,
    video: Option<crate::frames::LiveScreen>,
    cursor: Option<overlay::Cursor>,
    /// The native window, where the person can be on a desktop without it.
    own: Option<platform::OwnWindow>,
    /// The person cannot see the window.
    hidden: bool,
    caption: Caption,
    /// The planner of a benchmark run. Tests only: the app never builds one.
    #[cfg(all(test, target_os = "linux"))]
    bench_session: Option<std::sync::Arc<crate::providers::Session>>,
}
impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        profile: Option<Profile>,
        page: Page,
        front: Option<i32>,
        opener: Option<crate::mcp::Opener>,
    ) -> Self {
        setup(&cc.egui_ctx);
        let mut app = Self::initialize(profile, page, front, None);
        app.opener = opener;
        app.cursor = overlay::Cursor::new(cc);
        app.own = platform::OwnWindow::of(cc);
        platform::register(cc, app.page == Page::Bar);
        if !app.demo() {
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
        let phone = profile
            .as_ref()
            .map(|profile| phone::Phone::new(profile.path("whatsapp")));
        let mut app = Self {
            profile,
            page,
            settings: settings::State::default(),
            speech_setup: Default::default(),
            previous_size: Vec2::ZERO,
            asked_for_ui: false,
            previous_target: None,
            bar_pos: None,
            followed: None,
            text: String::new(),
            secret: Secret::default(),
            feedback: String::new(),
            copied: false,
            review,
            recording: Default::default(),
            ledger: None,
            credentials: Credentials::default(),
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
            call: Call::default(),
            held: None,
            typed: Dialogue::default(),
            phone,
            turn: Turn::default(),
            opener: None,
            agents: None,
            video: None,
            cursor: None,
            own: None,
            hidden: false,
            caption: Caption::default(),
            #[cfg(all(test, target_os = "linux"))]
            bench_session: None,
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
            if app.page == Page::Keys && app.preferences.connections.active.is_some() {
                app.refresh_openai();
            }
        }
        app
    }
    // What depends on the saved settings: the screen, the provider, WhatsApp,
    // agents and timings.
    fn start_services(&mut self) {
        platform::follow_window(self.preferences.follow_window);
        self.reload();
        self.connect_phone();
        match self.listen_to_agents(self.preferences.mcp) {
            Ok(agents) => self.agents = agents,
            Err(error) => self.notice = Some(error),
        }
        match crate::telemetry::Recording::open(self.preferences.telemetry, self.telemetry_config())
        {
            Ok(recording) => self.recording = recording,
            Err(error) => self.notice = Some(error),
        }
    }
    fn telemetry_config(&self) -> crate::telemetry::Config {
        crate::telemetry::Config {
            review: self.review,
            finish: self.preferences.finish,
            plan: self.preferences.plan,
            quick_voice: self.preferences.quick_voice,
            memo: self.preferences.memo,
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
    fn navigate(&mut self, page: Page) {
        let page = page.unless_damaged(self.damaged.is_some());
        if page != Page::Bar {
            self.caption.clear();
        }
        if self.page != page {
            if let Some(task) = &mut self.credentials.account_task {
                task.cancel_login();
            }
            if matches!(page, Page::Voice | Page::Keys) && !self.demo() {
                self.speech_setup.refresh();
            }
            if page == Page::Keys && !self.demo() && self.credentials.account_task.is_none() {
                self.refresh_openai();
            }
            if let Some(phone) = &mut self.phone {
                phone.link.cancel_pairing();
            }
            self.settings = settings::State::default();
        }
        self.recording_shortcut = false;
        self.draft = if matches!(page, Page::Personalize | Page::Model) {
            self.preferences.clone()
        } else {
            Preferences::default()
        };
        self.notice = match page {
            Page::Keys => self.key_error(),
            Page::OpenAI => self.credentials.openai_key.err(),
            _ => None,
        };
        self.secret = Secret::default();
        self.remove = false;
        self.copied = false;
        self.page = page;
    }

    fn poll_shortcuts(&mut self) {
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if let Some(prompt) = self.turn.approval.as_mut() {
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
        self.poll_access(ctx);
        let front = platform::front();
        self.target = front.or(self.target);
        self.recover_focus(ctx, front);
        self.poll_shortcuts();
        self.poll_agent(ctx);
        if self.turn.planning.is_some() && self.turn.planning != platform::front() {
            self.invalidate_lookahead();
        }
        self.typed.expire(Instant::now());
        self.poll_phone();
        self.resume_call();
        self.poll_mic(ctx);
        if let Some(job) = &self.turn.job {
            job.hear(self.speaking(), self.redirecting(), self.words());
        }
        if self.turn.job.is_none() && !self.speaking() && self.call.phone.is_none() {
            self.video = None;
        }
        if self.asked_to_hang_up() {
            self.remote_hang_up();
        } else if self.turn.approval.is_some() {
            self.poll_approval(ctx, front);
        } else if let Some(delivery) = self.turn.pending.take() {
            self.deliver(ctx, delivery);
        } else {
            self.poll_job(ctx);
        }
    }

    // The application that had the keyboard can quit during a task. Ask for the
    // desktop, or nothing can be captured or typed any more.
    fn recover_focus(&mut self, ctx: &Context, front: Option<i32>) {
        let missing = front.is_none()
            && self.controls_desktop()
            && self.page == Page::Bar
            && self.text.is_empty()
            && (self.turn.job.is_some() || self.speaking())
            && !intervening(ctx);
        if let Some(previous) = self.recovery.poll(
            self.target.filter(|_| missing),
            Instant::now(),
            platform::application_exited,
        ) {
            let requested = platform::restore_desktop();
            timing!("OSKV focus · previous={previous} exited=true desktop_requested={requested}");
        }
    }

    fn escape(&mut self) {
        match self.page {
            Page::Personalize if self.recording_shortcut => {
                self.recording_shortcut = false;
                self.notice = None;
            }
            _ if !self.settings.filter.is_empty() => {
                self.settings.filter.clear();
                self.settings.reveal_model = true;
            }
            _ if !self.settings.query.is_empty() => self.settings.query.clear(),
            Page::OpenAI | Page::Edit(_) | Page::Model | Page::Connection => {
                self.navigate(Page::Keys)
            }
            Page::Personalize => self.navigate(Page::Settings),
            Page::About if self.settings.license_open => self.settings.license_open = false,
            Page::Feedback => self.navigate(Page::About),
            Page::Bar if self.turn.job.is_none() && !self.in_call() => {
                self.caption.clear();
                self.text.clear()
            }
            _ => self.cancel(),
        }
    }

    fn show_page(&mut self, ui: &mut Ui, bubble: Option<overlay::Inline>, time: Option<f32>) {
        let reply_height = bubble.as_ref().map_or(0., |b| b.height());
        let bounds = Rect::from_min_size(
            pos2(PAD, PAD),
            self.previous_size - vec2(0., reply_height) - Vec2::splat(2. * PAD),
        );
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
            // This surface sits behind buttons. A drag-only sense starts
            // on mouse-down and can take the release away from the button.
            let grab = inner.interact(drag, Id::unique("move"), Sense::click_and_drag());
            if grab.dragged_by(PointerButton::Primary) && self.turn.job.is_none() {
                self.drag_window(&grab);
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
    }
}
impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.; 4]
    }
    // eframe calls only this one while OSKV is minimized or other windows cover
    // it. A command, a call, an agent and the voice shortcut still need `ui`, so
    // ask for it once after each of these passes.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.cancel();
        } else if ctx.input(|i| i.viewport().visible()) == Some(false) {
            if !std::mem::replace(&mut self.asked_for_ui, true) {
                ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            }
            ctx.request_repaint_after(IDLE);
        }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.asked_for_ui = false;
        if ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let editing = matches!(self.page, Page::Edit(_) | Page::Connection);
        if self.page != Page::Confirm && ctx.input(|i| i.key_pressed(Key::Escape) && i.focused) {
            self.escape();
        }
        self.follow();
        self.tick(ctx);
        platform::voice_panel(self.voice_panel(ctx));
        let reduced = platform::reduce_motion();
        self.caption.advance(Instant::now(), reduced);
        let bubble = self.update_overlay(ctx, reduced);
        let reply_height = bubble.as_ref().map_or(0., |b| b.height());
        self.layout(ctx, reply_height);
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            let time = (!reduced).then(|| ui.input(|i| i.time) as f32);
            self.show_page(ui, bubble, time);
        });
        if editing && !matches!(self.page, Page::Edit(_) | Page::Connection) {
            ctx.data_mut(|d| d.remove::<text_edit::TextEditState>(Id::unique("secret")));
        }
        let live = self.turn.job.is_some()
            || self.call.mic.is_some()
            || self.call.simulated
            || self.caption.revealing()
            || (self.cursor.is_some() && !self.caption.visible().is_empty());
        ctx.request_repaint_after(if live { LIVE } else { IDLE });
        if self.dimensions() + vec2(0., reply_height) != self.previous_size {
            ctx.request_repaint();
        }
    }
}

/// Let the desktop test run the event loop without a window.
#[cfg(all(test, target_os = "linux"))]
impl App {
    pub(crate) fn test_call(call: crate::dictation::Conversation) -> Self {
        let mut app = Self::initialize(None, Page::Bar, None, None);
        app.profile = Some(Profile::open().unwrap());
        app.review = false;
        app.call.mic = Some(Mic::test_input().0);
        app.call.dictation = Some(call);
        app
    }

    pub(crate) fn test_tick(&mut self, ctx: &Context, bar: Rect) {
        let mut input = RawInput::default();
        let window = input.viewports.entry(input.viewport_id).or_default();
        window.outer_rect = Some(bar);
        let _ = run_frame(ctx, input, |ui| self.tick(ui));
    }

    pub(crate) fn test_state(&self) -> (&[crate::planner::Note], &str) {
        let receipts = self
            .call
            .dictation
            .as_ref()
            .map(|call| call.test_receipts());
        (receipts.unwrap_or_default(), self.caption.visible())
    }
}

/// Run one frame by hand. No window paints it, so forget its textures: egui
/// panics when they are dropped instead.
#[cfg(test)]
fn run_frame(ctx: &Context, input: RawInput, run: impl FnMut(&mut Ui)) -> FullOutput {
    let mut output = ctx.run_ui(input, run);
    output.textures_delta.clear();
    output
}

#[cfg(test)]
mod tests;
