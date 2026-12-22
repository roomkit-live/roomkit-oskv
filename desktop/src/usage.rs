//! Cost estimates use RoomKit's normalized counters and the price of each
//! request, before aggregation. No provider metadata or command text is kept.
use crate::cause::{Cause, note};
use chrono::{Days, Local, NaiveDate};
use roomkit::model::Metadata;
use roomkit_ai::DynAiProvider;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};

const HISTORY: &str = "usage history";

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Api,
    ChatGpt,
}

// StreamUsage is a running snapshot. Only Done replaces it with final counts.
#[derive(Default)]
pub struct Counts {
    pub counters: Metadata,
    pub finished: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Sample {
    model: String,
    access: Access,
    effort: crate::config::Effort,
    preview: bool,
    reported: bool,
    input_tokens: u64,
    cache_read_input_tokens: u64,
    output_tokens: u64,
    estimated_usd: Option<f64>,
}

impl Counts {
    pub fn sample(
        &self,
        provider: &dyn DynAiProvider,
        access: Access,
        effort: crate::config::Effort,
        preview: bool,
    ) -> Sample {
        let model = provider.dyn_model_name();
        let count = |key: &str| self.counters.get(key).and_then(|v| v.as_u64());
        let input = count("input_tokens");
        let output = count("output_tokens");
        let cached = count("cache_read_input_tokens").unwrap_or(0);
        let written = count("cache_creation_input_tokens").unwrap_or(0);
        let reported = self.finished && input.is_some() && output.is_some();
        // Responses reports uncached input and cache reads separately in
        // RoomKit. Reasoning tokens are already included in output.
        let estimated_usd = provider
            .dyn_catalog_entry()
            .and_then(|entry| entry.pricing)
            .filter(|p| {
                reported
                    && p.currency == "USD"
                    && (cached == 0 || p.cache_read_per_million.is_some())
                    && (written == 0 || p.cache_write_per_million.is_some())
            })
            .and_then(|p| p.cost_for(&self.counters).ok())
            .filter(|cost| cost.is_finite());
        let valid = match access {
            Access::Api => crate::config::validate_compatible_model(model),
            Access::ChatGpt => crate::config::validate_model(model),
        };
        Sample {
            model: if valid.is_ok() {
                model.to_owned()
            } else {
                String::new()
            },
            access,
            effort,
            preview,
            reported,
            estimated_usd,
            // Cache writes are new input in the chart. RoomKit prices them
            // separately from the original counters above.
            input_tokens: input.unwrap_or(0).saturating_add(written),
            cache_read_input_tokens: cached,
            output_tokens: output.unwrap_or(0),
        }
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Total {
    pub calls: u64,
    pub reported: u64,
    pub priced: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub usd: f64,
}
impl Total {
    pub fn add(&mut self, other: &Self) {
        self.calls = self.calls.saturating_add(other.calls);
        self.reported = self.reported.saturating_add(other.reported);
        self.priced = self.priced.saturating_add(other.priced);
        self.input = self.input.saturating_add(other.input);
        self.cached = self.cached.saturating_add(other.cached);
        self.output = self.output.saturating_add(other.output);
        self.usd += other.usd;
    }
    pub fn tokens(&self) -> u64 {
        self.input
            .saturating_add(self.cached)
            .saturating_add(self.output)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Model {
    pub model: String,
    pub access: Access,
    pub total: Total,
    pub previews: Total,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Report(pub Vec<Model>);
impl Report {
    fn record(&mut self, s: &Sample) {
        let total = Total {
            calls: 1,
            reported: s.reported.into(),
            priced: s.estimated_usd.is_some().into(),
            input: s.input_tokens,
            cached: s.cache_read_input_tokens,
            output: s.output_tokens,
            usd: s.estimated_usd.unwrap_or_default(),
        };
        self.include(&Model {
            model: s.model.clone(),
            access: s.access,
            previews: if s.preview {
                total.clone()
            } else {
                Total::default()
            },
            total,
        });
    }
    fn include(&mut self, model: &Model) {
        if let Some(row) = self
            .0
            .iter_mut()
            .find(|m| m.model == model.model && m.access == model.access)
        {
            row.total.add(&model.total);
            row.previews.add(&model.previews);
        } else {
            self.0.push(model.clone());
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    #[default]
    Launch,
    Today,
    Month,
}

type DaysUsed = BTreeMap<NaiveDate, Report>;
#[derive(Default, Clone)]
struct State {
    launch: Report,
    days: DaysUsed,
    pub saving: bool,
    pub error: bool,
}

fn first_day(today: NaiveDate) -> NaiveDate {
    today - Days::new(29)
}

impl State {
    fn load(path: &Path, today: NaiveDate) -> Self {
        let mut state = Self::default();
        match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<DaysUsed>(&bytes) {
                Ok(days) => {
                    state.saving = true;
                    state.days = days;
                    let old = state.days.len();
                    state.days.retain(|day, _| *day >= first_day(today));
                    if old != state.days.len() {
                        state.error = !state.saved(path);
                    }
                }
                Err(error) => {
                    note(HISTORY, error.cause());
                    state.error = true;
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                note(HISTORY, error.cause());
                state.error = true;
            }
        }
        state
    }

    fn saved(&self, path: &Path) -> bool {
        let result = self.save(path);
        result.inspect_err(|e| note(HISTORY, e.cause())).is_ok()
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        serde_json::to_writer(&mut file, &self.days)?;
        file.persist(path)?;
        Ok(())
    }

    fn apply(&mut self, event: Message, day: NaiveDate, path: &Path) {
        match event {
            Message::Request(sample) => {
                self.launch.record(&sample);
                if !self.saving {
                    return;
                }
                self.days.retain(|d, _| *d >= first_day(day));
                self.days.entry(day).or_default().record(&sample);
            }
            Message::Enable => {
                // Never overwrite an unreadable history.
                if self.error && !self.saving {
                    return;
                }
                self.saving = true;
            }
            Message::Erase => {
                self.error =
                    fs::remove_file(path).is_err_and(|e| e.kind() != io::ErrorKind::NotFound);
                if !self.error {
                    self.days.clear();
                    self.saving = false;
                }
                return;
            }
            Message::Stop => return,
        }
        self.error = !self.saved(path);
    }

    pub fn report(&self, period: Period, today: NaiveDate) -> Report {
        if period == Period::Launch || !self.saving {
            return self.launch.clone();
        }
        let mut report = Report::default();
        let start = if period == Period::Today {
            today
        } else {
            first_day(today)
        };
        for day in self.days.range(start..=today).map(|(_, day)| day) {
            for model in &day.0 {
                report.include(model);
            }
        }
        report
    }
}

#[derive(Debug)]
pub enum Message {
    Request(Sample),
    Enable,
    Erase,
    Stop,
}

// One consumer per app. The planning thread only queues a small record.
// The UI reads a snapshot and never waits for the history file.
pub struct Ledger {
    pub sender: mpsc::Sender<Message>,
    state: Arc<Mutex<State>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Ledger {
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        let path = dir.join("usage.json");
        let (sender, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(State::default()));
        let view = state.clone();
        let worker = thread::Builder::new()
            .name("oskv-usage".into())
            .spawn(move || {
                let mut data = State::load(&path, Local::now().date_naive());
                loop {
                    *view.lock().unwrap() = data.clone();
                    let Ok(event) = rx.recv() else { break };
                    if matches!(event, Message::Stop) {
                        break;
                    }
                    data.apply(event, Local::now().date_naive(), &path);
                }
            })?;
        Ok(Self {
            sender,
            state,
            worker: Some(worker),
        })
    }

    pub fn snapshot(&self, period: Period) -> (Report, bool, bool) {
        let state = self.state.lock().unwrap();
        (
            state.report(period, Local::now().date_naive()),
            state.saving,
            state.error,
        )
    }
}
impl Drop for Ledger {
    fn drop(&mut self) {
        let _ = self.sender.send(Message::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Effort;
    use crate::telemetry::Trace;
    use roomkit_providers_openai::{OpenAi, OpenAiConfig};

    fn provider(model: &str) -> OpenAi {
        let _enter = crate::runtime().enter();
        OpenAi::new(OpenAiConfig::new("test-only", model)).unwrap()
    }

    fn counts(input: u64, cached: u64, output: u64) -> Counts {
        Counts {
            counters: [
                ("input_tokens".into(), input.into()),
                ("cache_read_input_tokens".into(), cached.into()),
                ("output_tokens".into(), output.into()),
                ("reasoning_tokens".into(), 3.into()),
                ("private".into(), "not exported".into()),
            ]
            .into_iter()
            .collect(),
            finished: true,
        }
    }

    #[test]
    fn claude_5_6_prices_completed_calls_including_cache_reads_and_writes() {
        use roomkit_providers_anthropic::{Anthropic, AnthropicConfig};
        let _enter = crate::runtime().enter();
        for (id, expected) in [("claude-opus-5-6", 0.0071), ("claude-sonnet-5-6", 0.00355)] {
            let provider = Anthropic::new(AnthropicConfig::new("test-only", id)).unwrap();
            let mut request = counts(1000, 500, 100);
            request
                .counters
                .insert("cache_creation_input_tokens".into(), 200.into());
            let mut report = Report::default();
            report.record(&request.sample(&provider, Access::Api, Effort::Low, false));
            assert_eq!(report.0[0].total.tokens(), 1800);
            request.finished = false;
            report.record(&request.sample(&provider, Access::Api, Effort::Low, true));
            let total = &report.0[0].total;
            assert_eq!((total.calls, total.reported, total.priced), (2, 1, 1));
            assert!((total.usd - expected).abs() < 1e-12);
            assert_eq!(report.0[0].previews.priced, 0);
        }
    }

    #[test]
    fn charge_each_request_individually_and_distinguish_missing_prices() {
        let model = provider("gpt-6.1-terra");
        let normal = counts(200_000, 72_000, 40).sample(&model, Access::Api, Effort::Low, false);
        let long = counts(200_001, 72_000, 40).sample(&model, Access::Api, Effort::Low, false);
        assert!((normal.estimated_usd.unwrap() - 0.2038).abs() < 1e-12);
        assert!((long.estimated_usd.unwrap() - 0.407502).abs() < 1e-12);
        let mut report = Report::default();
        report.record(&normal);
        report.record(&long);
        assert_eq!(report.0[0].total.tokens(), 544_081);
        assert!((report.0[0].total.usd - 0.611302).abs() < 1e-12);
        let unknown = counts(130, 20, 4).sample(
            &provider("not-in-the-catalog"),
            Access::Api,
            Effort::Low,
            false,
        );
        assert!(unknown.reported && unknown.estimated_usd.is_none());
        let mut partial = counts(4, 5, 6);
        partial.finished = false;
        let sample = partial.sample(&model, Access::Api, Effort::Low, true);
        assert!(!sample.reported && sample.estimated_usd.is_none());
        assert_eq!(sample.input_tokens, 4);
        assert!(!serde_json::to_string(&sample).unwrap().contains("private"));
    }

    #[test]
    fn no_timing_log_needed_for_concurrent_previews_and_ordinary_requests() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().to_owned()).unwrap();
        let mut trace = Trace::default();
        trace.meter = Some(ledger.sender.clone());
        let model = provider("gpt-6.1-terra");
        let voice = trace.turn("voice");
        let text = trace.turn("text");
        // History only starts on explicit opt-in.
        text.request("llm.full")
            .account(counts(100, 0, 10), &model, Access::Api, Effort::Low);
        ledger.sender.send(Message::Enable).unwrap();
        thread::scope(|scope| {
            for kind in ["llm.preview", "llm.full", "llm.control"] {
                let request = voice.request(kind);
                let model = &model;
                scope.spawn(move || {
                    request.account(counts(100, 10, 5), model, Access::ChatGpt, Effort::Low)
                });
            }
        });
        text.request("llm.full")
            .account(Counts::default(), &model, Access::Api, Effort::Low);
        drop(ledger);
        let path = dir.path().join("usage.json");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let today = Local::now().date_naive();
        let saved = State::load(&path, today);
        assert!(saved.saving && !saved.error);
        assert!(saved.report(Period::Launch, today).0.is_empty());
        let rows = saved.report(Period::Today, today).0;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].access, Access::ChatGpt);
        assert_eq!(rows[0].total.tokens(), 345);
        assert_eq!(rows[0].previews.calls, 1);
        assert_eq!(rows[0].previews.tokens(), 115);
        assert_eq!(rows[1].access, Access::Api);
        assert_eq!(rows[1].total.calls, 1);
        assert_eq!(rows[1].total.priced, 0);
        assert!(!fs::read_to_string(path).unwrap().contains("not exported"));
    }

    #[test]
    fn daily_totals_expire_and_deleting_history_keeps_this_launch_in_memory() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("usage.json");
        let mut state = State::default();
        let date = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        let sample =
            counts(30, 1, 4).sample(&provider("gpt-6.1-terra"), Access::Api, Effort::Low, false);
        state.apply(Message::Request(sample.clone()), date, &path);
        assert!(!path.exists());
        state.apply(Message::Enable, date, &path);
        for days in [30, 29, 0] {
            state.apply(
                Message::Request(sample.clone()),
                date - Days::new(days),
                &path,
            );
        }
        assert_eq!(state.report(Period::Today, date).0[0].total.calls, 1);
        assert_eq!(state.report(Period::Month, date).0[0].total.calls, 2);
        let loaded = State::load(&path, date + Days::new(1));
        assert_eq!(loaded.days.len(), 1);
        state.apply(Message::Erase, date, &path);
        state.apply(Message::Request(sample), date, &path);
        assert!(!path.exists() && !state.saving && state.days.is_empty());
        assert_eq!(state.report(Period::Launch, date).0[0].total.calls, 5);
        fs::write(&path, b"invalid").unwrap();
        let mut bad = State::load(&path, date);
        bad.apply(Message::Enable, date, &path);
        assert!(bad.error);
        assert_eq!(fs::read(path).unwrap(), b"invalid");
    }
}
