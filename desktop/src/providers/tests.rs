//! Exercise the planner with RoomKit provider transports.
mod native;
use super::*;
use crate::planner::{Command, Decision, Planner};
use roomkit_providers_openai::{HttpTransport, HttpTransportFuture, TokenError, TokenFuture};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn expected_instructions() -> String {
    let hint = crate::planner::DESKTOP_HINT;
    #[cfg(target_os = "linux")]
    assert!(hint.contains("Linux") && hint.contains("Control modifier"));
    #[cfg(target_os = "macos")]
    assert!(hint.contains("macOS") && hint.contains("cmd for Command"));
    #[cfg(target_os = "windows")]
    assert!(hint.contains("Windows") && hint.contains("Control modifier"));
    format!(
        "{}\nResponse language code is {}.{hint}",
        include_str!("../prompt.txt"),
        crate::i18n::language()
    )
}

#[test]
fn concurrent_voice_workers_share_one_connection_including_denial() {
    use std::{sync::Barrier, thread};
    let opens = AtomicUsize::new(0);
    for denied in [true, false] {
        let session = Session::new(&Preferences::default());
        let barrier = Barrier::new(8);
        let worker = || {
            barrier.wait();
            session.connect_with(|_| {
                opens.fetch_add(1, Ordering::SeqCst);
                if denied {
                    return Err("denied");
                }
                let _enter = crate::runtime().enter();
                let client = OpenAi::with_transport(
                    OpenAiConfig::new("fixture-token", "example/model"),
                    Arc::new(CompatibleServer::default()),
                )
                .unwrap();
                Ok(Client::new(Arc::new(client), Access::Api))
            })
        };
        let replies = thread::scope(|scope| {
            let workers = (0..8).map(|_| scope.spawn(worker)).collect::<Vec<_>>();
            workers
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(opens.load(Ordering::SeqCst), if denied { 1 } else { 2 });
        // A later worker in the same call must not retry a refused lookup.
        let next = session.connect_with(|_| panic!("unexpected second lookup"));
        if denied {
            assert!(
                replies
                    .iter()
                    .chain([&next])
                    .all(|r| matches!(r, Err("denied")))
            );
        } else {
            let Ok(Client {
                provider: shared,
                access: Access::Api,
                ..
            }) = next
            else {
                panic!()
            };
            for reply in replies {
                let Ok(Client {
                    provider: client,
                    access: Access::Api,
                    ..
                }) = reply
                else {
                    panic!()
                };
                assert!(Arc::ptr_eq(&shared, &client));
            }
        }
    }
}

#[derive(Default)]
struct Rotating(AtomicUsize);

impl TokenSource for Rotating {
    fn token(&self) -> TokenFuture<'_> {
        let n = self.0.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            if n >= 2 {
                Err(TokenError::SignInRequired)
            } else {
                Ok(format!("fixture-{n}"))
            }
        })
    }
}

#[derive(Default)]
struct Responses {
    calls: AtomicUsize,
    api_key: bool,
}

