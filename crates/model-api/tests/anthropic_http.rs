//! The Anthropic provider over real HTTP, against the local test server: path and headers, both auth styles, a retry
//! on 529, an error event in the stream. Retries, timeouts and cancellation are shared with the `OpenAI` provider and
//! tested in `openai_http.rs`. One live test, ignored by default, calls a real host.
#![cfg(feature = "anthropic")]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

mod support;

use seshat_core_types::{ErrorKind, Message};
use seshat_model_api::anthropic::{AnthropicAuth, AnthropicConfig, AnthropicModel};
use seshat_model_api::{CancellationToken, ModelRequest, complete};
use support::{fast_retries, serve, sse, status};

const TEXT_STREAM: &str = "event: message_start\n\
    data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":9,\"output_tokens\":1}}}\n\n\
    event: content_block_start\n\
    data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
    event: content_block_delta\n\
    data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi there\"}}\n\n\
    event: content_block_stop\n\
    data: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
    event: message_delta\n\
    data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n\
    event: message_stop\n\
    data: {\"type\":\"message_stop\"}\n\n";

fn hello() -> ModelRequest {
    ModelRequest::new(vec![Message::user("Hello")])
}

#[tokio::test]
async fn sends_the_path_version_key_and_body() {
    let server = serve(vec![sse(TEXT_STREAM)]).await;
    let config = AnthropicConfig::new(&server.url, "claude-test")
        .with_api_key("sk-ant-test")
        .with_header("anthropic-beta", "some-feature")
        .with_retry(fast_retries(0));
    let answer = complete(
        &AnthropicModel::new(config).unwrap(),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(answer.message.text(), "Hi there");
    assert_eq!((answer.usage.input_tokens, answer.usage.output_tokens), (9, 3));

    let (head, body) = server.requests().remove(0);
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/messages http/1.1"), "{head}");
    assert!(head.contains("x-api-key: sk-ant-test"), "{head}");
    assert!(head.contains("anthropic-version: 2023-06-01"), "{head}");
    assert!(head.contains("anthropic-beta: some-feature"), "{head}");
    assert!(!head.contains("authorization:"), "{head}");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["model"], "claude-test");
    assert_eq!(body["max_tokens"], 8192);
    assert_eq!(body["stream"], true);
}

#[tokio::test]
async fn bearer_auth_for_compatible_hosts() {
    let server = serve(vec![sse(TEXT_STREAM)]).await;
    let config = AnthropicConfig::new(&server.url, "glm-test")
        .with_api_key("k-123")
        .with_auth(AnthropicAuth::Bearer);
    complete(
        &AnthropicModel::new(config).unwrap(),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let head = server.requests().remove(0).0.to_ascii_lowercase();
    assert!(head.contains("authorization: bearer k-123"), "{head}");
    assert!(!head.contains("x-api-key"), "{head}");
}

#[tokio::test]
async fn overloaded_529_is_retried() {
    let overloaded = r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
    let server = serve(vec![status("529 Site Overloaded", "", overloaded), sse(TEXT_STREAM)]).await;
    let config = AnthropicConfig::new(&server.url, "claude-test").with_retry(fast_retries(2));
    let answer = complete(
        &AnthropicModel::new(config).unwrap(),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(answer.message.text(), "Hi there");
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn a_400_reports_the_api_message() {
    let invalid = r#"{"type":"error","error":{"type":"invalid_request_error","message":"max_tokens: required"}}"#;
    let server = serve(vec![status("400 Bad Request", "", invalid)]).await;
    let config = AnthropicConfig::new(&server.url, "claude-test").with_retry(fast_retries(2));
    let error = complete(
        &AnthropicModel::new(config).unwrap(),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
    assert_eq!(error.message(), "HTTP 400 Bad Request: max_tokens: required");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn an_error_event_in_the_stream_fails_the_call() {
    let stream = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n\
                  event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
    let server = serve(vec![sse(stream)]).await;
    let config = AnthropicConfig::new(&server.url, "claude-test").with_retry(fast_retries(2));
    let error = complete(
        &AnthropicModel::new(config).unwrap(),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.message(), "Overloaded");
    assert_eq!(
        server.requests().len(),
        1,
        "an error inside a stream that has started is not retried"
    );
}

/// The variables a live test needs, when `SESHAT_LIVE_TESTS=1`; `None` (the test is skipped) otherwise. With the flag
/// set, a missing variable fails the test instead of skipping it.
fn live(names: &[&str]) -> Option<Vec<String>> {
    if std::env::var("SESHAT_LIVE_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set SESHAT_LIVE_TESTS=1 and {} to run it", names.join(", "));
        return None;
    }
    Some(
        names
            .iter()
            .map(|name| std::env::var(name).unwrap_or_else(|_| panic!("SESHAT_LIVE_TESTS=1 needs {name}")))
            .collect(),
    )
}

/// A real call, with `SESHAT_LIVE_TESTS=1` and `SESHAT_LIVE_ANTHROPIC_BASE_URL`, `SESHAT_LIVE_ANTHROPIC_API_KEY`,
/// `SESHAT_LIVE_ANTHROPIC_MODEL`. Set `SESHAT_LIVE_ANTHROPIC_BEARER=1` for a host that wants a bearer token.
#[tokio::test]
async fn live_call() {
    let Some([base, key, model]) = live(&[
        "SESHAT_LIVE_ANTHROPIC_BASE_URL",
        "SESHAT_LIVE_ANTHROPIC_API_KEY",
        "SESHAT_LIVE_ANTHROPIC_MODEL",
    ])
    .map(|vars| <[String; 3]>::try_from(vars).unwrap_or_else(|_| unreachable!())) else {
        return;
    };
    let mut config = AnthropicConfig::new(base, model)
        .with_api_key(key)
        .with_default_max_tokens(256);
    if std::env::var("SESHAT_LIVE_ANTHROPIC_BEARER").as_deref() == Ok("1") {
        config = config.with_auth(AnthropicAuth::Bearer);
    }
    let model = AnthropicModel::new(config).unwrap();
    let request = ModelRequest::new(vec![Message::user("Reply with the single word: pong")]);
    let answer = complete(&model, &request, CancellationToken::new()).await.unwrap();
    assert!(
        answer.message.text().to_lowercase().contains("pong"),
        "{:?}",
        answer.message
    );
    assert!(answer.usage.output_tokens > 0, "{:?}", answer.usage);
}

#[tokio::test]
async fn the_egress_policy_applies_to_this_provider_too() {
    let server = serve(vec![sse(TEXT_STREAM)]).await;
    let policy = std::sync::Arc::new(seshat_core_egress::EgressPolicy::allow_all().deny("127.0.0.1"));
    let config = AnthropicConfig::new(&server.url, "claude-test").with_egress(policy);
    let error = complete(
        &AnthropicModel::new(config).unwrap(),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Denied);
    assert!(server.requests().is_empty());
}
