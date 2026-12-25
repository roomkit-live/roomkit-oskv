//! The WhatsApp account linked to this computer.
//!
//! RoomKit Providers owns the protocol, the device keys and the media. This
//! module decides which session has to run, one at a time since the session
//! holds a lock on the device, and names its failures for the user.
mod camera;
mod line;
mod picture;

#[cfg(test)]
pub use line::TestPeer;
pub use line::{Line, Phase, View};

use crate::{
    cause::{logged, note},
    config::Result,
};
use roomkit_providers_whatsapp_personal::{ButtonAction, PendingText, Session, TextOptions};
use std::{
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const DEVICE: &str = "OSKV";
const RETRY: Duration = Duration::from_secs(30);
const ERROR: &str = "WhatsApp unavailable. Check your connection and try again.";
const EXPIRED: &str = "The code expired. Link the account again.";
// Where the provider keeps the keys.
const KEYS: &str = "device.db";

/// What the session on the device is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Purpose {
    Off,
    Pair,
    Serve(String),
    Unlink(String),
    /// Drop the keys of this computer without a word to WhatsApp.
    Forget(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Linked(String),
    /// The account no longer knows this computer, here or on the phone.
    Unlinked,
    /// WhatsApp did not confirm the removal, so the account stays.
    StillLinked,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Off,
    Connecting,
    /// The payload of a pairing code. Whoever scans it links their account.
    Code(String),
    Ready,
    Failed(&'static str),
}

pub struct Offer {
    ticket: u64,
    pub caller: String,
    pub video: bool,
}

#[cfg(test)]
impl Offer {
    pub fn test(caller: &str, video: bool) -> Self {
        Self {
            ticket: 0,
            caller: caller.into(),
            video,
        }
    }
}

pub struct Link {
    dir: PathBuf,
    want: Purpose,
    running: Option<(Purpose, Session)>,
    // Set once the phone has scanned the code, while the keys are saved.
    paired: Option<String>,
    failure: Option<&'static str>,
    retry: Option<Instant>,
}

impl Link {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            want: Purpose::Off,
            running: None,
            paired: None,
            failure: None,
            retry: None,
        }
    }

    fn set(&mut self, want: Purpose) {
        if self.want != want {
            self.want = want;
            self.failure = None;
            self.retry = None;
        }
    }

    /// Stay online with this account, or go offline. A code that was just
    /// scanned completes first, or its account would be linked and unknown.
    pub fn serve(&mut self, account: Option<String>) {
        if self.paired.is_none() {
            self.set(account.map_or(Purpose::Off, Purpose::Serve));
        }
    }

    pub fn pair(&mut self) {
        self.set(Purpose::Pair);
    }

    pub fn unlink(&mut self, account: String) {
        self.set(Purpose::Unlink(account));
    }

    fn pairing(&self) -> bool {
        self.want == Purpose::Pair
    }

    /// Forget the code on screen. Once it is scanned, the link completes.
    pub fn cancel_pairing(&mut self) {
        if self.pairing() && self.paired.is_none() {
            self.set(Purpose::Off);
        }
    }

    /// For an account that WhatsApp cannot unlink, or that the phone already did.
    pub fn forget(&mut self, account: String) {
        self.set(Purpose::Forget(account));
    }

    pub fn unlinking(&self) -> bool {
        matches!(self.want, Purpose::Unlink(_) | Purpose::Forget(_))
    }

    /// Whether only the user can start another attempt.
    pub fn stopped(&self) -> bool {
        self.want == Purpose::Off && self.failure.is_some()
    }

    /// The session that already matches what is wanted.
    fn current(&self) -> Option<&Session> {
        self.running
            .as_ref()
            .filter(|(purpose, _)| *purpose == self.want)
            .map(|(_, session)| session)
    }

    fn online(&self) -> Option<&Session> {
        self.current()
            .filter(|s| matches!(self.want, Purpose::Serve(_)) && s.state() == "ready")
    }

    pub fn status(&self) -> Status {
        if let Some(failure) = self.failure {
            return Status::Failed(failure);
        }
        if self.want == Purpose::Off {
            return Status::Off;
        }
        match self.current() {
            Some(_) if self.online().is_some() => Status::Ready,
            Some(session) if self.pairing() => {
                session.qr().map_or(Status::Connecting, Status::Code)
            }
            _ => Status::Connecting,
        }
    }

    /// Move one step toward the wanted session. Never waits.
    pub fn poll(&mut self) -> Option<Event> {
        let Some((purpose, session)) = &self.running else {
            return self.start();
        };
        if *purpose != self.want {
            session.close();
        } else if self.pairing() && self.paired.is_none() && session.state() == "ready" {
            // The keys are only safe on disk once the session has finished.
            self.paired = session.account();
            session.close();
        }
        if !session.finished() {
            return None;
        }
        let (purpose, session) = self.running.take()?;
        let paired = self.paired.take();
        if purpose != self.want {
            return None;
        }
        self.finished(session.state(), session.failure(), paired)
    }

    fn start(&mut self) -> Option<Event> {
        if self.want == Purpose::Off || self.retry.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        if matches!(self.want, Purpose::Forget(_)) && !self.dir.join(KEYS).exists() {
            self.want = Purpose::Off;
            return Some(Event::Unlinked);
        }
        match open(&self.dir, &self.want) {
            Ok(session) => {
                self.running = Some((self.want.clone(), session));
                self.failure = None;
                self.retry = None;
                None
            }
            Err(reason) => self.fail(reason),
        }
    }

    /// Only a lost connection is worth another attempt without the user.
    fn fail(&mut self, reason: &'static str) -> Option<Event> {
        match self.want {
            Purpose::Serve(_) => {
                self.failure = Some(reason);
                self.retry = Some(Instant::now() + RETRY);
            }
            Purpose::Unlink(_) | Purpose::Forget(_) => {
                self.want = Purpose::Off;
                return Some(Event::StillLinked);
            }
            Purpose::Off | Purpose::Pair => self.stop(reason),
        }
        None
    }

    fn stop(&mut self, reason: &'static str) {
        self.want = Purpose::Off;
        self.failure = Some(reason);
    }

    fn finished(
        &mut self,
        state: &'static str,
        failure: Option<&'static str>,
        paired: Option<String>,
    ) -> Option<Event> {
        let code = failure.unwrap_or(state);
        match (&self.want, code) {
            (Purpose::Pair, "closed") if paired.is_some() => {
                self.want = Purpose::Off;
                return paired.map(Event::Linked);
            }
            (Purpose::Unlink(_) | Purpose::Forget(_), "closed" | "unlinked")
            | (Purpose::Serve(_), "unlinked") => {
                self.want = Purpose::Off;
                return Some(Event::Unlinked);
            }
            _ => note("whatsapp · session", code),
        }
        match (&self.want, refusal(code)) {
            (Purpose::Serve(_), Some(reason)) => {
                self.stop(reason);
                None
            }
            (Purpose::Pair, reason) => self.fail(reason.unwrap_or(EXPIRED)),
            _ => self.fail(ERROR),
        }
    }

    #[cfg(test)]
    pub fn test_refused(&mut self) {
        self.finished("failed", Some("connection_refused"), None);
    }

    /// The next call that rings. The caller must be checked before `answer`.
    pub fn offer(&self) -> Option<Offer> {
        let (ticket, caller, video) = self.online()?.read_av_call().ok()??;
        Some(Offer {
            ticket,
            caller,
            video,
        })
    }

    /// Pick up a video call. The phone sees the screen from then on.
    pub fn answer(&self, offer: &Offer) -> Result<Line> {
        self.online()
            .ok_or(ERROR)?
            .answer_video_call(offer.ticket)
            .map(|line| Line::open(line, None))
            .map_err(logged("whatsapp · answer", ERROR))
    }

    pub fn dial(&self, number: String) -> Result<Line> {
        self.online()
            .ok_or(ERROR)?
            .open_line()
            .map(|line| Line::open(line, Some(number)))
            .map_err(logged("whatsapp · line", ERROR))
    }

    /// Send a message with buttons. Dropping the result cancels it.
    pub fn ask(&self, to: &str, text: String, buttons: [(&str, String); 2]) -> Result<PendingText> {
        let buttons = buttons.map(|(label, data)| (label.to_owned(), ButtonAction::Reply(data)));
        self.online()
            .ok_or(ERROR)?
            .send_card(to, text, buttons.into())
            .map_err(logged("whatsapp · approval", ERROR))
    }

    /// The data of the next button pressed. The provider accepts one press for
    /// each message, from the chat that received it. OSKV reads nothing else:
    /// every other message is dropped here.
    pub fn pressed(&self) -> Option<String> {
        let session = self.online()?;
        while let Ok(Some(message)) = session.read_text() {
            if let Some((_, data)) = message.button_reply {
                return Some(data);
            }
        }
        None
    }
}

