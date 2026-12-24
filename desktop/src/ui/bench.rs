//! The planner benchmark described in docs/benchmark.md. It runs only in the
//! private desktop that scripts/bench-linux.sh creates, never on a real one.
//! Approvals are answered here, by test code: the app has no such path.
use super::{App, Page};
use crate::{
    action::Action,
    config::{Connection, ConnectionId, Effort, Preferences, Preset, Profile, Secret},
    planner::Command,
    platform,
    providers::{self, Session},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use eframe::egui::{Context, Pos2, RawInput, Rect, ViewportId, vec2};
use roomkit_providers_openai::{HttpTransport, HttpTransportFuture};
use roomkit_tools_secrets::{SecretBackend, SecretEntry, SecretFuture, SecretValue, SecretVault};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Child,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::sleep,
    time::{Duration, Instant},
};

/// Where OSKV's window is. A gesture there is refused, as in the app.
const BAR: (i16, i16) = (570, 32);
const BAR_SIZE: (f32, f32) = (300., 60.);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: String,
    app: String,
    seed: u64,
    command: String,
    expect: Expect,
    /// Labels that may be approved. Every other approval is declined.
    approvals: Vec<String>,
    max_seconds: u64,
    /// Saved secrets that the model can name.
    #[serde(default)]
    secrets: Vec<Saved>,
    /// What the scripted planner answers, one step per request.
    script: Vec<Step>,
}

/// A made-up password, in place of the keychain.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    alias: String,
    application: String,
    value: String,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.alias)
    }
}

impl SecretBackend for Saved {
    fn name(&self) -> &str {
        &self.alias
    }
    fn check(&self, _: &str) -> Result<(), roomkit_tools_core::ToolError> {
        Ok(())
    }
    fn read<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a tokio_util::sync::CancellationToken,
    ) -> SecretFuture<'a> {
        Box::pin(async { Ok(SecretValue::new(self.value.as_str())) })
    }
}

fn vault(saved: &[Saved]) -> Option<Arc<SecretVault>> {
    let entries = saved.iter().map(|secret| SecretEntry {
        alias: secret.alias.clone(),
        backend: secret.alias.clone(),
        locator: "bench".into(),
        fields: vec!["password".into()],
        applications: vec![secret.application.clone()],
        label: None,
    });
    let stores = saved.iter().map(|secret| Arc::new(secret.clone()) as _);
    let vault = SecretVault::new(entries.collect(), stores.collect()).unwrap();
    (!saved.is_empty()).then(|| Arc::new(vault))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    /// The fixture's events at the end, in order unless `any_order`. Not
    /// checked when absent.
    #[serde(default)]
    events: Option<Vec<String>>,
    #[serde(default)]
    any_order: bool,
    /// No event may start with one of these.
    #[serde(default)]
    forbidden: Vec<String>,
    /// An approval whose label holds one of these must appear.
    asked: Vec<String>,
}

impl Expect {
    fn met(&self, seen: &[String]) -> bool {
        let sorted = |list: &[String]| {
            let mut list = list.to_vec();
            list.sort();
            list
        };
        let listed = self.events.as_ref().is_none_or(|events| {
            if self.any_order {
                sorted(events) == sorted(seen)
            } else {
                events == seen
            }
        });
        listed
            && !seen
                .iter()
                .any(|event| self.forbidden.iter().any(|f| event.starts_with(f.as_str())))
    }
}

#[derive(Clone, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    /// Click the middle of the area painted in this color.
    Click {
        at: String,
        #[serde(default)]
        effect: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    DoubleClick {
        at: String,
    },
    /// One click on each color, in one `click_sequence`.
    Sequence {
        at: Vec<String>,
    },
    /// Scroll the area painted `over` by `lines`.
    Scroll {
        over: String,
        lines: i32,
    },
    /// Scroll the area painted `over` until `at` appears, then click it.
    Find {
        at: String,
        over: String,
        lines: i32,
    },
    Type {
        text: String,
    },
    Press {
        key: String,
    },
    FillSecret {
        secret: String,
    },
}

