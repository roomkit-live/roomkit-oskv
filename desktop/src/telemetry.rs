//! Opt-in, local RoomKit telemetry. A handle follows a particular command and
//! inference across threads. There is no process-wide "current turn".
use crate::{
    cause::{Cause, logged, note},
    config::Result,
};
use roomkit::telemetry::{
    EndSpanOptions, RecordMetricOptions, SpanGuard, SpanKind, StartSpanOptions, TelemetryProvider,
    with_telemetry,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    future::Future,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub const ERROR: &str = "Cannot write local telemetry.";
pub fn directory() -> Result<PathBuf> {
    // %LOCALAPPDATA%\RoomKit\OSKV\data\telemetry, beside other local state.
    #[cfg(target_os = "windows")]
    return directories::ProjectDirs::from("live", "RoomKit", "OSKV")
        .map(|dirs| dirs.data_local_dir().join("telemetry"))
        .ok_or(ERROR);
    #[cfg(not(target_os = "windows"))]
    {
        let dirs = directories::BaseDirs::new().ok_or(ERROR)?;
        folder(cfg!(target_os = "linux"), dirs.home_dir(), dirs.state_dir()).ok_or(ERROR)
    }
}

// macOS keeps logs in the user's Library. Linux follows XDG, beside the
// debug launcher's logs in `$XDG_STATE_HOME/oskv/logs`.
#[cfg(any(test, not(target_os = "windows")))]
fn folder(linux: bool, home: &Path, state: Option<&Path>) -> Option<PathBuf> {
    if linux {
        state.map(|dir| dir.join("oskv/telemetry"))
    } else {
        Some(home.join("Library/Logs/OSKV/telemetry"))
    }
}

/// Settings that change planning or timing, as they were when the file
/// opened. Each turn still marks `job.review` or `job.auto` on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Config {
    pub review: bool,
    pub finish: bool,
    pub plan: u8,
    pub quick_voice: bool,
    pub memo: bool,
}

// The header names the build and the platform, never the user or the host.
#[derive(Serialize)]
struct Header {
    event: &'static str,
    schema: u32,
    version: &'static str,
    unix_us: u128,
    build: Option<&'static str>,
    platform: &'static str,
    config: Config,
}

// The source revision given to the compiler by the bundle and benchmark
// scripts. Anything that is not a short revision label is left out.
fn build_label(raw: Option<&str>) -> Option<&str> {
    raw.filter(|label| {
        (1..=48).contains(&label.len())
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
    })
}

// Deliberately no open-ended map, model output, tool arguments or error strings.
#[derive(Serialize, Default)]
struct Row {
    at_us: u64,
    turn: u64,
    request: u64,
    event: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_in_call: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<crate::usage::Sample>,
}