impl HttpTransport for Responses {
    fn send(&self, _: reqwest::Client, request: reqwest::Request) -> HttpTransportFuture<'_> {
        Box::pin(async move {
            let round = self.calls.fetch_add(1, Ordering::Relaxed);
            assert_eq!(
                request.url().as_str(),
                "https://api.openai.com/v1/responses"
            );
            assert_eq!(
                request.headers()["authorization"],
                if self.api_key {
                    "Bearer fixture-key".to_owned()
                } else {
                    format!("Bearer fixture-{round}")
                }
            );
            let bytes = request.body().unwrap().as_bytes().unwrap();
            let body: Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(body["model"], DEFAULT_MODEL);
            assert_eq!(
                body["reasoning"]["effort"],
                if self.api_key { "high" } else { "low" }
            );
            assert_eq!(body["stream"], true);
            assert_eq!(body["store"], false);
            assert_eq!(body["parallel_tool_calls"], false);
            assert_eq!(body["instructions"], expected_instructions());
            let tools = if self.api_key {
                &body["tools"]
            } else {
                assert_eq!(body["tools"][0]["name"], "functions");
                &body["tools"][0]["tools"]
            };
            assert!(
                tools
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|t| t["name"] != "computer_use")
            );
            let gesture = ["right_click", "long_press"][round];
            assert!(
                tools
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["name"] == gesture && t["strict"] == true)
            );
            let args = json!({"x":2,"y":3,"effect":"normal","target":""});
            let mut event = json!({"type":"response.completed","response":{
                "id":"resp_test","status":"completed","model":DEFAULT_MODEL,
                "output":[{"type":"function_call","id":"fc_test","call_id":"test",
                    "namespace":"functions","name":gesture,"arguments":args.to_string(),"status":"completed"}],
                "usage":{"input_tokens":12,"input_tokens_details":{"cached_tokens":8},
                    "output_tokens":5,"output_tokens_details":{"reasoning_tokens":2}}
            }});
            if self.api_key {
                event["response"]["output"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("namespace");
            }
            Ok(http::Response::builder()
                .header("content-type", "text/event-stream")
                .body(format!("data: {event}\n\n"))
                .unwrap()
                .into())
        })
    }
}

#[test]
fn plan_usage_resolves_each_token_and_never_reads_or_falls_back_to_a_key() {
    let transport = Arc::new(Responses::default());
    let config = configuration(DEFAULT_MODEL, Some(Arc::new(Rotating::default())), || {
        panic!("unexpected API key lookup")
    })
    .unwrap();
    assert!(config.api_key.is_empty());
    let client = {
        let _enter = crate::runtime().enter();
        OpenAi::with_transport(config, transport.clone()).unwrap()
    };
    let logs = tempfile::tempdir().unwrap();
    let recording = crate::telemetry::Recording::in_dir(logs.path(), Default::default()).unwrap();
    let planner = Planner::new(
        Client::new(Arc::new(client), Access::ChatGpt),
        Command::Text {
            text: "Open the menu".into(),
            dialogue: String::new(),
            trace: recording.trace.turn("text"),
        },
    );
    let frame = image::RgbImage::new(12, 12);
    let decide = || planner.decide(&frame, |_| Ok(()));
    for expected in ["right_click", "long_press"] {
        let Decision::Act(_, actions, _) = decide().unwrap() else {
            panic!()
        };
        assert_eq!(actions[0].kind(), expected);
    }
    assert!(decide().is_err());
    assert_eq!(transport.calls.load(Ordering::Relaxed), 2);
    drop(recording);
    let rows = crate::telemetry::read_test_session(logs.path());
    let events = |name: &str| {
        rows.iter()
            .filter(|r| r["event"] == name)
            .cloned()
            .collect::<Vec<_>>()
    };
    let samples = events("llm.usage");
    assert_eq!(samples.len(), 3);
    let sample = &samples[0]["usage"];
    assert_eq!(sample["model"], DEFAULT_MODEL);
    assert_eq!(sample["access"], "chat_gpt");
    // The fixture server checks that this effort is the one sent.
    assert!(samples.iter().all(|s| s["usage"]["effort"] == "low"));
    assert_eq!(sample["input_tokens"], 4);
    assert_eq!(sample["cache_read_input_tokens"], 8);
    assert_eq!(sample["output_tokens"], 5);
    assert!((sample["estimated_usd"].as_f64().unwrap() - 0.0000294).abs() < 1e-12);
    assert_eq!(samples[2]["usage"]["reported"], false);
    assert!(samples[2]["usage"]["estimated_usd"].is_null());
    let tools = events("llm.first_tool");
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["turn"], tools[1]["turn"]);
    assert_ne!(tools[0]["request"], tools[1]["request"]);
    assert_eq!(events("llm").len(), 3);
    assert_eq!(events("llm.error").len(), 1);
    assert!(events("input.sent").is_empty());
    for private in [
        "Open the menu",
        "fixture-",
        "resp_test",
        "fc_test",
        "error_message",
    ] {
        assert!(!format!("{rows:?}").contains(private));
    }
}