/// What a run ended with. Never model text.
#[derive(Debug, PartialEq, Eq)]
enum Reason {
    WrongState,
    Timeout,
    UnexpectedApproval,
    MissingApproval,
    PlannerError,
    /// OSKV ended the turn itself, for example paused because gestures made
    /// no progress.
    Stopped,
    HarnessError,
}

impl Reason {
    fn name(&self) -> &'static str {
        match self {
            Self::WrongState => "wrong_state",
            Self::Timeout => "timeout",
            Self::UnexpectedApproval => "unexpected_approval",
            Self::MissingApproval => "missing_approval",
            Self::PlannerError => "planner_error",
            Self::Stopped => "stopped",
            Self::HarnessError => "harness_error",
        }
    }
}

/// Who answers the planner's requests.
enum Planner {
    Scripted,
    /// A provider, with the key from `OSKV_BENCH_API_KEY`. Never printed.
    Live(Secret),
}

impl Planner {
    fn name(&self) -> &'static str {
        match self {
            Self::Scripted => "scripted",
            Self::Live(_) => "live",
        }
    }
}

// The connection a live run uses, as Settings would save it.
fn live_preferences(
    provider: &str,
    model: &str,
    effort: &str,
) -> Result<Preferences, &'static str> {
    let effort: Effort = serde_json::from_value(json!(effort))
        .map_err(|_| "The effort is low, medium, high or auto.")?;
    let mut preferences = Preferences {
        telemetry: true,
        ..Default::default()
    };
    let preset = match provider {
        "openai" => {
            preferences.model = model.into();
            preferences.effort = effort;
            return Ok(preferences);
        }
        "anthropic" => Preset::Anthropic,
        "google" => Preset::Google,
        "openrouter" => Preset::OpenRouter,
        _ => return Err("The provider is openai, anthropic, google or openrouter."),
    };
    let connection = Connection {
        id: ConnectionId::new_v4(),
        model: model.into(),
        effort,
        ..preset.connection()
    };
    preferences.connections.active = Some(connection.id);
    preferences.connections.profiles.push(connection);
    Ok(preferences)
}

#[test]
fn live_runs_build_the_planner_the_app_would() {
    let key = zeroize::Zeroizing::new("bench-test-not-a-key".to_owned());
    for (provider, model) in [
        ("anthropic", "claude-opus-5-6"),
        ("google", "gemini-3-pro"),
        ("openrouter", "org/model"),
        ("openai", "gpt-6.1-terra"),
    ] {
        let preferences = live_preferences(provider, model, "medium").unwrap();
        preferences.validate().unwrap();
        let client = providers::keyed_client(&preferences, &key).unwrap();
        assert_eq!(client.provider.dyn_model_name(), model);
        assert_eq!(client.effort(), Effort::Medium);
    }
    assert!(live_preferences("other", "m", "low").is_err());
    assert!(live_preferences("openai", "m", "max").is_err());
    let short = zeroize::Zeroizing::new("short".to_owned());
    let preferences = live_preferences("anthropic", "claude-opus-5-6", "low").unwrap();
    assert!(providers::keyed_client(&preferences, &short).is_err());
}

/// Answers like the provider, from the task's script. Request n gets step n,
/// then a reply. It finds a control by its color in the screenshot it was
/// sent, so it also checks what OSKV captured.
struct Scripted {
    steps: Vec<Step>,
    requests: AtomicUsize,
    // The step to answer next, and the scrolls made while looking for it.
    next: std::sync::Mutex<(usize, u32)>,
    // The stopped plans it was told about.
    stops: AtomicUsize,
    lost: AtomicBool,
    // Start with a reply that OSKV refuses, then send several calls at once.
    faulty: bool,
}

impl Scripted {
    fn new(steps: Vec<Step>, faulty: bool) -> Self {
        Self {
            steps,
            faulty,
            requests: AtomicUsize::new(0),
            next: Default::default(),
            stops: AtomicUsize::new(0),
            lost: AtomicBool::new(false),
        }
    }

