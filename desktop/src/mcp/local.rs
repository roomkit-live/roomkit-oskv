//! An open OSKV takes the commands of agents itself. The process that an agent
//! starts forwards each one on a local socket that only this user can open: one
//! connection, one line of JSON each way. A closed connection cancels it.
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
    time::sleep,
};

/// In the folder of the profile.
pub(super) const FILE: &str = "agents.sock";
const FAILED: &str = "Cannot open the connection for agents. Restart OSKV.";
const SILENT: &str =
    "OSKV is open but does not answer. Ask the user to restart it, then try again.";
// Far above the longest command. The rest of a longer line is not read.
const MOST: u64 = 64 * 1024;
// OSKV takes its profile a moment before it listens.
const ATTEMPTS: u32 = 30;
const PAUSE: Duration = Duration::from_millis(100);

#[derive(Serialize, Deserialize)]
struct Question {
    command: String,
    /// The access code of the agent.
    #[serde(default)]
    code: String,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    outcome: Outcome,
    journal: Vec<String>,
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
        let journal = vec![];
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
    let journal = journal.try_iter().collect();
    let _ = send(&mut write, &Answer { outcome, journal }).await;
}

/// Let the OSKV that is open run this command.
pub(super) async fn forward(path: &Path, code: String, mut call: Call) {
    let question = Question {
        command: call.command.clone(),
        code,
    };
    let answer = tokio::select! {
        answer = ask(path, &question) => answer,
        () = call.reply.closed() => return,
    };
    let Answer { outcome, journal } = answer.unwrap_or_else(|reason| Answer {
        outcome: Err(reason.into()),
        journal: vec![],
    });
    for line in journal {
        call.report(line);
    }
    let _ = call.reply.send(outcome);
}

async fn ask(path: &Path, question: &Question) -> Result<Answer> {
    let mut attempts = 1;
    let stream = loop {
        match connect(path).await {
            Ok(stream) => break stream,
            Err(_) if attempts < ATTEMPTS => attempts += 1,
            Err(error) => return Err(logged("mcp · connect", SILENT)(error)),
        }
        sleep(PAUSE).await;
    };
    let (read, mut write) = tokio::io::split(stream);
    send(&mut write, question)
        .await
        .map_err(logged("mcp · send", SILENT))?;
    // OSKV closes the connection without an answer when it quits.
    let line = BufReader::new(read).lines().next_line().await;
    let line = line.ok().flatten().ok_or(STOPPED)?;
    serde_json::from_str(&line).map_err(|_| SILENT)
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

#[cfg(unix)]
use unix::{Door, connect};
#[cfg(unix)]
mod unix {
    use std::{fs, io::Result, os::unix::fs::PermissionsExt, path::Path};
    use tokio::net::{UnixListener, UnixStream};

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

    pub async fn connect(path: &Path) -> Result<UnixStream> {
        UnixStream::connect(path).await
    }
}

#[cfg(windows)]
use windows::{Door, connect};
#[cfg(windows)]
mod windows {
    use sha2::{Digest, Sha256};
    use std::{ffi::OsString, io::Result, mem::replace, path::Path};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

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

    pub async fn connect(path: &Path) -> Result<NamedPipeClient> {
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
            let (calls, mut inbox) = Inbox::new();
            inbox._listener = Some(listen(&path, check, calls).unwrap());
            Self {
                path,
                inbox,
                _dir: dir,
            }
        }

        async fn next(&mut self) -> Call {
            for _ in 0..1000 {
                if let Ok(call) = self.inbox.poll() {
                    return call;
                }
                sleep(Duration::from_millis(5)).await;
            }
            panic!("no command arrived")
        }
    }

    fn check(code: &str) -> Result<()> {
        (code == "right").then_some(()).ok_or("Wrong code.")
    }

    fn send_to(path: &Path, command: &str) -> Pending {
        send_with("right", path, command)
    }

    fn send_with(code: &str, path: &Path, command: &str) -> Pending {
        let (call, pending) = Call::new(command.into());
        let (path, code) = (path.to_owned(), code.to_owned());
        crate::runtime().spawn(async move { forward(&path, code, call).await });
        pending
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
            assert_eq!(second.outcome.await, Ok(Err("Busy.".into())));
            call.report("clicked \"Save\" at (1, 2)".into());
            call.report("pressed cmd+w".into());
            call.finish(Ok("Fait.\n\nC’est fermé.".into()));
            let Pending { outcome, journal } = first;
            assert_eq!(outcome.await, Ok(Ok("Fait.\n\nC’est fermé.".into())));
            assert_eq!(
                journal.try_iter().collect::<Vec<_>>(),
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
            drop(cancelled);
            let gone = tokio::time::timeout(Duration::from_secs(5), call.reply.closed());
            assert!(gone.await.is_ok());

            let stopped = send_to(&desk.path, "Wait");
            drop(desk.next().await);
            assert_eq!(stopped.outcome.await, Ok(Err(STOPPED.into())));

            let running = send_to(&desk.path, "Wait");
            let _call = desk.next().await;
            desk.inbox._listener = None;
            assert_eq!(running.outcome.await, Ok(Err(STOPPED.into())));
        });
    }

    #[test]
    fn only_a_whole_command_with_the_right_code_reaches_the_window() {
        crate::runtime().block_on(async {
            let mut desk = Desk::open();
            for code in ["", "wrong"] {
                let refused = send_with(code, &desk.path, "Open the note");
                assert_eq!(refused.outcome.await, Ok(Err("Wrong code.".into())));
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
            assert!(desk.inbox.poll().is_err());
        });
    }

    #[test]
    fn a_silent_profile_is_reported_and_a_socket_left_behind_is_replaced() {
        crate::runtime().block_on(async {
            let desk = Desk::open();
            let path = desk.path.clone();
            let none = desk._dir.path().join("none");
            let refused = send_to(&none, "Wait");
            assert_eq!(refused.outcome.await, Ok(Err(SILENT.into())));
            let Desk { inbox, _dir, .. } = desk;
            drop(inbox);
            sleep(PAUSE).await;
            let (calls, mut again) = Inbox::new();
            again._listener = Some(listen(&path, check, calls).unwrap());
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
