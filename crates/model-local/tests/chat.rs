//! The chat of an Ollama model: its request, and its stream turned into events (one real answer is recorded).
#![cfg(feature = "ollama")]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::json;
use seshat_core_types::{
    ContentBlock, ErrorKind, Event, ImageSource, Message, Role, StopReason, ToolResultContent, ToolSpec,
};
use seshat_model_api::{CancellationToken, Model, ModelOptions, ModelRequest, complete};
use seshat_model_local::ollama::{OllamaEngine, OllamaModel, OllamaOptions, resolve_url};

mod support;

use support::{Reply, engine, failure, serve};

/// A recorded stream, one chunk per line.
fn recorded(name: &str) -> Reply {
    let file = format!("{}/tests/fixtures/{name}.ndjson", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(file).unwrap();
    let lines: Vec<&'static str> = text
        .split_inclusive('\n')
        .map(|line| &*Box::leak(line.to_owned().into_boxed_str()))
        .collect();
    Reply::Chunks(lines)
}

fn model(engine: OllamaEngine, options: OllamaOptions) -> OllamaModel {
    OllamaModel::new(engine, "lfm3:latest", options)
}

async fn events(model: &OllamaModel, request: &ModelRequest) -> Vec<seshat_core_types::Result<Event>> {
    model.stream(request, CancellationToken::new()).collect().await
}

#[tokio::test]
async fn a_recorded_answer_with_thinking_and_a_tool_call() {
    let server = serve(vec![("/api/chat", vec![recorded("chat_tool")])]).await;
    let model = model(server.engine(), OllamaOptions::default());
    let request = ModelRequest::new(vec![Message::user("What is the weather in Paris?")]);
    let events: Vec<_> = events(&model, &request).await.into_iter().map(Result::unwrap).collect();

    assert!(events.iter().any(|event| matches!(event, Event::ThinkingDelta { .. })));
    let started = events
        .iter()
        .position(|e| matches!(e, Event::ToolCallStarted { name, .. } if name == "get_weather"));
    let ready = events.iter().position(|e| matches!(e, Event::ToolCallReady { .. }));
    assert!(started.unwrap() < ready.unwrap());
    let Some(Event::MessageFinished {
        message,
        stop_reason,
        usage,
    }) = events.last()
    else {
        panic!("no MessageFinished at the end: {events:?}");
    };
    assert_eq!(*stop_reason, StopReason::ToolUse);
    assert_eq!((usage.input_tokens, usage.output_tokens), (74, 54));
    let call = message.tool_uses().next().unwrap();
    assert_eq!(call.name, "get_weather");
    assert_eq!(call.input, &json!({"city": "Paris"}));
    assert_eq!(call.id.as_str(), "call_w52wfi1t");
    assert!(matches!(message.content[0], ContentBlock::Thinking { .. }));
}

#[tokio::test]
async fn the_request_carries_the_options_the_tools_and_the_history() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Chunks(vec![
            "{\"message\":{\"role\":\"assistant\",\"content\":\"ok\"},\"done\":true,\"done_reason\":\"stop\"}\n",
        ])],
    )])
    .await;
    let options = OllamaOptions::default()
        .with_num_ctx(16384)
        .with_keep_alive(Duration::from_mins(10))
        .with_think(false);
    let model = model(server.engine(), options);
    let mut call_options = ModelOptions::default();
    call_options.max_tokens = Some(256);
    call_options.temperature = Some(0.2);
    call_options.stop_sequences = vec!["END".into()];
    let request = ModelRequest::new(vec![
        Message::new(
            Role::User,
            vec![
                ContentBlock::text("look"),
                ContentBlock::Image {
                    source: ImageSource::Base64 {
                        media_type: "image/png".into(),
                        data: "QUJD".into(),
                    },
                },
            ],
        ),
        Message::new(
            Role::Assistant,
            vec![
                ContentBlock::text("reading"),
                ContentBlock::ToolUse {
                    id: "t1".into(),
                    name: "read_file".into(),
                    input: json!({"path": "a.txt"}),
                    provider_data: None,
                },
            ],
        ),
        Message::new(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "t1".into(),
                content: vec![ToolResultContent::Text { text: "hello".into() }],
                is_error: false,
            }],
        ),
    ])
    .with_system("Be brief.")
    .with_tools(vec![ToolSpec::new(
        "read_file",
        "Reads a file",
        json!({"type": "object"}),
    )])
    .with_options(call_options);
    let answer = complete(&model, &request, CancellationToken::new()).await.unwrap();
    assert_eq!(answer.message.text(), "ok");

    let sent = &server.requests("/api/chat")[0];
    assert_eq!(sent["model"], "lfm3:latest");
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["think"], false);
    assert_eq!(sent["keep_alive"], 600);
    assert_eq!(sent["options"]["num_ctx"], 16384);
    assert_eq!(sent["options"]["num_predict"], 256);
    assert_eq!(sent["options"]["stop"], json!(["END"]));
    assert!((sent["options"]["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
    assert_eq!(sent["tools"][0]["function"]["name"], "read_file");
    assert_eq!(sent["tools"][0]["function"]["parameters"], json!({"type": "object"}));
    let messages = sent["messages"].as_array().unwrap();
    assert_eq!(messages[0], json!({"role": "system", "content": "Be brief."}));
    assert_eq!(
        messages[1],
        json!({"role": "user", "content": "look", "images": ["QUJD"]})
    );
    assert_eq!(messages[2]["role"], "assistant");
    assert_eq!(messages[2]["tool_calls"][0]["function"]["name"], "read_file");
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["arguments"],
        json!({"path": "a.txt"})
    );
    assert_eq!(
        messages[3],
        json!({"role": "tool", "content": "hello", "tool_name": "read_file"})
    );
}

#[tokio::test]
async fn text_streams_in_order_and_length_is_max_tokens() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Chunks(vec![
            "{\"message\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"done\":false}\n{\"message\":{\"role\":\"assistant\",\"content\":\"lo\"},\"done\":fa",
            "lse}\n{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"length\",\"prompt_eval_count\":5,\"eval_count\":2}\n",
        ])],
    )])
    .await;
    let model = model(server.engine(), OllamaOptions::default());
    let request = ModelRequest::new(vec![Message::user("hi")]);
    let events: Vec<_> = events(&model, &request).await.into_iter().map(Result::unwrap).collect();
    let texts: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Hel", "lo"]);
    let Some(Event::MessageFinished {
        message,
        stop_reason,
        usage,
    }) = events.last()
    else {
        panic!("{events:?}");
    };
    assert_eq!(message.text(), "Hello");
    assert_eq!(*stop_reason, StopReason::MaxTokens);
    assert_eq!((usage.input_tokens, usage.output_tokens), (5, 2));
}