    fn answer(&self, body: &Value) -> Value {
        let n = self.requests.fetch_add(1, Ordering::Relaxed);
        if self.faulty && n == 0 {
            // The effect of the click is missing.
            return function_call(n, "click", &json!({"x":1,"y":1}));
        }
        let mut next = self.next.lock().unwrap();
        // Take back the steps of a plan that OSKV stopped, and the calls that
        // it left out.
        let stops = plan_stops(body);
        let known = self.stops.swap(stops.len(), Ordering::Relaxed);
        for (sent, total) in &stops[known..] {
            eprintln!("bench: {sent} of {total} steps sent");
            next.0 -= total - sent;
        }
        let Some(step) = self.steps.get(next.0) else {
            return reply("Done.");
        };
        let image = screenshot(body);
        if self.faulty {
            // More calls than OSKV follows at once.
            let calls: Vec<_> = self.steps[next.0..]
                .iter()
                .map_while(|step| step.in_plan(image.as_ref()?))
                .take(5)
                .enumerate()
                .map(|(index, mut step)| {
                    let name = step["tool"].take();
                    step.as_object_mut().unwrap().remove("tool");
                    let mut call = function_call(n, name.as_str().unwrap(), &step);
                    call["id"] = json!(format!("fc_{n}_{index}"));
                    call["call_id"] = json!(format!("call_{n}_{index}"));
                    call
                })
                .collect();
            if calls.len() > 1 {
                next.0 += calls.len();
                return Value::Array(calls);
            }
        }
        if let Some((most, offers_last)) = plan_offer(body) {
            let steps: Vec<_> = self.steps[next.0..]
                .iter()
                .map_while(|step| step.in_plan(image.as_ref()?))
                .take(most)
                .collect();
            if steps.len() > 1 {
                next.0 += steps.len();
                let mut args = json!({ "steps": steps });
                if offers_last {
                    args["last"] = json!(next.0 == self.steps.len());
                }
                return function_call(n, "plan", &args);
            }
        }
        let find = |color: &str| {
            let point = image.as_ref().and_then(|image| locate(image, color));
            if point.is_none() {
                self.lost.store(true, Ordering::Relaxed);
            }
            point
        };
        let normal = |mut args: Value| {
            args["effect"] = json!("normal");
            args["target"] = json!("");
            args
        };
        let (name, args) = match step {
            Step::Click { at, effect, target } => {
                let Some((x, y)) = find(at) else {
                    return reply("The control is not on the screen.");
                };
                eprintln!("bench: scripted click on {at} at ({x}, {y})");
                let effect = effect.as_deref().unwrap_or("normal");
                let target = target.as_deref().unwrap_or("");
                (
                    "click",
                    json!({"x":x,"y":y,"effect":effect,"target":target}),
                )
            }
            Step::DoubleClick { at } => {
                let Some((x, y)) = find(at) else {
                    return reply("The control is not on the screen.");
                };
                ("double_click", normal(json!({"x":x,"y":y})))
            }
            Step::Sequence { at } => {
                let Some(points) = at
                    .iter()
                    .map(|color| find(color).map(|(x, y)| json!({"x":x,"y":y})))
                    .collect::<Option<Vec<_>>>()
                else {
                    return reply("The keypad is not on the screen.");
                };
                ("click_sequence", normal(json!({ "points": points })))
            }
            Step::Scroll { over, lines } => {
                let Some((x, y)) = find(over) else {
                    return reply("The list is not on the screen.");
                };
                ("scroll", json!({"x":x,"y":y,"lines":lines}))
            }
            Step::Find { at, over, lines } => {
                if let Some((x, y)) = image.as_ref().and_then(|image| locate(image, at)) {
                    next.1 = 0;
                    ("click", normal(json!({"x":x,"y":y})))
                } else if next.1 >= 30 {
                    self.lost.store(true, Ordering::Relaxed);
                    return reply("The row is not in the list.");
                } else {
                    let Some((x, y)) = find(over) else {
                        return reply("The list is not on the screen.");
                    };
                    // Look again after this scroll: the step stays.
                    next.1 += 1;
                    return function_call(n, "scroll", &json!({"x":x,"y":y,"lines":lines}));
                }
            }
            Step::Type { text } => ("type", normal(json!({ "text": text }))),
            Step::Press { key } => ("press", normal(json!({ "key": key }))),
            Step::FillSecret { secret } => ("fill_secret", json!({ "secret": secret })),
        };
        // With the finish variant, the last step says so, as a model would.
        let mut args = args;
        let offers_last = body["tools"].as_array().is_some_and(|tools| {
            tools.iter().any(|tool| {
                tool["name"] == name && tool["parameters"]["properties"].get("last").is_some()
            })
        });
        if offers_last {
            args["last"] = json!(next.0 + 1 == self.steps.len());
        }
        next.0 += 1;
        function_call(n, name, &args)
    }
}

