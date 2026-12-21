//! Exercise the actual planner and RoomKit Responses encoding without a network.
use super::*;
use crate::planner::{Command, Decision, Planner};
use roomkit_providers_openai::{HttpTransport, HttpTransportFuture, TokenError, TokenFuture};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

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
struct Responses(AtomicUsize);

impl HttpTransport for Responses {
    fn send(&self, _: reqwest::Client, request: reqwest::Request) -> HttpTransportFuture<'_> {
        Box::pin(async move {
            let round = self.0.fetch_add(1, Ordering::Relaxed);
            assert_eq!(
                request.url().as_str(),
                "https://api.openai.com/v1/responses"
            );
            assert_eq!(
                request.headers()["authorization"],
                format!("Bearer fixture-{round}")
            );
            let bytes = request.body().unwrap().as_bytes().unwrap();
            let body: Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(body["model"], DEFAULT_MODEL);
            assert_eq!(body["stream"], true);
            assert_eq!(body["store"], false);
            assert_eq!(body["parallel_tool_calls"], false);
            let tool = &body["tools"][0];
            assert_eq!(tool["name"], "functions");
            let gesture = ["right_click", "long_press"][round];
            assert!(
                tool["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["name"] == gesture && t["strict"] == true)
            );
            let args = json!({"x":2,"y":3,"effect":"normal","target":""});
            let event = json!({"type":"response.completed","response":{
                "id":"resp_test","status":"completed","model":DEFAULT_MODEL,
                "output":[{"type":"function_call","id":"fc_test","call_id":"test",
                    "namespace":"functions","name":gesture,"arguments":args.to_string(),"status":"completed"}],
                "usage":{"input_tokens":12,"input_tokens_details":{"cached_tokens":8},
                    "output_tokens":5,"output_tokens_details":{"reasoning_tokens":2}}
            }});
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
    let recording = crate::telemetry::Recording::in_dir(logs.path()).unwrap();
    let planner = Planner::new(
        (Arc::new(client), crate::usage::Access::ChatGpt),
        Command::Text("Open the menu".into(), recording.trace.turn("text")),
    );
    let frame = image::RgbImage::new(12, 12);
    let decide = || planner.decide(&frame, |_| Ok(()));
    for expected in ["right_click", "long_press"] {
        let Decision::Act(_, actions) = decide().unwrap() else {
            panic!()
        };
        assert_eq!(actions[0].kind(), expected);
    }
    assert!(decide().is_err());
    assert_eq!(transport.0.load(Ordering::Relaxed), 2);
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
            if self.voice {
                assert!(input.contains("Canada"));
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
                Command::Text(text, Default::default())
            };
            Ok(
                Planner::new((Arc::new(client), crate::usage::Access::Api), command)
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
