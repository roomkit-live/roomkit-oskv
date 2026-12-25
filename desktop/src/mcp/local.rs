//! OSKV takes the commands of agents on a local socket that only this user can
//! open: one connection for each, with one line of JSON each way. A closed
//! connection cancels the command.
use super::{Call, Outcome, Pending, STOPPED, accepted};
use crate::{
    cause::{Cause, logged, note},
    config::Result,
};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::mpsc::Sender, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    task::JoinHandle,
    time::{sleep, timeout},
};

/// In the folder of the profile.
pub(super) const FILE: &str = "agents.sock";
const FAILED: &str = "Cannot open the connection for agents. Restart OSKV.";
const UNREADABLE: &str = "OSKV gave an answer that this version cannot read. Ask the user to \
    restart the agent, then look at the screen before you try again.";
// Far above the longest command. The rest of a longer line is not read.
const MOST: u64 = 64 * 1024;
const PAUSE: Duration = Duration::from_millis(100);
const CONNECTION: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize)]
struct Question {
    command: String,
    /// The access code of the agent.
    #[serde(default)]
    code: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Answer {
    pub(super) outcome: Outcome,
    /// None if OSKV quit before it could give the list of its gestures.
    pub(super) journal: Option<Vec<String>>,
}

/// Dropping it closes the socket and the connections.
pub(super) struct Listener(JoinHandle<()>);

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Take the commands that arrive at this path, in the profile that this process
/// holds. `check` tells whether an agent gives the right code.
pub(super) fn listen(
    path: &Path,
    check: impl Fn(&str) -> Result<()> + Clone + Send + Sync + 'static,
    calls: Sender<Call>,
) -> Result<Listener> {
    let _runtime = crate::runtime().enter();
    let mut door = Door::open(path).map_err(logged("mcp · listen", FAILED))?;
    Ok(Listener(tokio::spawn(async move {
        let mut agents = tokio::task::JoinSet::new();
        loop {
            match door.next().await {
                Ok(stream) => {
                    agents.spawn(serve(stream, check.clone(), calls.clone()));
                }
                Err(error) => {
                    note("mcp · accept", error.cause());
                    sleep(PAUSE).await;
                }
            }
            while agents.try_join_next().is_some() {}
        }
    })))
}

async fn serve(
    stream: impl AsyncRead + AsyncWrite,
    check: impl Fn(&str) -> Result<()>,
    calls: Sender<Call>,
) {
    let (read, mut write) = tokio::io::split(stream);
    let mut lines = BufReader::new(read.take(MOST)).lines();
    let Ok(Some(line)) = lines.next_line().await else {
        return;
    };
    let Ok(Question { command, code }) = serde_json::from_str(&line) else {
        return;
    };
    if let Err(reason) = check(&code) {
        let outcome = Err(reason.into());
        let journal = Some(vec![]);
        let _ = send(&mut write, &Answer { outcome, journal }).await;
        return;
    }
    let Some(command) = accepted(&command) else {
        return;
    };
    let (call, Pending { outcome, journal }) = Call::new(command);
    if calls.send(call).is_err() {
        return;
    }
    let outcome = tokio::select! {
        outcome = outcome => outcome.unwrap_or_else(|_| Err(STOPPED.into())),
        // The agent cancelled or left. The window then stops the task.
        _ = lines.next_line() => return,
    };
    let journal = Some(journal.try_iter().collect());
    let _ = send(&mut write, &Answer { outcome, journal }).await;
}

/// Let the OSKV behind this connection run a command. Dropping the future
/// closes the connection.
pub(super) async fn ask(
    stream: impl AsyncRead + AsyncWrite,
    code: String,
    command: String,
) -> Answer {
    let lost = |reason: &str| Answer {
        outcome: Err(reason.into()),
        journal: None,
    };
    let (read, mut write) = tokio::io::split(stream);
    if let Err(error) = send(&mut write, &Question { command, code }).await {
        note("mcp · send", error.cause());
        return lost(STOPPED);
    }
    // OSKV can quit without an answer.
    match BufReader::new(read).lines().next_line().await {
        Ok(Some(line)) => serde_json::from_str(&line).unwrap_or_else(|_| lost(UNREADABLE)),
        _ => lost(STOPPED),
    }
}

async fn send(
    write: &mut (impl AsyncWrite + Unpin),
    message: &impl Serialize,
) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    write.write_all(&line).await?;
    write.flush().await
}

/// Reach the OSKV that is open. On macOS, a connection made just when OSKV
/// closes its socket can wait forever.
pub(super) async fn connect(path: &Path) -> std::io::Result<Stream> {
    timeout(CONNECTION, reach(path)).await?
}

#[cfg(unix)]
pub(super) use unix::Stream;
#[cfg(unix)]
use unix::{Door, reach};
#[cfg(unix)]
mod unix {
    use std::{fs, io::Result, os::unix::fs::PermissionsExt, path::Path};
    use tokio::net::{UnixListener, UnixStream};

    pub type Stream = UnixStream;
    pub struct Door(UnixListener);

    impl Door {
        // Only the holder of the profile comes here, so a file that already
        // exists is left from an earlier run.
        pub fn open(path: &Path) -> Result<Self> {
            let _ = fs::remove_file(path);
            let listener = UnixListener::bind(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            Ok(Self(listener))
        }

        pub async fn next(&mut self) -> Result<UnixStream> {
            Ok(self.0.accept().await?.0)
        }
    }

    pub async fn reach(path: &Path) -> Result<Stream> {
        UnixStream::connect(path).await
    }
}

#[cfg(windows)]
pub(super) use windows::Stream;
#[cfg(windows)]
use windows::{Door, reach};
#[cfg(windows)]
mod windows {
    use sha2::{Digest, Sha256};
    use std::{ffi::OsString, io::Result, mem::replace, path::Path};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    pub type Stream = NamedPipeClient;