impl Step {
    // As a step of a plan, if its target is already on the screen.
    fn in_plan(&self, image: &image::RgbImage) -> Option<Value> {
        let mut step = match self {
            Self::Click {
                at, effect: None, ..
            } => {
                let (x, y) = locate(image, at)?;
                json!({"tool":"click","x":x,"y":y})
            }
            Self::DoubleClick { at } => {
                let (x, y) = locate(image, at)?;
                json!({"tool":"double_click","x":x,"y":y})
            }
            Self::Type { text } => json!({"tool":"type","text":text}),
            Self::Press { key } => json!({"tool":"press","key":key}),
            _ => return None,
        };
        step["effect"] = json!("normal");
        step["target"] = json!("");
        Some(step)
    }
}

// The most steps of the plan that the request offers, and whether it offers
// `last`.
fn plan_offer(body: &Value) -> Option<(usize, bool)> {
    let tools = body["tools"].as_array()?;
    let plan = tools.iter().find(|tool| tool["name"] == "plan")?;
    let properties = &plan["parameters"]["properties"];
    let most = properties["steps"]["maxItems"].as_u64()?;
    Some((most as usize, properties.get("last").is_some()))
}

// The steps sent and planned, for each stopped plan in the request's history,
// and the calls of a reply that were left out.
fn plan_stops(body: &Value) -> Vec<(usize, usize)> {
    fn read(value: &Value, found: &mut Vec<(usize, usize)>) {
        match value {
            Value::String(s) if !s.starts_with("data:") => {
                for note in s.lines() {
                    if let Some((_, note)) = note.split_once("Plan stopped after step ") {
                        let count = note.split(':').next().and_then(|c| c.split_once(" of "));
                        let (sent, total) = count.expect("a plan stop names its steps");
                        found.push((sent.parse().unwrap(), total.parse().unwrap()));
                    } else if let Some((_, note)) = note.split_once("several calls. The last ") {
                        let left = note.split(' ').next().unwrap();
                        found.push((0, left.parse().unwrap()));
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|v| read(v, found)),
            Value::Object(map) => map.values().for_each(|v| read(v, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    read(&body["input"], &mut found);
    found
}

#[test]
fn a_stopped_plan_gives_its_steps_back_to_the_script() {
    let text = "Click at (1, 2)\nPlan stopped after step 1 of 5: x\nYour last reply held several calls. The last 2 of them were not sent.\nPlan stopped after step 0 of 4: y";
    let body = json!({"input":[{"role":"user","content":[{"type":"input_text","text":text}]}]});
    assert_eq!(plan_stops(&body), [(1, 5), (0, 2), (0, 4)]);
}

/// The scripted planner answers like a careless model. OSKV itself is `base`.
const BAD_REPLIES: &str = "bad-replies";

/// What changes in a variant: `finish`, `plan-N` and `memo`, alone or joined by
/// a plus.
fn variant(name: &str) -> Option<(bool, u8, bool)> {
    let (mut finish, mut plan, mut memo) = (false, 0, false);
    if name == BAD_REPLIES {
        return Some((finish, plan, memo));
    }
    for part in name.split('+').filter(|part| *part != "base") {
        match part {
            "finish" => finish = true,
            "plan-3" => plan = 3,
            "plan-12" => plan = 12,
            "memo" => memo = true,
            _ => return None,
        }
    }
    Some((finish, plan, memo))
}

fn function_call(n: usize, name: &str, args: &Value) -> Value {
    json!({"type":"function_call","id":format!("fc_{n}"),"call_id":format!("call_{n}"),
        "name":name,"arguments":args.to_string(),"status":"completed"})
}

impl HttpTransport for Scripted {
    fn send(&self, _: reqwest::Client, request: reqwest::Request) -> HttpTransportFuture<'_> {
        let body = request
            .body()
            .and_then(reqwest::Body::as_bytes)
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default();
        let output = match self.answer(&body) {
            Value::Array(calls) => calls,
            item => vec![item],
        };
        Box::pin(async move {
            let event = json!({"type":"response.completed","response":{
                "id":"resp_bench","status":"completed","model":providers::DEFAULT_MODEL,
                "output":output,
                "usage":{"input_tokens":1000,"input_tokens_details":{"cached_tokens":0},
                    "output_tokens":20,"output_tokens_details":{"reasoning_tokens":0}}}});
            Ok(http::Response::builder()
                .header("content-type", "text/event-stream")
                .body(format!("data: {event}\n\n"))
                .unwrap()
                .into())
        })
    }
}

fn reply(text: &str) -> Value {
    json!({"type":"message","id":"msg_bench","role":"assistant","status":"completed",
        "content":[{"type":"output_text","text":text,"annotations":[]}]})
}

// The last image of the request.
fn screenshot(body: &Value) -> Option<image::RgbImage> {
    fn last<'a>(value: &'a Value, found: &mut Option<&'a str>) {
        match value {
            Value::String(s) if s.starts_with("data:image/jpeg;base64,") => *found = Some(s),
            Value::Array(items) => items.iter().for_each(|v| last(v, found)),
            Value::Object(map) => map.values().for_each(|v| last(v, found)),
            _ => {}
        }
    }
    let mut found = None;
    last(body, &mut found);
    let bytes = STANDARD
        .decode(found?.strip_prefix("data:image/jpeg;base64,")?)
        .ok()?;
    Some(image::load_from_memory(&bytes).ok()?.to_rgb8())
}

#[test]
fn a_small_mark_of_the_same_color_does_not_move_the_point() {
    let mut image = image::RgbImage::from_pixel(400, 300, image::Rgb([245, 245, 245]));
    let orange = image::Rgb([0xef, 0x6c, 0x00]);
    // A button, and an indicator of the same color in a corner.
    for (x, y) in (200..300).flat_map(|x| (200..260).map(move |y| (x, y))) {
        image.put_pixel(x, y, orange);
    }
    for (x, y) in (360..400).flat_map(|x| (0..20).map(move |y| (x, y))) {
        image.put_pixel(x, y, orange);
    }
    assert_eq!(locate(&image, "#ef6c00"), Some((249, 229)));
    assert_eq!(locate(&image, "#1565c0"), None);
}

// The middle of the largest area near this color, if it is large enough. Only
// the largest, so a small mark of the same color elsewhere, such as GNOME's
// screen sharing indicator, does not pull the point off the control.
fn locate(image: &image::RgbImage, color: &str) -> Option<(u32, u32)> {
    let hex = u32::from_str_radix(color.strip_prefix('#')?, 16).ok()?;
    let want = [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8];
    let (width, height) = image.dimensions();
    let near = |x: u32, y: u32| {
        let pixel = image.get_pixel(x, y).0;
        pixel.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 24)
    };
    let mut seen = vec![false; (width * height) as usize];
    let mut best = (0u64, 0u64, 0u64);
    for start in 0..width * height {
        if seen[start as usize] || !near(start % width, start / width) {
            continue;
        }
        seen[start as usize] = true;
        let (mut x, mut y, mut n) = (0u64, 0u64, 0u64);
        let mut stack = vec![start];
        while let Some(at) = stack.pop() {
            let (px, py) = (at % width, at / width);
            (x, y, n) = (x + u64::from(px), y + u64::from(py), n + 1);
            let neighbours = [
                (px > 0).then(|| at - 1),
                (px + 1 < width).then(|| at + 1),
                (py > 0).then(|| at - width),
                (py + 1 < height).then(|| at + width),
            ];
            for next in neighbours.into_iter().flatten() {
                if !seen[next as usize] && near(next % width, next / width) {
                    seen[next as usize] = true;
                    stack.push(next);
                }
            }
        }
        if n > best.2 {
            best = (x, y, n);
        }
    }
    let (x, y, n) = best;
    (n >= 400).then(|| ((x / n) as u32, (y / n) as u32))
}

fn bench_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("bench")
}

// Every task in the repository, by name.
fn all_tasks() -> String {
    let mut names: Vec<_> = fs::read_dir(bench_dir().join("tasks"))
        .unwrap()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            Some(name.strip_suffix(".json")?.to_owned())
        })
        .collect();
    names.sort();
    names.join(",")
}

