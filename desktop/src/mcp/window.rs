//! The process that an agent starts has no window. It sends each command to the
//! OSKV that is open, and opens one if there is none. That one is a separate
//! process: the person can quit it without cutting the agent off, and it can
//! outlive the agent.
use super::{
    CODE,
    local::{self, Answer},
};
use crate::{
    cause::logged,
    config::{ALREADY_OPEN, Profile, Result},
};
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc::{Receiver, TryRecvError, channel},
    time::{Duration, Instant},
};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
    time::sleep,
};

/// The argument of the window that opens for an agent. Its stdin stays open for
/// as long as the agent is there.
pub const WINDOW: &str = "mcp-window";

const SILENT: &str =
    "OSKV is open but does not answer. Ask the user to restart it, then try again.";
const UNOPENED: &str = "OSKV did not open. Ask the user to open it, then try again.";
const PAUSE: Duration = Duration::from_millis(100);
// OSKV takes its profile a moment before it listens.
const ANSWER: Duration = Duration::from_secs(3);
// A busy computer can take long to show a window.
const OPENING: Duration = Duration::from_secs(30);

/// Where the commands of the agent go.
pub(super) struct Desk {
    /// The folder of the profile.
    dir: PathBuf,
    code: String,
    open: Box<dyn Fn() -> io::Result<Child> + Send + Sync>,
    /// The OSKV that this process opened last. Dropping it closes its stdin.
    window: Mutex<Option<Child>>,
}

impl Desk {
    pub(super) fn new(
        dir: PathBuf,
        code: String,
        open: impl Fn() -> io::Result<Child> + Send + Sync + 'static,
    ) -> Self {
        Self {
            dir,
            code,
            open: Box::new(open),
            window: Mutex::default(),
        }
    }

    /// Let OSKV run this command. Dropping the future cancels it.
    pub(super) async fn run(&self, command: String) -> Answer {
        match self.reach().await {
            Ok(stream) => local::ask(stream, self.code.clone(), command).await,
            Err(reason) => Answer {
                outcome: Err(reason.into()),
                journal: Some(vec![]),
            },
        }
    }

    async fn reach(&self) -> Result<local::Stream> {
        let path = self.dir.join(local::FILE);
        // Kept during the wait, so that two commands do not open two windows.
        let mut window = self.window.lock().await;
        let start = Instant::now();
        let mut opened = false;
        loop {
            let error = match local::connect(&path).await {
                Ok(stream) => return Ok(stream),
                Err(error) => error,
            };
            let window = &mut *window;
            let ours = window
                .as_mut()
                .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
            let limit = if ours || opened { OPENING } else { ANSWER };
            if !ours && closed(&self.dir)? {
                if opened {
                    return Err(UNOPENED);
                }
                *window = Some((self.open)().map_err(logged("mcp · open", UNOPENED))?);
                opened = true;
            } else if start.elapsed() >= limit {
                return Err(logged("mcp · connect", SILENT)(error));
            }
            sleep(PAUSE).await;
        }
    }
}

/// No OSKV holds this profile.
fn closed(dir: &Path) -> Result<bool> {
    match Profile::open_in(dir.to_owned()) {
        Ok(_) => Ok(true),
        Err(ALREADY_OPEN) => Ok(false),
        Err(reason) => Err(reason),
    }
}

/// Open the window of this executable, in the background.
pub(super) fn open(exe: &Path) -> io::Result<Child> {
    let mut command = Command::new(exe);
    command
        .arg(WINDOW)
        .env_remove(CODE)
        .stdin(Stdio::piped())
        // The agent reads the protocol on this one.
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // A signal to the agent's processes must not stop what the person does.
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    let mut window = command.spawn()?;
    // An agent can wait until its stderr is closed, so the window never holds
    // it. Its messages pass through this process.
    if let Some(mut messages) = window.stderr.take() {
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut messages, &mut tokio::io::stderr()).await;
        });
    }
    Ok(window)
}

/// The agent that opened this window, seen from the window.
pub struct Opener(Receiver<()>);

impl Opener {
    /// Its process holds the other end of stdin.
    pub fn watch() -> Self {
        let (here, opener) = channel();
        std::thread::spawn(move || {
            let _ = io::copy(&mut io::stdin(), &mut io::sink());
            drop(here);
        });
        Self(opener)
    }

