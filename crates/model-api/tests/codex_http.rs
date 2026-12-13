//! The Codex provider and the `ChatGPT` sign-in, against a local server playing the backend and `auth.openai.com`.
#![cfg(feature = "codex")]
// Everything here is test code, the server and its helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::Arc;
use std::time::Duration;

use seshat_core_types::{ErrorKind, Message, StopReason};
use seshat_model_api::codex::auth::{ChatGptAuth, ChatGptSession, MemoryTokenStore, TokenStore, Tokens};
use seshat_model_api::codex::{CodexConfig, CodexModel, StaticToken, TokenSource};
use seshat_model_api::{CancellationToken, ModelRequest, RetryPolicy, complete};
use support::{serve, sse, status};

const STREAM: &str = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Here.\"}\n\n\
    data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"call_id\":\"c1\",\"name\":\"list_dir\",\"arguments\":\"{}\"}}\n\n\
    data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}}\n\n";

fn hello() -> ModelRequest {
    ModelRequest::new(vec![Message::user("Hello")]).with_system("Be brief.")
}

fn model(url: &str, credentials: Arc<dyn TokenSource>) -> CodexModel {
    CodexModel::new(
        CodexConfig::new("gpt-test", credentials)
            .with_base_url(url)
            .with_retry(RetryPolicy::none()),
    )
    .unwrap()
}

const NOW: u64 = 1_000_000;

fn auth(url: &str) -> ChatGptAuth {
    ChatGptAuth::new(Arc::default())
        .unwrap()
        .with_issuer(url)
        .with_clock(Arc::new(|| NOW))
}

#[tokio::test]
async fn a_streamed_answer_with_a_tool_call() {
    let server = serve(vec![sse(STREAM)]).await;
    let answer = complete(
        &model(&server.url, Arc::new(StaticToken::new("tok-1"))),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(answer.message.text(), "Here.");
    assert_eq!(answer.stop_reason, StopReason::ToolUse);
    assert_eq!(answer.message.tool_uses().next().unwrap().name, "list_dir");
    assert_eq!(answer.usage.input_tokens, 10);

    let (head, body) = &server.requests()[0];
    assert!(head.starts_with("POST /v1/responses "), "{head}");
    let head = head.to_ascii_lowercase();
    assert!(head.contains("authorization: bearer tok-1"), "{head}");
    assert!(head.contains("originator: codex_cli_rs"));
    assert!(head.contains("user-agent: seshat-runtime-rs/"), "its own name: {head}");
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        (body["store"].as_bool(), body["stream"].as_bool()),
        (Some(false), Some(true))
    );
    assert_eq!(body["instructions"], "Be brief.");
    assert_eq!(body["model"], "gpt-test");
}

#[tokio::test]
async fn a_refused_token_is_an_auth_error() {
    let server = serve(vec![status("401 Unauthorized", "", r#"{"detail":"token expired"}"#)]).await;
    let error = complete(
        &model(&server.url, Arc::new(StaticToken::new("old"))),
        &hello(),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
}

#[tokio::test]
async fn the_device_sign_in_polls_then_trades_the_code() {
    let server = serve(vec![
        status(
            "200 OK",
            "",
            r#"{"device_auth_id":"dev-1","user_code":"ABCD-1234","interval":"5"}"#,
        ),
        status("403 Forbidden", "", r#"{"error":"pending"}"#),
        status(
            "200 OK",
            "",
            r#"{"authorization_code":"code-1","code_verifier":"verifier-1"}"#,
        ),
        status(
            "200 OK",
            "",
            r#"{"access_token":"acc-1","refresh_token":"ref-1","id_token":"id-1","expires_in":600}"#,
        ),
    ])
    .await;
    let auth = auth(&server.url);
    let mut code = auth.start().await.unwrap();
    assert_eq!(code.user_code, "ABCD-1234");
    assert_eq!(code.verification_url, format!("{}/codex/device", server.url));
    assert_eq!(code.interval, Duration::from_secs(5));
    code.interval = Duration::from_millis(10);
    let tokens = auth.finish(&code, &CancellationToken::new()).await.unwrap();
    assert_eq!(
        (tokens.access_token.as_str(), tokens.refresh_token.as_str()),
        ("acc-1", "ref-1")
    );
    assert_eq!(tokens.expires_at, NOW + 600);

    let requests = server.requests();
    assert!(requests[0].0.starts_with("POST /v1/api/accounts/deviceauth/usercode "));
    assert!(
        requests[0].1.contains("\"client_id\":\"app_"),
        "the Codex client: {}",
        requests[0].1
    );
    assert_eq!(requests[1].1, requests[2].1, "the same poll until the code is typed");
    assert!(requests[1].1.contains("\"device_auth_id\":\"dev-1\"") && requests[1].1.contains("ABCD-1234"));
    let (head, form) = &requests[3];
    assert!(head.starts_with("POST /v1/oauth/token "));
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: application/x-www-form-urlencoded")
    );
    for part in [
        "grant_type=authorization_code",
        "code=code-1",
        "code_verifier=verifier-1",
        "redirect_uri=http%3A%2F%2F127.0.0.1",
        "%2Fdeviceauth%2Fcallback",
    ] {
        assert!(form.contains(part), "{part} in {form}");
    }
}

#[tokio::test]
async fn a_token_about_to_expire_is_refreshed_and_kept() {
    let server = serve(vec![
        status("200 OK", "", r#"{"access_token":"acc-2","expires_in":3600}"#),
        sse(STREAM),
    ])
    .await;
    let store = Arc::new(MemoryTokenStore::new(Some(Tokens::new("acc-1", "ref-1", NOW + 60))));
    let session = Arc::new(ChatGptSession::new(
        auth(&server.url),
        Arc::clone(&store) as Arc<dyn TokenStore>,
    ));
    let answer = complete(&model(&server.url, session.clone()), &hello(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(answer.message.text(), "Here.");
    let requests = server.requests();
    assert!(requests[0].1.contains("grant_type=refresh_token") && requests[0].1.contains("refresh_token=ref-1"));
    assert!(
        requests[1]
            .0
            .to_ascii_lowercase()
            .contains("authorization: bearer acc-2"),
        "the new token is used"
    );
    let kept = store.load().await.unwrap().unwrap();
    assert_eq!(
        (kept.access_token.as_str(), kept.refresh_token.as_str(), kept.expires_at),
        ("acc-2", "ref-1", NOW + 3600),
        "the refresh token is kept when none comes back"
    );
    // Fresh now: no request is made (the server has no reply left to give).
    assert_eq!(session.token().await.unwrap(), "acc-2");
}

#[tokio::test]
async fn no_tokens_or_a_refused_refresh_asks_to_sign_in_again() {
    let server = serve(vec![status("400 Bad Request", "", r#"{"error":"invalid_grant"}"#)]).await;
    let empty = ChatGptSession::new(auth(&server.url), Arc::new(MemoryTokenStore::default()));
    let error = empty.token().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.message().contains("not signed in"));

    let expired = ChatGptSession::new(
        auth(&server.url),
        Arc::new(MemoryTokenStore::new(Some(Tokens::new("acc-1", "ref-1", NOW - 1)))),
    );
    let error = expired.token().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.message().ends_with("sign in again"), "{}", error.message());
    assert!(
        !error.message().contains("ref-1") && !error.message().contains("acc-1"),
        "no token in an error"
    );
}
