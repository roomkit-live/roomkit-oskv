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
                "usage":{"input_tokens":12,"output_tokens":5}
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
    let planner = Planner::new(Arc::new(client), Command::Text("Open the menu".into()));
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