#[test]
fn api_key_mode_still_uses_the_same_responses_planner() {
    let config =
        configuration(DEFAULT_MODEL, None, || Ok("fixture-key".to_owned().into())).unwrap();
    assert_eq!(config.api_key, "fixture-key");
    assert!(config.token_source.is_none());
    assert_eq!(config.api, OpenAiApi::Responses);
    assert!(config.vision);
    let client = {
        let _enter = crate::runtime().enter();
        OpenAi::with_transport(
            config,
            Arc::new(Responses {
                api_key: true,
                ..Default::default()
            }),
        )
        .unwrap()
    };
    let logs = tempfile::tempdir().unwrap();
    let recording = crate::telemetry::Recording::in_dir(logs.path(), Default::default()).unwrap();
    let planner = Planner::new(
        Client::new(Arc::new(client), Access::Api).with_effort(Effort::High),
        Command::Text {
            text: "Open the menu".into(),
            dialogue: String::new(),
            trace: recording.trace.turn("text"),
        },
    );
    let frame = image::RgbImage::new(12, 12);
    assert!(
        matches!(planner.decide(&frame, |_| Ok(())), Ok(Decision::Act(_, actions, _)) if actions[0].kind()=="right_click")
    );
    drop(recording);
    let rows = crate::telemetry::read_test_session(logs.path());
    let usage = rows.iter().find(|r| r["event"] == "llm.usage").unwrap();
    // The fixture server checks that the request asked for high effort.
    assert_eq!(usage["usage"]["effort"], "high");
}

#[test]
#[ignore = "queries the public OpenRouter catalogue without credentials or images"]
fn openrouter_public_catalogue() {
    let profile = Preset::OpenRouter.connection();
    let models = list_connection_models(&profile, Some(Secret::default())).unwrap();
    assert!(!models.is_empty());
    assert!(models.windows(2).all(|pair| pair[0].id < pair[1].id));
}

#[derive(Default)]
struct CompatibleServer {
    endpoint: &'static str,
    round: AtomicUsize,
}

