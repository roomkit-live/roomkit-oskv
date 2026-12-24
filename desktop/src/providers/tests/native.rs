//! Exercise discovery and the desktop planner against the native wire formats.
use super::*;
use crate::action::Action;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

fn exchange(server: &TcpListener, path: &str, header: &str, mime: &str, reply: &str) -> String {
    let (mut socket, _) = server.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&mut socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut headers).unwrap() > 0);
    }
    assert!(headers.starts_with(path), "{headers}");
    let headers = headers.to_ascii_lowercase();
    assert!(headers.contains(&format!("{header}: fixture-key")));
    let length = headers
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .unwrap_or("0")
        .parse()
        .unwrap();
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).unwrap();
    write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    String::from_utf8(bytes).unwrap()
}

// The size of the image in a request, wherever the provider puts it.
fn image_size(body: &str) -> (u32, u32) {
    fn longest(value: &Value) -> &str {
        let texts: Vec<_> = match value {
            Value::String(text) => return text,
            Value::Array(items) => items.iter().map(longest).collect(),
            Value::Object(fields) => fields.values().map(longest).collect(),
            _ => vec![],
        };
        texts
            .into_iter()
            .max_by_key(|text| text.len())
            .unwrap_or("")
    }
    let body: Value = serde_json::from_str(body).unwrap();
    let image = STANDARD.decode(longest(&body)).unwrap();
    let image = image::load_from_memory(&image).unwrap();
    (image.width(), image.height())
}

// The reply names the point (4, 3) of the image that the provider keeps.
fn replay(
    preset: Preset,
    model: &str,
    header: &'static str,
    list: &'static str,
    post: &'static str,
    models: Value,
    stream: String,
) {
    // Claude would resize a larger image and answer for its own copy.
    let (kept, (x, y)) = match preset {
        Preset::Anthropic => ((1456, 819), (11, 9)),
        _ => ((3840, 2160), (4, 3)),
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let profile = preset.connection();
    // Discovery runs before a model has been chosen.
    let local = |profile: &Connection| match Adapter::new(profile, "fixture-key").unwrap() {
        Adapter::Anthropic(p) => Adapter::Anthropic(p.replaying(addr, 0.).unwrap().0),
        Adapter::Gemini(p) => Adapter::Gemini(p.replaying(addr, 0.).unwrap().0),
        Adapter::Chat(_) => panic!("expected native API"),
    };
    let worker = std::thread::spawn(move || {
        let body = exchange(
            &server,
            list,
            header,
            "application/json",
            &models.to_string(),
        );
        assert!(body.is_empty());
        let body = exchange(&server, post, header, "text/event-stream", &stream);
        assert!(body.contains("image/jpeg"));
        assert!(body.contains("double_click"));
        assert!(body.contains("Open this folder"));
        assert!(!body.contains("fixture-key"));
        // A drawing needs more than the 1024 tokens of the adapters.
        assert!(body.contains(":16000"));
        assert_eq!(image_size(&body), kept);
        assert!(body.contains(&format!("Current screen {} × {}", kept.0, kept.1)));
        // The model reads about its past gesture where it sees it.
        assert!(body.contains("(4, 3)"));
        // Gemini has no such option.
        let single = body.contains(r#""disable_parallel_tool_use":true"#);
        assert_eq!(single, post == "POST /v1/messages");
        // Claude keeps all but the message with the image, which changes.
        if single {
            let body: Value = serde_json::from_str(&body).unwrap();
            let kept = |part: &Value| part.to_string().contains("cache_control");
            assert!(kept(&body["tools"]) && kept(&body["system"]));
            let messages = body["messages"].as_array().unwrap();
            assert!(messages[0].to_string().contains("Be brief"));
            assert_eq!(messages.iter().map(kept).collect::<Vec<_>>(), [true, false]);
        }
    });
    let cards = crate::runtime()
        .block_on(local(&profile).list_models())
        .unwrap();
    let choices = catalog::planning_models(Some(&profile), cards, true);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].id, model);
    let selected = Connection {
        model: choices[0].id.clone(),
        ..profile
    };
    let mut planner = Planner::new(
        local(&selected).into_client(),
        Command::typed("Open this folder"),
    )
    .with_preferences("Be brief".into());
    planner.record(&Action::Click { x, y });
    let screen = image::RgbImage::new(3840, 2160);
    let decision = planner.decide(&screen, |_| Ok(())).unwrap();
    worker.join().unwrap();
    let Decision::Act(_, actions, _) = decision else {
        panic!("expected a gesture")
    };
    assert_eq!(actions, [Action::DoubleClick { x, y }]);
}

fn args() -> Value {
    json!({"x":4,"y":3,"effect":"normal","target":""})
}

#[test]
fn anthropic_lists_models_and_streams_a_gesture_for_a_screenshot() {
    let events = [
        json!({"type":"message_start","message":{"id":"msg","role":"assistant","content":[],"usage":{"input_tokens":5,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call","name":"double_click","input":{}}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":args().to_string()}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}}),
        json!({"type":"message_stop"}),
    ];
    let stream = events
        .into_iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    replay(
        Preset::Anthropic,
        "claude-sonnet-4-5",
        "x-api-key",
        "GET /v1/models",
        "POST /v1/messages",
        json!({"data":[{"type":"model","id":"claude-sonnet-4-5","display_name":"Claude"}],"has_more":false}),
        stream,
    );
}

#[test]
fn gemini_lists_models_and_finishes_a_gesture_with_stop() {
    let reply = json!({"candidates":[{
        "content":{"role":"model","parts":[{"functionCall":{"name":"double_click","args":args()}}]},
        "finishReason":"STOP"
    }]});
    replay(
        Preset::Google,
        "gemini-2.5-flash",
        "x-goog-api-key",
        "GET /v1beta/models",
        "POST /v1beta/models/gemini-2.5-flash:streamGenerateContent",
        json!({"models":[
            {"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent"]},
            {"name":"models/gemini-live-duplex-1","supportedGenerationMethods":["generateContent"]},
            {"name":"models/gemini-nano-banana-3","inputModalities":["IMAGE","TEXT"],"supportedGenerationMethods":["generateContent"]}
        ]}),
        format!("data: {reply}\n\n"),
    );
}
