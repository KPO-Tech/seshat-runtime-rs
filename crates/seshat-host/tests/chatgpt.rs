//! The `ChatGPT` account: the device-code flow against a stand-in service on loopback, the tokens kept, the model built.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use seshat_core_egress::EgressPolicy;
use seshat_core_types::ErrorKind;
use seshat_host::{Host, ProviderConfig, ProviderKind, Selection, build_model};
use seshat_model_api::CancellationToken;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The sign-in service: a code is asked, typed after `typed_after` polls, then exchanged for tokens.
async fn issuer(typed_after: usize, exchange_status: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let polls = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let polls = Arc::clone(&polls);
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 16384];
                let n = socket.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let (status, body) = match path.as_str() {
                    "/api/accounts/deviceauth/usercode" => (
                        "200 OK",
                        r#"{"device_auth_id":"dev-1","user_code":"ABCD-1234","interval":"1"}"#.to_owned(),
                    ),
                    "/api/accounts/deviceauth/token" => {
                        if polls.fetch_add(1, Ordering::SeqCst) < typed_after {
                            ("403 Forbidden", "{}".to_owned())
                        } else {
                            (
                                "200 OK",
                                r#"{"authorization_code":"auth-1","code_verifier":"verifier-1"}"#.to_owned(),
                            )
                        }
                    }
                    "/oauth/token" => (
                        exchange_status,
                        r#"{"access_token":"access-secret","refresh_token":"refresh-secret","expires_in":3600}"#
                            .to_owned(),
                    ),
                    _ => ("404 Not Found", "{}".to_owned()),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    url
}

fn host(issuer: &str) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::open(dir.path().join("data")).unwrap().with_chatgpt_issuer(issuer);
    (dir, host)
}

fn egress() -> Arc<EgressPolicy> {
    Arc::new(EgressPolicy::allow_all())
}

#[tokio::test]
async fn a_person_signs_in_by_code_and_the_tokens_are_kept_as_a_secret() {
    let url = issuer(1, "200 OK").await;
    let (_dir, host) = host(&url);
    let account = host.chatgpt();
    assert!(!account.is_signed_in().await.unwrap());

    let code = account.start(egress()).await.unwrap();
    assert_eq!(code.user_code, "ABCD-1234");
    assert_eq!(
        code.verification_url,
        format!("{url}/codex/device"),
        "what to show the person"
    );

    account
        .finish(egress(), &code, &CancellationToken::new())
        .await
        .unwrap();
    assert!(account.is_signed_in().await.unwrap());
    let kept = std::fs::read_to_string(host.data_dir().join("secrets.json")).unwrap();
    assert!(
        kept.contains("access-secret") && kept.contains("refresh-secret"),
        "the host's secrets hold them"
    );
    let settings = std::fs::read_to_string(host.data_dir().join("settings.json")).unwrap_or_default();
    assert!(
        !settings.contains("access-secret"),
        "the settings must not hold the tokens"
    );
    assert!(
        !host.data_dir().join("chatgpt.json").exists(),
        "no file of their own any more"
    );

    let reopened = Host::open(host.data_dir()).unwrap();
    assert!(reopened.chatgpt().is_signed_in().await.unwrap(), "survives a reopen");
    account.sign_out().await.unwrap();
    assert!(!account.is_signed_in().await.unwrap());
    let kept = std::fs::read_to_string(host.data_dir().join("secrets.json")).unwrap_or_default();
    assert!(!kept.contains("access-secret"), "signing out forgets them");
    account.sign_out().await.unwrap();
}