impl HttpTransport for CompatibleServer {
    fn send(&self, _: reqwest::Client, req: reqwest::Request) -> HttpTransportFuture<'_> {
        Box::pin(async move {
            assert_eq!(req.headers()["authorization"], "Bearer test-provider-token");
            let route = req.url().as_str().strip_prefix(self.endpoint).unwrap();
            let (mime, body) = match (req.method().as_str(), route) {
                ("GET", "/models") => {
                    assert!(
                        req.body()
                            .is_none_or(|body| body.as_bytes().is_some_and(<[u8]>::is_empty))
                    );
                    ("application/json", json!({"data":[
                        {"id":"org/flash:online","name":"Flash","architecture":{"input_modalities":["text","image"]}},
                        {"id":"org/text","architecture":{"input_modalities":["text"]}},
                        {"id":"org/old","deprecated":true},
                        {"id":"~org/other"},
                        {"id":"sk-private"},
                        {"id":"org/flash:online","name":"Flash","supports_vision":true}
                    ]}).to_string())
                }
                ("POST", "/chat/completions") => {
                    let body: Value =
                        serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
                    assert_eq!(body["model"], "org/flash:online");
                    assert_eq!(body["stream_options"]["include_usage"], true);
                    assert_eq!(body["stream"], true);
                    assert_eq!(body["parallel_tool_calls"], false);
                    assert_eq!(body["messages"][0]["role"], "system");
                    assert_eq!(body["messages"][0]["content"], expected_instructions());
                    let input = body["messages"][1]["content"].as_array().unwrap();
                    assert!(input.iter().any(|p| {
                        p["image_url"]["url"]
                            .as_str()
                            .is_some_and(|v| v.starts_with("data:image/jpeg;base64,"))
                    }));
                    let tools = body["tools"].as_array().unwrap();
                    assert!(tools.iter().all(
                        |t| t["type"] == "function" && t["function"]["name"] != "computer_use"
                    ));
                    for name in ["press", "type", "double_click"] {
                        assert!(tools.iter().any(|t| t["function"]["name"] == name));
                    }
                    let round = self.round.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(input[0]["text"], "Open the calculator");
                    let history = input[1]["text"].as_str().unwrap();
                    assert!(history.contains("14 × 14"));
                    assert_eq!(history.contains("cmd+space"), round >= 1);
                    assert_eq!(history.contains("Calculatrice"), round >= 2);
                    let (name, mut args) = match round {
                        0 => ("press", json!({"key":"cmd+space"})),
                        1 => ("type", json!({"text":"Calculatrice"})),
                        2 => ("double_click", json!({"x":4,"y":3})),
                        _ => panic!("unexpected round"),
                    };
                    args["effect"] = "normal".into();
                    args["target"] = "".into();
                    let call = json!({"index":0,"id":format!("call_{round}"),"type":"function","function":{"name":name,"arguments":args.to_string()}});
                    let delta = json!({"choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[call]},"finish_reason":null}]});
                    let done =
                        json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]});
                    // Some compatible servers omit usage even when requested.
                    let usage = json!({"choices":[],"usage":{
                        "prompt_tokens":14,"prompt_tokens_details":{"cached_tokens":6},
                        "completion_tokens":3
                    }});
                    let mut stream = format!("data: {delta}\n\ndata: {done}\n\n");
                    if round != 2 {
                        stream.push_str(&format!("data: {usage}\n\n"));
                    }
                    stream.push_str("data: [DONE]\n\n");
                    ("text/event-stream", stream)
                }
                _ => panic!("unexpected provider route"),
            };
            Ok(http::Response::builder()
                .header("content-type", mime)
                .body(body)
                .unwrap()
                .into())
        })
    }
}

#[test]
fn compatible_endpoint_lists_models_and_streams_standard_gestures() {
    check_chat_completions(
        Connection {
            url: "https://example.org/prefix/v1/".into(),
            ..Default::default()
        },
        "https://example.org/prefix/v1",
    );
}

#[test]
fn openrouter_uses_the_same_planner_and_a_fixed_chat_completions_endpoint() {
    check_chat_completions(
        Preset::OpenRouter.connection(),
        "https://openrouter.ai/api/v1",
    );
}