impl Drop for Link {
    /// Give WhatsApp a moment to end the call when OSKV quits.
    fn drop(&mut self) {
        let Some((_, session)) = self.running.take() else {
            return;
        };
        session.close();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !session.finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Why WhatsApp would turn down the next attempt too. The client reconnects by
/// itself after everything else. WhatsApp bans unofficial clients, so OSKV must
/// not insist.
fn refusal(code: &str) -> Option<&'static str> {
    match code {
        "locked" => Some("WhatsApp locked this account. Open WhatsApp on the phone."),
        "replaced" => Some("Another program uses this WhatsApp link. Close it, then try again."),
        "connection_refused" => {
            Some("WhatsApp refused this connection. Update OSKV, then try again.")
        }
        _ => None,
    }
}

fn open(dir: &Path, purpose: &Purpose) -> Result<Session> {
    private(dir).map_err(logged("whatsapp · folder", "Cannot save preferences."))?;
    let session = match purpose {
        Purpose::Off => return Err(ERROR),
        Purpose::Pair => Session::open(dir, None, DEVICE, None),
        Purpose::Serve(account) => Session::open(
            dir,
            Some(account.clone()),
            DEVICE,
            Some(TextOptions {
                live_only: true,
                ..Default::default()
            }),
        ),
        Purpose::Unlink(account) => Session::unlink(dir, account.clone(), DEVICE, false),
        Purpose::Forget(account) => Session::unlink(dir, account.clone(), DEVICE, true),
    };
    session.map_err(logged("whatsapp · session", ERROR))
}

// The folder holds the keys of the linked device.
fn private(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(want: Purpose) -> Link {
        let mut link = Link::new(PathBuf::new());
        link.want = want;
        link
    }

    #[test]
    fn a_scanned_code_completes_even_if_whatsapp_is_turned_off_meanwhile() {
        let mut link = link(Purpose::Pair);
        link.paired = Some("14185550100".into());
        link.serve(None);
        link.cancel_pairing();
        assert_eq!(link.want, Purpose::Pair);
        link.paired = None;
        link.serve(None);
        assert_eq!(link.want, Purpose::Off);
    }

    #[test]
    fn a_link_is_reported_only_after_its_keys_are_saved() {
        let mut pairing = link(Purpose::Pair);
        let event = pairing.finished("closed", None, Some("14185550123".into()));
        assert_eq!(event, Some(Event::Linked("14185550123".into())));
        assert_eq!(pairing.status(), Status::Off);

        // The code was never scanned, or the keys could not be written.
        for (state, paired) in [("closed", None), ("failed", Some("14185550123".into()))] {
            let mut pairing = link(Purpose::Pair);
            assert_eq!(pairing.finished(state, None, paired), None);
            assert!(!pairing.pairing());
            assert!(matches!(pairing.status(), Status::Failed(_)));
        }
    }

    #[test]
    fn a_lost_connection_retries_but_a_revoked_device_does_not() {
        let serve = || link(Purpose::Serve("14185550123".into()));
        let mut lost = serve();
        assert_eq!(lost.finished("failed", Some("session_lost"), None), None);
        assert_eq!(lost.status(), Status::Failed(ERROR));
        assert!(lost.retry.is_some());
        lost.poll();
        assert!(lost.running.is_none(), "waits before the next attempt");

        let mut revoked = serve();
        let event = revoked.finished("unlinked", Some("unlinked"), None);
        assert_eq!(event, Some(Event::Unlinked));
    }

    #[test]
    fn a_refused_login_waits_for_the_user() {
        let account = || Some("14185550123".to_owned());
        for (state, code) in [
            ("locked", "locked"),
            ("replaced", "replaced"),
            ("failed", "connection_refused"),
        ] {
            let mut refused = link(Purpose::Off);
            refused.serve(account());
            assert!(!refused.stopped());
            assert_eq!(refused.finished(state, Some(code), None), None);
            assert!(refused.stopped() && refused.retry.is_none());
            assert_eq!(refused.status(), Status::Failed(refusal(code).unwrap()));
            assert_eq!(refused.poll(), None);
            assert!(refused.running.is_none(), "{code} tried again");
            // The user asks again.
            refused.serve(account());
            assert!(!refused.stopped());
            assert_eq!(refused.status(), Status::Connecting);
        }
        // The code did not expire: no other one would work either.
        let mut pairing = link(Purpose::Pair);
        assert_eq!(
            pairing.finished("failed", Some("connection_refused"), None),
            None
        );
        let refused = refusal("connection_refused").unwrap();
        assert_eq!(pairing.status(), Status::Failed(refused));
    }

    #[test]
    fn a_failed_removal_keeps_the_account_and_frees_the_link() {
        let account = || "14185550123".to_owned();
        for purpose in [Purpose::Unlink(account()), Purpose::Forget(account())] {
            let mut removal = link(purpose.clone());
            let event = removal.finished("failed", Some("connection_failed"), None);
            assert_eq!(event, Some(Event::StillLinked));
            assert!(!removal.unlinking() && !removal.stopped());
            // The phone removed this computer first, or WhatsApp just did.
            for state in ["closed", "unlinked"] {
                let mut removal = link(purpose.clone());
                let event = removal.finished(state, None, None);
                assert_eq!(event, Some(Event::Unlinked));
            }
        }
        // Without keys, WhatsApp cannot be asked.
        let root = tempfile::tempdir().unwrap();
        let mut removal = Link::new(root.path().join("whatsapp"));
        removal.unlink(account());
        assert_eq!(removal.poll(), Some(Event::StillLinked));
        removal.forget(account());
        assert_eq!(removal.poll(), Some(Event::Unlinked));
    }

    // The provider resets a real store here, without the network.
    #[test]
    fn an_account_can_be_forgotten_offline() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(KEYS), "").unwrap();
        let mut link = Link::new(root.path().to_owned());
        link.forget("14185550123".into());
        let deadline = Instant::now() + Duration::from_secs(20);
        let event = loop {
            if let Some(event) = link.poll() {
                break event;
            }
            assert!(Instant::now() < deadline, "still forgetting");
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(event, Event::Unlinked);
        assert_eq!(link.status(), Status::Off);
    }

    #[cfg(unix)]
    #[test]
    fn the_keys_are_readable_by_their_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("whatsapp");
        private(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    // Nobody scans the code, so no account is linked.
    #[test]
    #[ignore = "contacts WhatsApp"]
    fn whatsapp_offers_a_code_to_scan() {
        let root = tempfile::tempdir().unwrap();
        let mut link = Link::new(root.path().join("whatsapp"));
        link.pair();
        let deadline = Instant::now() + Duration::from_secs(40);
        while !matches!(link.status(), Status::Code(_)) {
            assert_eq!(link.poll(), None);
            assert!(!matches!(link.status(), Status::Failed(_)));
            assert!(Instant::now() < deadline, "no code");
            thread::sleep(Duration::from_millis(50));
        }
        link.cancel_pairing();
        while link.running.is_some() {
            assert_eq!(link.poll(), None);
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(link.status(), Status::Off);
    }
}