#[tokio::test]
async fn the_tokens_of_an_older_file_are_moved_into_the_secrets() {
    let url = issuer(0, "200 OK").await;
    let (_dir, host) = host(&url);
    let account = host.chatgpt();
    let code = account.start(egress()).await.unwrap();
    account
        .finish(egress(), &code, &CancellationToken::new())
        .await
        .unwrap();
    // An older version kept the very same JSON in `chatgpt.json`: put it back there, out of the secrets.
    let secrets = host.data_dir().join("secrets.json");
    let text = std::fs::read_to_string(&secrets).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let tokens = value
        .as_object()
        .and_then(|all| {
            all.values()
                .find_map(|v| v.as_str().filter(|v| v.contains("access-secret")))
        })
        .unwrap()
        .to_owned();
    std::fs::write(host.data_dir().join("chatgpt.json"), &tokens).unwrap();
    account.sign_out().await.unwrap();
    assert!(
        !host.data_dir().join("chatgpt.json").exists(),
        "signing out removes an older file too"
    );
    std::fs::write(host.data_dir().join("chatgpt.json"), &tokens).unwrap();

    let reopened = Host::open(host.data_dir()).unwrap();
    assert!(reopened.chatgpt().is_signed_in().await.unwrap(), "still signed in");
    assert!(!host.data_dir().join("chatgpt.json").exists(), "the older file is gone");
    let kept = std::fs::read_to_string(&secrets).unwrap();
    assert!(kept.contains("access-secret") && kept.contains("refresh-secret"));
}

#[tokio::test]
async fn cancelling_ends_the_wait_and_keeps_nothing() {
    let url = issuer(usize::MAX, "200 OK").await;
    let (_dir, host) = host(&url);
    let account = host.chatgpt();
    let code = account.start(egress()).await.unwrap();
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stop.cancel();
    });
    let error = account.finish(egress(), &code, &cancel).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(!account.is_signed_in().await.unwrap());
}

#[tokio::test]
async fn a_refused_exchange_is_an_error_and_keeps_nothing() {
    let url = issuer(0, "401 Unauthorized").await;
    let (_dir, host) = host(&url);
    let account = host.chatgpt();
    let code = account.start(egress()).await.unwrap();
    let error = account
        .finish(egress(), &code, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(!error.message().contains("secret"));
    assert!(!account.is_signed_in().await.unwrap());
}

#[tokio::test]
async fn the_egress_policy_decides_whether_the_sign_in_may_start() {
    let url = issuer(0, "200 OK").await;
    let (_dir, host) = host(&url);
    let error = host
        .chatgpt()
        .start(Arc::new(EgressPolicy::deny_all()))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Denied);
}

#[tokio::test]
async fn the_model_of_a_chatgpt_provider_needs_the_sign_in_and_other_providers_need_their_key() {
    let url = issuer(0, "200 OK").await;
    let (_dir, host) = host(&url);
    let providers = host.providers();
    let chatgpt = providers.upsert(ProviderConfig::chatgpt()).unwrap();
    assert_eq!(chatgpt.kind, ProviderKind::ChatGpt);
    let selection = Selection::new("chatgpt", "gpt-5-codex");

    let error = host.model(&selection, egress(), None).await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::Auth, "not signed in");

    let account = host.chatgpt();
    let code = account.start(egress()).await.unwrap();
    account
        .finish(egress(), &code, &CancellationToken::new())
        .await
        .unwrap();
    assert!(host.model(&selection, egress(), None).await.is_ok());

    let error = build_model(&chatgpt, "m", None, egress()).err().unwrap();
    assert_eq!(
        error.kind(),
        ErrorKind::InvalidInput,
        "the plain builder does not know the account"
    );

    let mut hosted = ProviderConfig::new("hosted", "Hosted", ProviderKind::OpenAi, "https://api.example.com/v1");
    hosted.api_key_env = Some("SESHAT_HOST_TEST_NO_SUCH_VARIABLE".into());
    providers.upsert(hosted).unwrap();
    let error = host
        .model(&Selection::new("hosted", "m"), egress(), None)
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.message().contains("SESHAT_HOST_TEST_NO_SUCH_VARIABLE"));
    providers.set_key("hosted", "sk-x").unwrap();
    assert!(host.model(&Selection::new("hosted", "m"), egress(), None).await.is_ok());
    assert!(host.model(&Selection::new("ghost", "m"), egress(), None).await.is_err());
}