#[tokio::test]
async fn a_call_without_an_id_gets_one_and_no_arguments_is_an_empty_object() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Chunks(vec![
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"now\"}}]},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true}\n",
        ])],
    )])
    .await;
    let model = model(server.engine(), OllamaOptions::default());
    let request = ModelRequest::new(vec![Message::user("time?")]);
    let answer = complete(&model, &request, CancellationToken::new()).await.unwrap();
    let call = answer.message.tool_uses().next().unwrap();
    assert_eq!((call.name, call.input), ("now", &json!({})));
    assert!(!call.id.as_str().is_empty());
}

#[tokio::test]
async fn an_error_line_and_a_missing_model_are_errors() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Chunks(vec!["{\"error\":\"the model crashed\"}\n"])],
    )])
    .await;
    let model = model(server.engine(), OllamaOptions::default());
    let request = ModelRequest::new(vec![Message::user("hi")]);
    let error = events(&model, &request).await.remove(0).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
    assert!(error.message().contains("the model crashed"), "{}", error.message());

    let server = serve(vec![(
        "/api/chat",
        vec![failure("404 Not Found", r#"{"error":"model not found"}"#)],
    )])
    .await;
    let model = self::model(server.engine(), OllamaOptions::default());
    let error = events(&model, &request).await.remove(0).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

#[tokio::test]
async fn a_stream_that_stops_early_is_an_error_and_a_url_image_is_refused() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Chunks(vec![
            "{\"message\":{\"content\":\"par\"},\"done\":false}\n",
        ])],
    )])
    .await;
    let model = model(server.engine(), OllamaOptions::default());
    let request = ModelRequest::new(vec![Message::user("hi")]);
    let results = events(&model, &request).await;
    assert!(results[0].is_ok());
    assert_eq!(
        results.last().unwrap().as_ref().unwrap_err().kind(),
        ErrorKind::Unavailable
    );

    let with_url = ModelRequest::new(vec![Message::new(
        Role::User,
        vec![ContentBlock::Image {
            source: ImageSource::Url {
                url: "https://x/y.png".into(),
            },
        }],
    )]);
    let error = events(&model, &with_url).await.remove(0).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