fn check_chat_completions(mut profile: Connection, endpoint: &'static str) {
    profile.model = "org/flash:online".into();
    let config = compatible_config(&profile, "test-provider-token").unwrap();
    assert_eq!(config.api, OpenAiApi::ChatCompletions);
    assert!(config.token_source.is_none());
    let known = profile.preset.is_some();
    assert_eq!(config.max_tokens, Some(if known { 16_000 } else { 1024 }));
    let client = {
        let _enter = crate::runtime().enter();
        OpenAi::with_transport(
            config,
            Arc::new(CompatibleServer {
                endpoint,
                ..Default::default()
            }),
        )
        .unwrap()
    };
    let cards = crate::runtime().block_on(client.list_models()).unwrap();
    assert!(
        catalog::planning_models(Some(&profile), cards.clone(), false)
            .iter()
            .any(|m| m.id == "org/text")
    );
    let models = catalog::planning_models(Some(&profile), cards, true);
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["org/flash:online", "~org/other"]
    );
    assert_eq!(models[0].name, "Flash");
    use crate::action::Action;
    let logs = tempfile::tempdir().unwrap();
    let recording = crate::telemetry::Recording::in_dir(logs.path(), Default::default()).unwrap();
    let mut planner = Planner::new(
        Adapter::Chat(client).into_client(),
        Command::Transcript {
            text: "Open the calculator".into(),
            trace: recording.trace.turn("speech.start"),
            receipts: vec![],
            dialogue: String::new(),
        },
    );
    let frame = image::RgbImage::new(14, 14);
    for expected in [
        Action::Press {
            key: "cmd+space".into(),
        },
        Action::Type {
            text: "Calculatrice".into(),
        },
        Action::DoubleClick { x: 4, y: 3 },
    ] {
        let Decision::Act(_, actions, _) = planner.decide(&frame, |_| Ok(())).unwrap() else {
            panic!()
        };
        assert_eq!(actions, [expected]);
        actions[0].validate(frame.dimensions()).unwrap();
        planner.record(&actions[0]);
    }
    drop(recording);
    let rows = crate::telemetry::read_test_session(logs.path());
    let count = |name: &str| rows.iter().filter(|r| r["event"] == name).count();
    for event in ["llm.full", "llm", "llm.first_tool", "llm.proposal"] {
        assert_eq!(count(event), 3, "{event}");
    }
    assert_eq!(count("input.sent"), 0);
    let samples = rows
        .iter()
        .filter_map(|r| r.get("usage"))
        .collect::<Vec<_>>();
    assert_eq!(samples.len(), 3);
    for sample in &samples {
        assert_eq!(sample["model"], profile.model);
        assert_eq!(sample["access"], "api");
        assert!(sample["estimated_usd"].is_null());
    }
    assert_eq!(samples[0]["input_tokens"], 8);
    assert_eq!(samples[0]["cache_read_input_tokens"], 6);
    assert_eq!(samples[0]["output_tokens"], 3);
    assert_eq!(samples[1]["reported"], true);
    assert_eq!(samples[2]["reported"], false);
    let data = format!("{rows:?}");
    for private in [
        "Open the calculator",
        "cmd+space",
        "Calculatrice",
        "test-provider-token",
        "example.org",
        "data:image",
    ] {
        assert!(!data.contains(private));
    }
}

struct Conversation {
    voice: bool,
    unsolicited_click: bool,
}

impl HttpTransport for Conversation {
    fn send(&self, _: reqwest::Client, request: reqwest::Request) -> HttpTransportFuture<'_> {
        Box::pin(async move {
            let body: Value =
                serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
            let input = body["input"].to_string();
            assert!(input.contains("What is the capital?"));
            assert!(input.contains("Keep it short"));
            assert!(!input.contains("input_image") && !input.contains("data:image"));
            assert!(!input.contains("private receipt"));
            assert_eq!(body["store"], false);
            assert_eq!(body["stream"], true);
            let tools = body["tools"].as_array().unwrap();
            assert!(input.contains("Canada"));
            if self.voice {
                assert_eq!(tools.len(), 1);
                assert_eq!(tools[0]["name"], "end_voice_session");
            } else {
                assert!(tools.is_empty());
            }
            let output = if self.unsolicited_click {
                json!({"type":"function_call","id":"fc_test","call_id":"test",
                    "name":"click","arguments":"{}","status":"completed"})
            } else {
                json!({"type":"message","id":"msg","role":"assistant","status":"completed",
                    "content":[{"type":"output_text","text":"Ottawa.","annotations":[]}]})
            };
            let event = json!({"type":"response.completed","response":{
                "id":"resp_test","status":"completed","model":DEFAULT_MODEL,
                "output":[output],"usage":{"input_tokens":12,"output_tokens":5}
            }});
            let mut data = String::new();
            if !self.unsolicited_click {
                for delta in ["Otta", "wa."] {
                    let part = json!({"type":"response.output_text.delta","item_id":"msg",
                        "output_index":0,"content_index":0,"delta":delta});
                    data.push_str(&format!("data: {part}\n\n"));
                }
            }
            data.push_str(&format!("data: {event}\n\n"));
            Ok(http::Response::builder()
                .header("content-type", "text/event-stream")
                .body(data)
                .unwrap()
                .into())
        })
    }
}