    pub fn left(&self) -> bool {
        self.0.try_recv() == Err(TryRecvError::Disconnected)
    }

    #[cfg(test)]
    pub fn test() -> (std::sync::mpsc::Sender<()>, Self) {
        let (here, opener) = channel();
        (here, Self(opener))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::Inbox;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    /// A desk that counts the windows it opens. Each one is a program that
    /// lasts until its stdin closes, which is at once if it does not `stay`.
    fn desk(dir: &Path, stay: bool) -> (Arc<Desk>, Arc<AtomicUsize>) {
        let opened = Arc::new(AtomicUsize::new(0));
        let count = opened.clone();
        let open = move || {
            count.fetch_add(1, Ordering::Relaxed);
            let stdin = if stay { Stdio::piped() } else { Stdio::null() };
            Command::new("sort")
                .stdin(stdin)
                .stdout(Stdio::null())
                .spawn()
        };
        let desk = Desk::new(dir.to_owned(), "right".into(), open);
        (Arc::new(desk), opened)
    }

    async fn until(mut check: impl FnMut() -> bool) {
        let checks = async {
            while !check() {
                sleep(Duration::from_millis(5)).await;
            }
        };
        let done = tokio::time::timeout(Duration::from_secs(10), checks).await;
        assert!(done.is_ok(), "still waiting");
    }

    fn send(desk: &Arc<Desk>, command: &str) -> tokio::task::JoinHandle<Answer> {
        let (desk, command) = (desk.clone(), command.to_owned());
        tokio::spawn(async move { desk.run(command).await })
    }

    /// What the window does once it is open.
    async fn answer(inbox: &mut Inbox, commands: usize) {
        for _ in 0..commands {
            let mut call = None;
            until(|| {
                call = inbox.poll();
                call.is_some()
            })
            .await;
            let call = call.unwrap();
            let reply = format!("{} is done.", call.command);
            call.finish(Ok(reply));
        }
    }

    #[test]
    fn a_closed_oskv_opens_once_and_again_after_the_person_quits_it() {
        crate::runtime().block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let (desk, opened) = desk(dir.path(), true);
            for windows in 1..=2 {
                let commands = [send(&desk, "One"), send(&desk, "Two")];
                until(|| opened.load(Ordering::Relaxed) == windows).await;
                let profile = Profile::open_in(dir.path().to_owned()).unwrap();
                let mut inbox = Inbox::test_listen(&profile.path(local::FILE));
                answer(&mut inbox, 2).await;
                for (command, name) in commands.into_iter().zip(["One", "Two"]) {
                    let outcome = command.await.unwrap().outcome;
                    assert_eq!(outcome, Ok(format!("{name} is done.")));
                }
                assert_eq!(opened.load(Ordering::Relaxed), windows);
                // The person quits. The server stays, with its agent.
                drop((inbox, profile));
                while local::connect(&dir.path().join(local::FILE)).await.is_ok() {
                    sleep(Duration::from_millis(5)).await;
                }
                let mut window = desk.window.lock().await;
                let window = window.as_mut().unwrap();
                drop(window.stdin.take());
                window.wait().await.unwrap();
            }
        });
    }

    #[test]
    fn an_oskv_that_does_not_open_or_answer_is_reported_with_no_gesture() {
        crate::runtime().block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let (desk, opened) = desk(dir.path(), false);
            let failed = desk.run("Wait".into()).await;
            assert_eq!(failed.outcome, Err(UNOPENED.into()));
            assert_eq!(failed.journal, Some(vec![]));
            assert_eq!(opened.load(Ordering::Relaxed), 1);

            // Another OSKV has the profile: a second window could not have it.
            let _profile = Profile::open_in(dir.path().to_owned()).unwrap();
            let silent = desk.run("Wait".into()).await;
            assert_eq!(silent.outcome, Err(SILENT.into()));
            assert_eq!(opened.load(Ordering::Relaxed), 1);
        });
    }

    #[test]
    fn the_window_learns_that_its_agent_left() {
        let (here, opener) = Opener::test();
        assert!(!opener.left());
        drop(here);
        assert!(opener.left());
    }
}