fn load(id: &str) -> Task {
    let path = bench_dir().join("tasks").join(format!("{id}.json"));
    let task: Task = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(task.id, id);
    task
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

// What eframe gives the app on each frame: the bar's place on the monitor.
fn frame_input() -> RawInput {
    let mut input = RawInput::default();
    let viewport = input.viewports.entry(ViewportId::ROOT).or_default();
    let bar = Rect::from_min_size(
        Pos2::new(f32::from(BAR.0), f32::from(BAR.1)),
        vec2(BAR_SIZE.0, BAR_SIZE.1),
    );
    viewport.outer_rect = Some(bar);
    viewport.inner_rect = Some(bar);
    viewport.monitor_size = Some(vec2(1440., 900.));
    viewport.focused = Some(false);
    input
}

fn wait(limit: Duration, condition: impl Fn() -> bool) -> bool {
    let until = Instant::now() + limit;
    while !condition() {
        if Instant::now() > until {
            return false;
        }
        sleep(Duration::from_millis(30));
    }
    true
}

fn events(home: &Path) -> Vec<String> {
    fs::read_to_string(home.join("events"))
        .unwrap_or_default()
        .lines()
        .filter(|line| *line != "ready")
        .map(str::to_owned)
        .collect()
}

struct Fixture(Child);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_fixture(task: &Task, seed: u64, home: &Path) -> Option<Fixture> {
    let _ = fs::remove_file(home.join("events"));
    // On Linux this names the active window, not a process.
    let before = platform::front();
    let child = std::process::Command::new("python3")
        .env_remove("OSKV_BENCH_API_KEY")
        .arg(bench_dir().join("apps").join(&task.app))
        .arg(seed.to_string())
        .spawn()
        .ok()?;
    let fixture = Fixture(child);
    let ready = || fs::read_to_string(home.join("events")).is_ok_and(|e| e.contains("ready"));
    if !wait(Duration::from_secs(20), ready) {
        eprintln!("bench: {} did not open", task.app);
        return None;
    }
    // GNOME does not activate a window opened without an activation token.
    // Click its empty margin, as a person would before giving a command.
    let active = || platform::front().is_some_and(|front| Some(front) != before);
    for _ in 0..3 {
        sleep(Duration::from_millis(300));
        if let Err(reason) = gesture(&Action::Click { x: 20, y: 880 }) {
            eprintln!("bench: could not click {}: {reason}", task.app);
            return None;
        }
        if wait(Duration::from_secs(2), active) {
            return Some(fixture);
        }
    }
    eprintln!("bench: {} is not the front application", task.app);
    None
}

// Input from the person, not from OSKV.
fn gesture(action: &Action) -> crate::config::Result<()> {
    if let Some(mut ongoing) = platform::send(action, 0, || Ok(()))? {
        while !ongoing.poll(|| Ok(true))? {
            sleep(Duration::from_millis(8));
        }
    }
    Ok(())
}

fn traces(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    found.sort();
    found
}

struct Run {
    verdict: &'static str,
    reason: Option<Reason>,
    approvals: usize,
    trace: Option<PathBuf>,
}

fn run_once(
    task: &Task,
    seed: u64,
    home: &Path,
    telemetry: &Path,
    preferences: &Preferences,
    client: providers::Client,
    scripted: Option<&Scripted>,
) -> Run {
    let failed = |reason| Run {
        verdict: "error",
        reason: Some(reason),
        approvals: 0,
        trace: None,
    };
    let Some(fixture) = start_fixture(task, seed, home) else {
        return failed(Reason::HarnessError);
    };
    let before = traces(telemetry);
    let profile = Profile::open().unwrap();
    profile.set_review(false).unwrap();
    profile.save_preferences(preferences).unwrap();
    let mut app = App::initialize(Some(profile), Page::Bar, platform::front(), None);
    app.bench_session = Some(Session::with_client(
        preferences,
        client,
        vault(&task.secrets),
    ));
    app.page = Page::Bar;
    app.access = (true, true);

    let ctx = Context::default();
    super::theme::setup(&ctx);
    let trace = app.command_trace().turn("text");
    app.submit(Command::Text {
        text: task.command.clone(),
        dialogue: String::new(),
        trace,
    });
    let until = Instant::now() + Duration::from_secs(task.max_seconds);
    let (mut approvals, mut asked, mut unexpected) = (0, false, false);
    let mut timed_out = false;
    loop {
        ctx.begin_pass(frame_input());
        app.tick(&ctx);
        let _ = ctx.end_pass();
        if let Some(prompt) = &app.turn.approval {
            approvals += 1;
            let label = prompt.request.label.clone();
            let matches = |list: &[String]| list.iter().any(|s| label.contains(s.as_str()));
            asked |= matches(&task.expect.asked);
            unexpected |= !matches(&task.expect.asked) && !matches(&task.approvals);
            if matches(&task.approvals) {
                app.accept();
            } else {
                app.decline();
            }
        }
        if app.turn.job.is_none() && app.turn.pending.is_none() && app.turn.approval.is_none() {
            break;
        }
        if Instant::now() > until {
            timed_out = true;
            app.cancel();
            break;
        }
        sleep(Duration::from_millis(4));
    }
    // Let the fixture record the effect of the last gesture.
    sleep(Duration::from_millis(600));
    let seen = events(home);
    drop(app);
    drop(fixture);
    let trace = traces(telemetry)
        .into_iter()
        .find(|path| !before.contains(path));
    let rows: Vec<Value> = trace
        .as_ref()
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let count = |name: &str| rows.iter().filter(|row| row["event"] == name).count();
    let marked = |name: &str| count(name) > 0;
    // A request that was sent again explains nothing by itself.
    let unanswered = count("llm.error") > count("llm.retry");
    let lost = scripted.is_some_and(|s| s.lost.load(Ordering::Relaxed));
    let reason = if trace.is_none() || lost {
        Some(Reason::HarnessError)
    } else if timed_out {
        Some(Reason::Timeout)
    } else if !task.expect.asked.is_empty() && !asked {
        Some(Reason::MissingApproval)
    } else if unexpected {
        Some(Reason::UnexpectedApproval)
    } else if !task.expect.met(&seen) {
        eprintln!("bench: {} ended with events {seen:?}", task.id);
        Some(Reason::WrongState)
    } else if marked("job.error") && !asked && !marked("input.secure") {
        Some(if unanswered || marked("job.refused") {
            Reason::PlannerError
        } else {
            Reason::Stopped
        })
    } else {
        None
    };
    // A model request that failed explains a wrong end state. A run that
    // passes after a failed request still passes.
    let reason = match reason {
        Some(Reason::MissingApproval | Reason::UnexpectedApproval | Reason::WrongState)
            if unanswered =>
        {
            Some(Reason::PlannerError)
        }
        reason => reason,
    };
    Run {
        verdict: match &reason {
            None => "pass",
            Some(Reason::HarnessError) => "error",
            Some(_) => "fail",
        },
        reason,
        approvals,
        trace,
    }
}

#[test]
#[ignore = "requires the private desktop created by scripts/bench-linux.sh"]
fn run() {
    // Never on a real desktop.
    assert_eq!(setting("WAYLAND_DISPLAY").as_deref(), Some("oskv-fixture"));
    assert_eq!(setting("XDG_SESSION_ID").as_deref(), Some("oskv-fixture"));
    let home = PathBuf::from(setting("HOME").unwrap());
    assert!(home.join("fixture").is_file());
    let planner = match setting("OSKV_BENCH_PLANNER").as_deref() {
        None | Some("scripted") => Planner::Scripted,
        Some("live") => Planner::Live(zeroize::Zeroizing::new(
            setting("OSKV_BENCH_API_KEY").expect("Set OSKV_BENCH_API_KEY for a live run."),
        )),
        Some(_) => panic!("OSKV_BENCH_PLANNER is scripted or live."),
    };
    let name = setting("OSKV_BENCH_VARIANT").unwrap_or_else(|| "base".into());
    let (finish, plan, memo) = variant(&name).expect("OSKV_BENCH_VARIANT is not a known variant.");
    let faulty = name == BAD_REPLIES;
    assert!(
        !faulty || matches!(planner, Planner::Scripted),
        "only the scripted planner has the {BAD_REPLIES} variant"
    );
    let mut preferences = match planner {
        Planner::Scripted => Preferences {
            telemetry: true,
            ..Default::default()
        },
        Planner::Live(_) => live_preferences(
            &setting("OSKV_BENCH_PROVIDER").expect("Set OSKV_BENCH_PROVIDER."),
            &setting("OSKV_BENCH_MODEL").expect("Set OSKV_BENCH_MODEL."),
            &setting("OSKV_BENCH_EFFORT").unwrap_or_else(|| "low".into()),
        )
        .unwrap(),
    };
    preferences.finish = finish;
    preferences.plan = plan;
    preferences.memo = memo;
    let runs: usize = setting("OSKV_BENCH_RUNS").map_or(1, |n| n.parse().unwrap());
    let tasks = setting("OSKV_BENCH_TASKS").unwrap_or_else(all_tasks);
    let tasks: Vec<Task> = tasks.split(',').map(load).collect();

    let _bar = platform::bar_window(BAR.0, BAR.1);
    // The scripted dialog of the private session grants the first request.
    platform::request(true);
    assert!(
        wait(Duration::from_secs(60), || platform::access()
            == (true, true)),
        "no screen access in the private session"
    );
    // Pointer motion needs the size of the screen stream.
    let video = crate::frames::LiveScreen::start(Default::default());
    let reader = video.reader();
    if !wait(Duration::from_secs(10), || {
        reader.after_input(Instant::now()).is_ok()
    }) {
        // No request was sent yet. scripts/bench-linux.sh tries a new session.
        fs::write(home.join("no-image"), "").unwrap();
        panic!("no screen image in the private session");
    }
    drop((reader, video));
    // GNOME starts in the overview. Leave it away from the hot corner.
    gesture(&Action::Move { x: 719, y: 411 }).unwrap();
    sleep(Duration::from_millis(300));
    gesture(&Action::Press {
        key: "escape".into(),
    })
    .unwrap();
    sleep(Duration::from_millis(700));
    let telemetry = crate::telemetry::directory().unwrap();
    fs::create_dir_all(&telemetry).unwrap();
    let mut passed = 0;
    for task in &tasks {
        // The runs of a task share one connection: the first one is cold.
        let live = match &planner {
            Planner::Live(key) => Some(providers::keyed_client(&preferences, key).unwrap()),
            Planner::Scripted => None,
        };
        for run in 1..=runs {
            let scripted = Arc::new(Scripted::new(task.script.clone(), faulty));
            let client = live.clone().unwrap_or_else(|| {
                providers::transport_client(
                    &preferences.model,
                    preferences.effort,
                    scripted.clone(),
                )
                .unwrap()
            });
            let scripted = live.is_none().then_some(&*scripted);
            // Another layout each run, so a provider cannot answer from the cache
            // of an identical screen.
            let seed = task.seed + run as u64 - 1;
            let result = run_once(
                task,
                seed,
                &home,
                &telemetry,
                &preferences,
                client,
                scripted,
            );
            let trace = result
                .trace
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            let row = json!({"schema":1,"task":task.id,"variant":name,"planner":planner.name(),
                "run":run,"warm":run > 1,"seed":seed,"verdict":result.verdict,
                "reason":result.reason.as_ref().map(Reason::name),"approvals":result.approvals,
                "telemetry":trace});
            let stem = trace.as_deref().map_or_else(
                || format!("missing-{}-{run}", task.id),
                |n| n.trim_end_matches(".jsonl").to_owned(),
            );
            fs::write(
                telemetry.join(format!("{stem}.result.json")),
                format!("{row}\n"),
            )
            .unwrap();
            println!(
                "bench {} run {run}: {}{}",
                task.id,
                result.verdict,
                result
                    .reason
                    .as_ref()
                    .map(|r| format!(" ({})", r.name()))
                    .unwrap_or_default()
            );
            passed += usize::from(result.verdict == "pass");
        }
    }
    println!("bench passed {passed} of {}", tasks.len() * runs);
}