#[test]
fn conversation_streams_typed_and_spoken_replies_without_desktop_tools_or_images() {
    use crate::session::{Event, Job, Outcome};
    for (voice, unsolicited_click) in [(false, false), (true, false), (true, true)] {
        let job = Job::conversation(move || {
            let config =
                configuration(DEFAULT_MODEL, None, || Ok("fixture-key".to_owned().into()))?;
            let _enter = crate::runtime().enter();
            let transport = Arc::new(Conversation {
                voice,
                unsolicited_click,
            });
            let client = OpenAi::with_transport(config, transport).unwrap();
            let text = "What is the capital?".to_string();
            let command = if voice {
                Command::Transcript {
                    text,
                    receipts: vec!["private receipt".into()],
                    dialogue: "Canada".into(),
                    trace: Default::default(),
                }
            } else {
                Command::Text {
                    text,
                    dialogue: "Canada".into(),
                    trace: Default::default(),
                }
            };
            Ok(
                Planner::new(Client::new(Arc::new(client), Access::Api), command)
                    .with_preferences("Keep it short".into()),
            )
        });
        let mut streamed = String::new();
        loop {
            match job.events.recv_timeout(Duration::from_secs(5)).unwrap() {
                Event::Text(delta) => streamed.push_str(&delta),
                Event::Finished(Ok(Outcome::Reply(answer))) if !unsolicited_click => {
                    assert_eq!(streamed, "Ottawa.");
                    assert_eq!(answer, streamed);
                    break;
                }
                Event::Finished(Err(_)) if unsolicited_click => break,
                _ => panic!("unexpected conversation event"),
            }
        }
    }
}

/// A provider that fails its first requests, then answers.
struct Flaky {
    failures: usize,
    failure: u16,
    calls: Arc<AtomicUsize>,
}

impl HttpTransport for Flaky {
    fn send(&self, _: reqwest::Client, _: reqwest::Request) -> HttpTransportFuture<'_> {
        Box::pin(async move {
            if self.calls.fetch_add(1, Ordering::SeqCst) < self.failures {
                return Ok(http::Response::builder()
                    .status(self.failure)
                    .body(json!({"error":{"message":"private detail"}}).to_string())
                    .unwrap()
                    .into());
            }
            let done = json!({"type":"response.completed","response":{
                "id":"resp_test","status":"completed","model":DEFAULT_MODEL,
                "output":[{"type":"message","id":"msg","role":"assistant","status":"completed",
                    "content":[{"type":"output_text","text":"Ready.","annotations":[]}]}],
                "usage":{"input_tokens":12,"output_tokens":5}
            }});
            let part = json!({"type":"response.output_text.delta","item_id":"msg",
                "output_index":0,"content_index":0,"delta":"Ready."});
            Ok(http::Response::builder()
                .header("content-type", "text/event-stream")
                .body(format!("data: {part}\n\ndata: {done}\n\n"))
                .unwrap()
                .into())
        })
    }
}

fn flaky(failures: usize, failure: u16) -> (Client, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let config =
        configuration(DEFAULT_MODEL, None, || Ok("fixture-key".to_owned().into())).unwrap();
    let transport = Arc::new(Flaky {
        failures,
        failure,
        calls: calls.clone(),
    });
    let _enter = crate::runtime().enter();
    let provider = OpenAi::with_transport(config, transport).unwrap();
    (Client::new(Arc::new(provider), Access::Api), calls)
}

fn local_client(port: u16) -> Client {
    let profile = Connection {
        url: format!("http://127.0.0.1:{port}/v1"),
        model: "example/model".into(),
        ..Default::default()
    };
    let provider = client(compatible_config(&profile, "unused").unwrap()).unwrap();
    Client::new(Arc::new(provider), Access::Api)
}

