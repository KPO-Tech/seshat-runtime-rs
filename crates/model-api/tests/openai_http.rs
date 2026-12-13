//! The OpenAI-compatible provider over real HTTP, against a local test server: retries, failures, headers,
//! cancellation and the idle timeout. One live test, ignored by default, calls a real host.
#![cfg(feature = "openai")]
// Everything here is test code, the server and its helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

mod support;

use std::time::Duration;

use futures_util::StreamExt;
use seshat_core_types::{ErrorKind, Event, Message};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
use seshat_model_api::{CancellationToken, Model, ModelRequest, RetryPolicy, complete};
use support::{Reply, fast_retries, serve, sse, status};

const TEXT_STREAM: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi there\"},\"finish_reason\":\"stop\"}]}\n\n\
                           data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n\
                           data: [DONE]\n\n";

fn model(server_url: &str, retry: RetryPolicy) -> OpenAiModel {
    OpenAiModel::new(OpenAiConfig::new(server_url, "test-model").with_retry(retry)).unwrap()
}

fn hello() -> ModelRequest {
    ModelRequest::new(vec![Message::user("Hello")])
}

#[tokio::test]
async fn retries_429_and_503_then_streams() {
    let server = serve(vec![
        status(
            "429 Too Many Requests",
            "Retry-After: 0\r\n",
            r#"{"error":{"message":"slow down"}}"#,
        ),
        status("503 Service Unavailable", "", ""),
        sse(TEXT_STREAM),
    ])
    .await;
    let answer = complete(&model(&server.url, fast_retries(3)), &hello(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(answer.message.text(), "Hi there");
    assert_eq!(answer.usage.input_tokens, 5);
    assert_eq!(server.requests().len(), 3);
}

#[tokio::test]
async fn a_400_fails_at_once_with_the_server_message() {
    let server = serve(vec![status(
        "400 Bad Request",
        "",
        r#"{"error":{"message":"unknown model","type":"invalid"}}"#,
    )])
    .await;
    let error = complete(&model(&server.url, fast_retries(3)), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
    assert_eq!(error.message(), "HTTP 400 Bad Request: unknown model");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn a_spent_quota_is_a_limit_that_is_not_retried_and_a_plain_429_still_is() {
    // OpenRouter's free models: a day's requests used up. Waiting a few seconds would get the same answer.
    let server = serve(vec![
        status(
            "429 Too Many Requests",
            "",
            r#"{"error":{"message":"Rate limit exceeded: free-models-per-day. Add 10 credits to unlock 1000 free model requests per day","code":429}}"#,
        ),
        sse(TEXT_STREAM),
    ])
    .await;
    let error = complete(&model(&server.url, fast_retries(3)), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Limit, "{}", error.message());
    assert_eq!(server.requests().len(), 1, "no retry for a spent quota");

    // A payment required is the same kind of answer.
    let server = serve(vec![status(
        "402 Payment Required",
        "",
        r#"{"error":{"message":"insufficient credits"}}"#,
    )])
    .await;
    let error = complete(&model(&server.url, fast_retries(3)), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!((error.kind(), server.requests().len()), (ErrorKind::Limit, 1));
}

#[tokio::test]
async fn retries_stop_at_the_limit() {
    let replies = (0..4)
        .map(|_| status("500 Internal Server Error", "", "oops"))
        .collect();
    let server = serve(replies).await;
    let error = complete(&model(&server.url, fast_retries(2)), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.message(), "HTTP 500 Internal Server Error: oops");
    assert_eq!(server.requests().len(), 3, "one attempt and two retries");
}

#[tokio::test]
async fn a_request_that_kept_failing_says_it_was_already_retried_so_a_caller_does_not_wait_again() {
    let server = serve((0..3).map(|_| status("503 Service Unavailable", "", "busy")).collect()).await;
    let error = complete(&model(&server.url, fast_retries(2)), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(server.requests().len(), 3);
    assert!(
        error.was_retried(),
        "the transport tried three times: the loop must not add its own waits"
    );

    // With retries off nothing was retried, and a caller may.
    let server = serve(vec![status("503 Service Unavailable", "", "busy")]).await;
    let error = complete(
        &model(&server.url, RetryPolicy::none()),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(!error.was_retried());
}

#[tokio::test]
async fn a_refused_connection_is_retried_then_fails() {
    // Port 1, not a port freed a moment ago: another test's server could take a freed port and this test would steal
    // its reply, leaving that test to wait out its idle timeout (seen once, a run that hung for minutes). The short
    // idle timeout (longer than the 2 s Windows takes to refuse) makes it fail rather than hang if something answers.
    let config = OpenAiConfig::new("http://127.0.0.1:1/v1", "test-model")
        .with_retry(fast_retries(1))
        .with_idle_timeout(Duration::from_secs(10));
    let error = complete(&OpenAiModel::new(config).unwrap(), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unavailable);
    assert!(std::error::Error::source(&error).is_some());
}

#[tokio::test]
async fn sends_the_path_key_headers_and_body() {
    let server = serve(vec![sse(TEXT_STREAM)]).await;
    let config = OpenAiConfig::new(format!("{}/", server.url), "test-model")
        .with_api_key("sk-test")
        .with_header("X-Team", "core");
    let model = OpenAiModel::new(config).unwrap();
    complete(&model, &hello().with_system("Be brief."), CancellationToken::new())
        .await
        .unwrap();

    let (head, body) = server.requests().remove(0);
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/chat/completions http/1.1"), "{head}");
    assert!(head.contains("authorization: bearer sk-test"), "{head}");
    assert!(head.contains("x-team: core"), "{head}");
    assert!(head.contains("accept: text/event-stream"), "{head}");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["stream"], true);
    assert_eq!(body["messages"][0]["role"], "system");
}

#[tokio::test]
async fn cancellation_stops_a_silent_stream_promptly() {
    let first = "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n".to_owned();
    let server = serve(vec![Reply::Stall { first }]).await;
    let model = model(&server.url, RetryPolicy::none());
    let cancel = CancellationToken::new();
    let mut stream = model.stream(&hello(), cancel.clone());

    assert_eq!(
        stream.next().await.unwrap().unwrap(),
        Event::TextDelta { text: "Hel".into() }
    );
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel.cancel();
        }
    });
    let next = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("cancellation must be prompt");
    assert_eq!(next.unwrap().unwrap_err().kind(), ErrorKind::Cancelled);
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn a_silent_stream_fails_after_the_idle_timeout() {
    let first = "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n".to_owned();
    let server = serve(vec![Reply::Stall { first }]).await;
    let config = OpenAiConfig::new(&server.url, "test-model")
        .with_retry(RetryPolicy::none())
        .with_idle_timeout(Duration::from_millis(200));
    let model = OpenAiModel::new(config).unwrap();
    let error = complete(&model, &hello(), CancellationToken::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unavailable);
    assert!(
        error.message().starts_with("the server sent nothing"),
        "{}",
        error.message()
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

/// A real call, with `SESHAT_LIVE_TESTS=1` and `SESHAT_LIVE_OPENAI_BASE_URL`, `SESHAT_LIVE_OPENAI_API_KEY`,
/// `SESHAT_LIVE_OPENAI_MODEL`.
#[tokio::test]
async fn live_call() {
    let Some([base, key, model]) = live(&[
        "SESHAT_LIVE_OPENAI_BASE_URL",
        "SESHAT_LIVE_OPENAI_API_KEY",
        "SESHAT_LIVE_OPENAI_MODEL",
    ])
    .map(|vars| <[String; 3]>::try_from(vars).unwrap_or_else(|_| unreachable!())) else {
        return;
    };
    let config = OpenAiConfig::new(base, model).with_api_key(key);
    let model = OpenAiModel::new(config).unwrap();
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
async fn a_refused_key_and_an_oversized_prompt_are_told_apart() {
    let server = serve(vec![
        status("401 Unauthorized", "", r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error"}}"#),
        status(
            "400 Bad Request",
            "",
            r#"{"error":{"message":"This model's maximum context length is 8192 tokens","code":"context_length_exceeded"}}"#,
        ),
    ])
    .await;
    let model = model(&server.url, fast_retries(3));
    let auth = complete(&model, &hello(), CancellationToken::new()).await.unwrap_err();
    assert_eq!(auth.kind(), ErrorKind::Auth);
    let long = complete(&model, &hello(), CancellationToken::new()).await.unwrap_err();
    assert_eq!(long.kind(), ErrorKind::ContextTooLong);
    assert!(!auth.is_retryable() && !long.is_retryable());
    assert_eq!(server.requests().len(), 2, "neither is retried");
}

#[tokio::test]
async fn a_host_the_egress_policy_blocks_is_never_contacted_nor_retried() {
    let server = serve(vec![sse(TEXT_STREAM)]).await;
    let policy = std::sync::Arc::new(seshat_core_egress::EgressPolicy::deny_all().allow("api.openai.com"));
    // Retries that wait long enough to be seen: a denied request must not wait for any.
    let mut slow = fast_retries(2);
    slow.initial_delay = Duration::from_secs(2);
    slow.max_delay = Duration::from_secs(2);
    let config = OpenAiConfig::new(&server.url, "test-model")
        .with_retry(slow)
        .with_egress(policy);
    let started = std::time::Instant::now();
    let error = complete(&OpenAiModel::new(config).unwrap(), &hello(), CancellationToken::new())
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1), "not retried");
    assert_eq!(error.kind(), ErrorKind::Denied);
    assert_eq!(error.message(), "the egress policy does not allow `127.0.0.1`");
    assert!(server.requests().is_empty(), "nothing was sent");
}