#[tokio::test]
async fn a_cancelled_call_stops() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Stall("{\"message\":{\"content\":\"a\"},\"done\":false}\n")],
    )])
    .await;
    let model = model(server.engine(), OllamaOptions::default());
    let cancel = CancellationToken::new();
    let mut stream = model.stream(&ModelRequest::new(vec![Message::user("hi")]), cancel.clone());
    assert!(stream.next().await.unwrap().is_ok());
    cancel.cancel();
    let next = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap();
    assert_eq!(next.unwrap().unwrap_err().kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn a_silent_server_times_out() {
    let server = serve(vec![(
        "/api/chat",
        vec![Reply::Stall("{\"message\":{\"content\":\"a\"},\"done\":false}\n")],
    )])
    .await;
    let mut options = OllamaOptions::default();
    options.idle_timeout = Duration::from_millis(200);
    let model = model(server.engine(), options);
    let mut stream = model.stream(&ModelRequest::new(vec![Message::user("hi")]), CancellationToken::new());
    assert!(stream.next().await.unwrap().is_ok());
    let error = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unavailable);
}

#[tokio::test]
async fn embeddings_come_back_one_vector_per_text() {
    let server = serve(vec![(
        "/api/embed",
        vec![support::ok(
            r#"{"model":"e","embeddings":[[0.5,1.0],[0.25,0.0]],"prompt_eval_count":6}"#,
        )],
    )])
    .await;
    let texts = vec!["a".to_owned(), "b".to_owned()];
    let got = server.engine().embed("e", &texts).await.unwrap();
    assert_eq!(got.vectors, vec![vec![0.5, 1.0], vec![0.25, 0.0]]);
    assert_eq!(got.tokens, Some(6));
    assert_eq!(server.requests("/api/embed")[0]["input"], json!(["a", "b"]));

    let short = serve(vec![("/api/embed", vec![support::ok(r#"{"embeddings":[[1.0]]}"#)])]).await;
    let error = short.engine().embed("e", &texts).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
}

/// A real Ollama, with `SESHAT_LIVE_TESTS=1` and `SESHAT_LIVE_OLLAMA_MODEL` (a model that chats; `SESHAT_LIVE_OLLAMA_URL`
/// for another address): a short answer, then a tool call. `SESHAT_LIVE_OLLAMA_EMBED` names an embedding model.
#[tokio::test]
async fn live_chat_and_embeddings() {
    if std::env::var("SESHAT_LIVE_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set SESHAT_LIVE_TESTS=1 and SESHAT_LIVE_OLLAMA_MODEL to run it");
        return;
    }
    let name = std::env::var("SESHAT_LIVE_OLLAMA_MODEL").expect("SESHAT_LIVE_TESTS=1 needs SESHAT_LIVE_OLLAMA_MODEL");
    let url = resolve_url(std::env::var("SESHAT_LIVE_OLLAMA_URL").ok().as_deref());
    let engine = engine(&url);
    let live = OllamaModel::new(
        engine.clone(),
        name,
        OllamaOptions::default().with_num_ctx(4096).with_think(false),
    );

    let mut options = ModelOptions::default();
    options.max_tokens = Some(64);
    let request = ModelRequest::new(vec![Message::user("Say hello in one word.")]).with_options(options);
    let answer = complete(&live, &request, CancellationToken::new()).await.unwrap();
    assert!(!answer.message.text().trim().is_empty(), "{answer:?}");
    assert!(answer.usage.output_tokens > 0);

    let tool = ToolSpec::new(
        "get_weather",
        "The weather of a city",
        json!({"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}),
    );
    let request =
        ModelRequest::new(vec![Message::user("What is the weather in Paris? Use the tool.")]).with_tools(vec![tool]);
    let answer = complete(&live, &request, CancellationToken::new()).await.unwrap();
    let call = answer
        .message
        .tool_uses()
        .next()
        .expect("the model did not call the tool");
    assert_eq!(call.name, "get_weather");

    if let Ok(embedder) = std::env::var("SESHAT_LIVE_OLLAMA_EMBED") {
        let got = engine.embed(&embedder, &["hello".to_owned()]).await.unwrap();
        assert!(!got.vectors[0].is_empty());
    }
}