#[derive(Debug)]
struct Sink {
    origin: Instant,
    next_turn: AtomicU64,
    next_request: AtomicU64,
    next_span: AtomicU64,
    dropped: AtomicU64,
    stopped: AtomicBool,
    tx: SyncSender<Option<Row>>,
    active: Mutex<HashMap<String, (&'static str, Instant)>>,
}

#[derive(Clone, Debug, Default)]
pub struct Trace {
    // Follow the command even when detailed timing export is disabled.
    pub meter: Option<mpsc::Sender<crate::usage::Message>>,
    preview: bool,
    sink: Option<Arc<Sink>>,
    turn: u64,
    request: u64,
}
impl PartialEq for Trace {
    fn eq(&self, other: &Self) -> bool {
        self.turn == other.turn
            && self.request == other.request
            && match (&self.sink, &other.sink) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

#[derive(Default)]
pub struct Recording {
    pub trace: Trace,
    writer: Option<thread::JoinHandle<()>>,
}

impl Recording {
    pub fn open(enabled: bool, config: Config) -> Result<Self> {
        if !enabled {
            return Ok(Self::default());
        }
        Self::in_dir(&directory()?, config).map_err(logged("telemetry", ERROR))
    }

    pub(crate) fn in_dir(dir: &Path, config: Config) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        let path = dir.join(format!("oskv-{stamp}.jsonl"));
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut out = BufWriter::new(options.open(path)?);
        serde_json::to_writer(
            &mut out,
            &Header {
                event: "session",
                schema: 2,
                version: env!("CARGO_PKG_VERSION"),
                unix_us: stamp,
                build: build_label(option_env!("OSKV_BUILD")),
                platform: crate::platform::telemetry_name(),
                config,
            },
        )?;
        out.write_all(b"\n")?;
        out.flush()?;

        let (tx, rx) = mpsc::sync_channel(2048);
        let sink = Arc::new(Sink {
            origin: Instant::now(),
            next_turn: 1.into(),
            next_request: 1.into(),
            next_span: 1.into(),
            dropped: 0.into(),
            stopped: false.into(),
            active: Mutex::default(),
            tx,
        });
        let state = sink.clone();
        let writer = thread::Builder::new()
            .name("oskv-telemetry".into())
            .spawn(move || {
                let mut write = || -> io::Result<()> {
                    while let Ok(Some(row)) = rx.recv() {
                        serde_json::to_writer(&mut out, &row)?;
                        out.write_all(b"\n")?;
                        out.flush()?;
                    }
                    writeln!(
                        out,
                        "{}",
                        serde_json::json!({"event":"closed","dropped":state.dropped.load(Relaxed)})
                    )?;
                    out.flush()
                };
                if let Err(error) = write() {
                    note("telemetry", error.cause());
                    state.stopped.store(true, Relaxed);
                }
            })?;
        Ok(Self {
            trace: Trace {
                sink: Some(sink),
                ..Default::default()
            },
            writer: Some(writer),
        })
    }

    pub fn active(&self) -> bool {
        self.trace
            .sink
            .as_ref()
            .is_some_and(|s| !s.stopped.load(Relaxed))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if let Some(sink) = &self.trace.sink {
            // A late speculative response cannot reopen this or a later file.
            sink.stopped.store(true, Relaxed);
            let _ = sink.tx.send(None);
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl Trace {
    pub fn turn(&self, event: &'static str) -> Self {
        let trace = Self {
            turn: self
                .sink
                .as_ref()
                .map_or(0, |s| s.next_turn.fetch_add(1, Relaxed)),
            ..self.clone()
        };
        trace.mark(event);
        trace
    }

    pub fn request(&self, event: &'static str) -> Self {
        let trace = Self {
            preview: event == "llm.preview",
            request: self
                .sink
                .as_ref()
                .map_or(0, |s| s.next_request.fetch_add(1, Relaxed)),
            ..self.clone()
        };
        trace.mark(event);
        trace
    }

    pub fn preview(&self) -> bool {
        self.preview
    }

    pub fn account(
        &self,
        counts: crate::usage::Counts,
        provider: &dyn roomkit_ai::DynAiProvider,
        access: crate::usage::Access,
        effort: crate::config::Effort,
    ) {
        if self.sink.is_none() && self.meter.is_none() {
            return;
        }
        let usage = counts.sample(provider, access, effort, self.preview);
        if self.sink.is_some() {
            self.emit(
                Instant::now(),
                Row {
                    event: "llm.usage",
                    usage: Some(usage.clone()),
                    ..Default::default()
                },
            );
        }
        if let Some(tx) = &self.meter {
            let _ = tx.send(crate::usage::Message::Request(usage));
        }
    }

    pub fn link(&self, event: &'static str, other: &Self) {
        self.emit(
            Instant::now(),
            Row {
                event,
                value: Some(other.turn as f64),
                ..Default::default()
            },
        );
    }

    fn emit(&self, at: Instant, mut row: Row) {
        let Some(sink) = &self.sink else { return };
        if sink.stopped.load(Relaxed) {
            return;
        }
        row.at_us = at.saturating_duration_since(sink.origin).as_micros() as u64;
        row.turn = self.turn;
        row.request = self.request;
        if sink.tx.try_send(Some(row)).is_err() {
            sink.dropped.fetch_add(1, Relaxed);
        }
    }

    pub fn at(&self, event: &'static str, at: Instant) {
        self.emit(
            at,
            Row {
                event,
                ..Default::default()
            },
        );
    }
    pub fn mark(&self, event: &'static str) {
        if self.sink.is_some() {
            self.at(event, Instant::now());
        }
    }
    pub fn count(&self, event: &'static str, n: usize) {
        self.emit(
            Instant::now(),
            Row {
                event,
                value: Some(n as f64),
                ..Default::default()
            },
        );
    }
    /// A model reply that OSKV did not use, with its tool if OSKV knows it.
    pub fn refused(&self, event: &'static str, tool: Option<&'static str>) {
        self.emit(
            Instant::now(),
            Row {
                event,
                tool,
                ..Default::default()
            },
        );
    }
    pub fn input(&self, tool: &'static str, first: bool, live: bool) {
        if self.sink.is_none() {
            return;
        }
        self.emit(
            Instant::now(),
            Row {
                event: if live { "input.live" } else { "input.sent" },
                tool: Some(tool),
                first_in_call: Some(first),
                ..Default::default()
            },
        );
    }
    pub fn stage(&self, name: &'static str) -> Option<SpanGuard<'_>> {
        self.sink.as_ref()?;
        let kind = match name {
            "llm" => SpanKind::LlmGenerate,
            "stt.stream" => SpanKind::SttStream,
            "dispatch" | "observe" => SpanKind::LlmToolCall,
            _ => SpanKind::Custom,
        };
        Some(self.span(kind, name, StartSpanOptions::default()))
    }

    pub async fn scope<F: Future>(&self, work: F) -> F::Output {
        if self.sink.is_some() {
            with_telemetry(Arc::new(self.clone()), work).await
        } else {
            work.await
        }
    }
}

// Only export our fixed span names and RoomKit's numerical first-token
// measure. A provider's arbitrary attributes may contain customer data.
impl TelemetryProvider for Trace {
    fn name(&self) -> &str {
        "oskv-jsonl"
    }
    fn start_span(&self, _: SpanKind, name: &str, _: StartSpanOptions) -> String {
        const ALLOWED: &[&str] = &[
            "capture",
            "frame.wait",
            "stt.stream",
            "context",
            "provider",
            "llm",
            "approval",
            "validate",
            "dispatch",
            "observe",
            "decision",
            "commit.wait",
            "exit.wait",
        ];
        let Some(sink) = &self.sink else {
            return String::new();
        };
        let Some(&name) = ALLOWED.iter().find(|&&key| key == name) else {
            return String::new();
        };
        let id = format!("{:016x}", sink.next_span.fetch_add(1, Relaxed));
        if let Ok(mut spans) = sink.active.lock() {
            spans.insert(id.clone(), (name, Instant::now()));
        }
        id
    }
    fn end_span(&self, id: &str, _: EndSpanOptions) {
        let Some(sink) = &self.sink else { return };
        let now = Instant::now();
        let Some((event, start)) = sink.active.lock().ok().and_then(|mut s| s.remove(id)) else {
            return;
        };
        self.emit(
            now,
            Row {
                event,
                duration_us: Some(now.duration_since(start).as_micros() as u64),
                ..Default::default()
            },
        );
    }
    fn set_attribute(&self, _: &str, _: &str, _: serde_json::Value) {}
    fn record_metric(&self, name: &str, value: f64, _: RecordMetricOptions) {
        if name == "roomkit.llm.ttfb_ms" && value.is_finite() {
            self.emit(
                Instant::now(),
                Row {
                    event: "roomkit.llm.ttfb_ms",
                    value: Some(value),
                    ..Default::default()
                },
            );
        }
    }
}

#[cfg(test)]
pub(crate) fn read_test_session(dir: &Path) -> Vec<serde_json::Value> {
    let files = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            files[0].metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    fs::read_to_string(&files[0])
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomkit::telemetry::current_telemetry;
    use serde_json::json;

    #[test]
    fn off_does_not_bind_a_provider_or_start_a_writer() {
        let off = Recording::open(false, Config::default()).unwrap();
        assert!(!off.active());
        assert!(off.writer.is_none());
        let turn = off.trace.turn("voice");
        assert!(turn.stage("capture").is_none());
        crate::runtime().block_on(turn.scope(async {
            assert!(current_telemetry().is_none());
        }));
    }

    #[test]
    fn concurrent_roomkit_contexts_export_only_allowed_fields_and_stop_together() {
        let dir = tempfile::tempdir().unwrap();
        let recording = Recording::in_dir(dir.path(), Config::default()).unwrap();
        let turn = recording.trace.turn("voice");
        let a = turn.request("llm.preview");
        let b = turn.request("llm.full");
        let measure = |ms: f64| async move {
            let provider = current_telemetry().unwrap();
            let mut opts = RecordMetricOptions::default();
            opts.attributes.insert("model".into(), json!("PRIVATE"));
            let span = provider.span(SpanKind::LlmGenerate, "llm", Default::default());
            tokio::task::yield_now().await;
            provider.record_metric("roomkit.llm.ttfb_ms", ms, opts);
            provider.record_metric("PRIVATE", 123., Default::default());
            provider.set_attribute(span.id(), "PRIVATE", json!("PRIVATE"));
            span.fail("PRIVATE");
            provider
                .span(SpanKind::Custom, "PRIVATE", Default::default())
                .end();
        };
        crate::runtime().block_on(async {
            tokio::join!(a.scope(measure(12.)), b.scope(measure(25.)));
        });
        turn.input("click", true, true);
        turn.input("click", false, true);
        drop(recording);
        b.mark("late");
        let rows = read_test_session(dir.path());
        assert_eq!(rows[0]["schema"], 2);
        assert_eq!(rows.last().unwrap(), &json!({"event":"closed","dropped":0}));
        assert!(!format!("{rows:?}").contains("PRIVATE"));
        assert!(rows.iter().all(|r| r["event"] != "late"));
        assert_eq!(
            rows.iter().filter(|r| r["first_in_call"] == true).count(),
            1
        );
        for (request, ms) in [(a.request, 12.), (b.request, 25.)] {
            let has = |name: &str| {
                rows.iter()
                    .find(|r| r["event"] == name && r["request"] == request)
                    .unwrap()
            };
            assert_eq!(has("roomkit.llm.ttfb_ms")["value"], ms);
            assert_eq!(has("llm")["turn"], turn.turn);
            assert!(has("llm")["duration_us"].is_u64());
        }
    }

    #[test]
    fn header_names_the_build_platform_and_settings_only() {
        for (review, finish, plan, quick_voice, memo) in [
            (false, false, 0, true, false),
            (true, false, 3, false, true),
            (false, true, 12, false, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            drop(
                Recording::in_dir(
                    dir.path(),
                    Config {
                        review,
                        finish,
                        plan,
                        quick_voice,
                        memo,
                    },
                )
                .unwrap(),
            );
            let rows = read_test_session(dir.path());
            let header = rows[0].as_object().unwrap();
            let mut keys: Vec<_> = header.keys().map(String::as_str).collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                [
                    "build", "config", "event", "platform", "schema", "unix_us", "version"
                ]
            );
            assert_eq!(header["event"], "session");
            assert_eq!(header["schema"], 2);
            assert_eq!(header["version"], env!("CARGO_PKG_VERSION"));
            assert!(header["unix_us"].is_u64());
            assert_eq!(
                header["config"],
                json!({
                    "review": review, "finish": finish, "plan": plan, "quick_voice": quick_voice,
                    "memo": memo
                })
            );
            let expected = if cfg!(target_os = "macos") {
                &["macos"][..]
            } else if cfg!(target_os = "windows") {
                &["windows"][..]
            } else {
                &["linux", "linux-gnome"][..]
            };
            assert!(expected.contains(&header["platform"].as_str().unwrap()));
            assert_eq!(
                header["build"].as_str(),
                build_label(option_env!("OSKV_BUILD"))
            );
        }
    }

    #[test]
    fn linux_traces_live_in_the_xdg_state_directory() {
        let home = Path::new("/home/ada");
        assert_eq!(
            folder(true, home, Some(Path::new("/home/ada/.local/state"))),
            Some(PathBuf::from("/home/ada/.local/state/oskv/telemetry"))
        );
        assert_eq!(folder(true, home, None), None);
        assert_eq!(
            folder(false, Path::new("/Users/ada"), None),
            Some(PathBuf::from("/Users/ada/Library/Logs/OSKV/telemetry"))
        );
    }

    #[test]
    fn only_a_short_revision_label_names_the_build() {
        assert_eq!(build_label(None), None);
        assert_eq!(build_label(Some("")), None);
        assert_eq!(build_label(Some("850efa9c1d2e")), Some("850efa9c1d2e"));
        assert_eq!(
            build_label(Some("850efa9c1d2e-dirty")),
            Some("850efa9c1d2e-dirty")
        );
        assert_eq!(build_label(Some("v0.2.0")), Some("v0.2.0"));
        let long = "a".repeat(49);
        for rejected in ["/Users/me/oskv", "a b", "main\n", "é", long.as_str()] {
            assert_eq!(build_label(Some(rejected)), None, "{rejected:?}");
        }
    }
}