    // Pipes have their own names, shared by every user of the computer. The
    // default access of a pipe lets only its owner write to it.
    fn name(path: &Path) -> OsString {
        let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
        format!(r"\\.\pipe\oskv-{}", hex::encode(digest)).into()
    }

    pub struct Door {
        name: OsString,
        next: NamedPipeServer,
    }

    impl Door {
        pub fn open(path: &Path) -> Result<Self> {
            let name = name(path);
            // Fails if another program already took this name.
            let next = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&name)?;
            Ok(Self { name, next })
        }

        pub async fn next(&mut self) -> Result<NamedPipeServer> {
            self.next.connect().await?;
            let another = ServerOptions::new().create(&self.name)?;
            Ok(replace(&mut self.next, another))
        }
    }

    pub async fn reach(path: &Path) -> Result<Stream> {
        ClientOptions::new().open(name(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::Inbox;
    use std::path::PathBuf;

    struct Desk {
        path: PathBuf,
        inbox: Inbox,
        _dir: tempfile::TempDir,
    }

    impl Desk {
        fn open() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(FILE);
            Self {
                inbox: Inbox::test_listen(&path),
                path,
                _dir: dir,
            }
        }

        async fn next(&mut self) -> Call {
            for _ in 0..1000 {
                if let Some(call) = self.inbox.poll() {
                    return call;
                }
                sleep(Duration::from_millis(5)).await;
            }
            panic!("no command arrived")
        }
    }

    fn send_to(path: &Path, command: &str) -> JoinHandle<Answer> {
        send_with("right", path, command)
    }

    fn send_with(code: &str, path: &Path, command: &str) -> JoinHandle<Answer> {
        let (path, code, command) = (path.to_owned(), code.to_owned(), command.to_owned());
        tokio::spawn(async move { ask(connect(&path).await.unwrap(), code, command).await })
    }

    #[test]
    fn an_open_oskv_answers_every_agent_with_the_outcome_and_the_journal() {
        crate::runtime().block_on(async {
            let mut desk = Desk::open();
            let first = send_to(&desk.path, "Écris « bonjour »\npuis ferme");
            let call = desk.next().await;
            assert_eq!(call.command, "Écris « bonjour »\npuis ferme");
            // Another agent does not wait for the first one.
            let second = send_to(&desk.path, "Open the note");
            desk.next().await.finish(Err("Busy."));
            assert_eq!(second.await.unwrap().outcome, Err("Busy.".into()));
            call.report("clicked \"Save\" at (1, 2)".into());
            call.report("pressed cmd+w".into());
            call.finish(Ok("Fait.\n\nC’est fermé.".into()));
            let Answer { outcome, journal } = first.await.unwrap();
            assert_eq!(outcome, Ok("Fait.\n\nC’est fermé.".into()));
            assert_eq!(
                journal.unwrap(),
                ["clicked \"Save\" at (1, 2)", "pressed cmd+w"]
            );
        });
    }

    #[test]
    fn a_cancelled_command_stops_and_a_stopped_or_closed_oskv_answers() {
        crate::runtime().block_on(async {
            let mut desk = Desk::open();
            let cancelled = send_to(&desk.path, "Wait");
            let mut call = desk.next().await;
            assert!(!call.abandoned());
            cancelled.abort();
            let gone = tokio::time::timeout(Duration::from_secs(5), call.reply.closed());
            assert!(gone.await.is_ok());

            let stopped = send_to(&desk.path, "Wait");
            let call = desk.next().await;
            call.report("pressed cmd+n".into());
            drop(call);
            let stopped = stopped.await.unwrap();
            assert_eq!(stopped.outcome, Err(STOPPED.into()));
            assert_eq!(stopped.journal.unwrap(), ["pressed cmd+n"]);

            let running = send_to(&desk.path, "Wait");
            let _call = desk.next().await;
            // It quits at once, and nobody knows what it did.
            desk.inbox._listener = None;
            let running = running.await.unwrap();
            assert_eq!(running.outcome, Err(STOPPED.into()));
            assert_eq!(running.journal, None);
        });
    }

    #[test]
    fn only_a_whole_command_with_the_right_code_reaches_the_window() {
        crate::runtime().block_on(async {
            let mut desk = Desk::open();
            for code in ["", "wrong"] {
                let refused = send_with(code, &desk.path, "Open the note");
                let refused = refused.await.unwrap();
                assert_eq!(refused.outcome, Err("Wrong code.".into()));
                assert_eq!(refused.journal, Some(vec![]));
            }
            let long = "é".repeat(crate::planner::COMMAND_LIMIT + 1);
            for line in [
                "hello".to_owned(),
                r#"{"command":" ","code":"right"}"#.to_owned(),
                format!(r#"{{"command":"{long}","code":"right"}}"#),
                "x".repeat(MOST as usize + 1),
            ] {
                let mut stream = connect(&desk.path).await.unwrap();
                let _ = stream.write_all(format!("{line}\n").as_bytes()).await;
                let mut answer = vec![];
                let _ = stream.read_to_end(&mut answer).await;
                assert!(answer.is_empty());
            }
            assert!(desk.inbox.poll().is_none());
        });
    }

    #[test]
    fn a_socket_left_behind_is_replaced() {
        crate::runtime().block_on(async {
            let desk = Desk::open();
            let Desk { path, inbox, _dir } = desk;
            drop(inbox);
            sleep(PAUSE).await;
            let _again = Inbox::test_listen(&path);
            assert!(connect(&path).await.is_ok());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&path).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600);
            }
        });
    }
}