/// A real server that drops the connection in the middle of its first reply.
fn cutting_server() -> Client {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for cut in [true, false] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                let line = line.trim().to_ascii_lowercase();
                if let Some(value) = line.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if line.is_empty() {
                    break;
                }
            }
            request.read_exact(&mut vec![0; length]).unwrap();
            let part = |text: &str, reason: Value| {
                let delta = json!({"choices":[{"index":0,"delta":{"content":text},
                    "finish_reason":reason}]});
                format!("data: {delta}\n\n")
            };
            let (body, missing) = if cut {
                (part("Rea", Value::Null), 100)
            } else {
                let end = part("Ready.", "stop".into());
                (format!("{end}data: [DONE]\n\n"), 0)
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len() + missing
            )
            .unwrap();
        }
    });
    local_client(port)
}

fn text_planner(client: Client, trace: crate::telemetry::Trace) -> Planner {
    let command = Command::Text {
        text: "Ready?".into(),
        dialogue: String::new(),
        trace,
    };
    Planner::new(client, command)
}

#[test]
fn only_a_failure_that_can_pass_lets_the_request_go_again() {
    let screen = image::RgbImage::new(12, 12);
    for (failure, passes) in [
        (429, true),
        (503, true),
        (529, true),
        (400, false),
        (401, false),
        (403, false),
        (404, false),
    ] {
        let (client, calls) = flaky(1, failure);
        let decision = text_planner(client, Default::default()).decide(&screen, |_| Ok(()));
        // The planner sends one request. Its caller decides whether to ask again.
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let lost = matches!(decision, Ok(Decision::Lost(_)));
        assert_eq!((lost, decision.is_err()), (passes, !passes), "{failure}");
        // The full request already follows a preview.
        let (client, _) = flaky(1, failure);
        let trace = crate::telemetry::Trace::default().request("llm.preview");
        let preview = text_planner(client, trace).live_decision(&screen, Duration::from_secs(5));
        assert!(preview.is_err(), "{failure}");
    }
}

#[test]
fn a_provider_that_cannot_be_reached_can_be_asked_again() {
    // Nothing listens on this port once the listener is closed.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let planner = text_planner(local_client(port), Default::default());
    let decision = planner.decide(&image::RgbImage::new(12, 12), |_| Ok(()));
    assert!(matches!(decision, Ok(Decision::Lost(_))));
}

#[test]
fn a_conversation_asks_again_twice_and_shows_one_reply() {
    use crate::session::{Event, Job, Outcome};
    let run = |client: Client| {
        let job = Job::conversation(move || Ok(text_planner(client, Default::default())));
        let (mut shown, mut cleared) = (String::new(), vec![]);
        loop {
            match job.events.recv_timeout(Duration::from_secs(5)).unwrap() {
                Event::Text(delta) => shown.push_str(&delta),
                Event::ClearText => cleared.push(std::mem::take(&mut shown)),
                Event::Finished(result) => break (shown, cleared, result),
                _ => panic!("unexpected conversation event"),
            }
        }
    };
    // The start of a reply that was cut does not stay before the next one.
    let (shown, cleared, result) = run(cutting_server());
    assert!(matches!(result, Ok(Outcome::Reply(text)) if text == "Ready."));
    assert_eq!(
        (shown.as_str(), cleared),
        ("Ready.", vec!["Rea".to_owned()])
    );
    let (client, calls) = flaky(2, 503);
    let (shown, _, result) = run(client);
    assert!(matches!(result, Ok(Outcome::Reply(_))) && shown == "Ready.");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    for (failure, expected) in [(503, 3), (401, 1)] {
        let (client, calls) = flaky(9, failure);
        assert!(run(client).2.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), expected, "{failure}");
    }
}
