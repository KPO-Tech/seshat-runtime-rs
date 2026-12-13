//! Fetching the catalogue (feature `refresh`) against a local server: offline, nothing leaves the machine.
#![cfg(feature = "refresh")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_model_catalog::{Catalog, Error, refresh, refresh_if_stale};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A models.dev document with enough providers to pass the size check, plus one the test looks for.
fn models_dev() -> Vec<u8> {
    let mut doc = serde_json::Map::new();
    for n in 0..100 {
        doc.insert(
            format!("filler-{n}"),
            json!({"name": "Filler", "models": {"m": {"name": "M", "tool_call": true, "limit": {"context": 8000}}}}),
        );
    }
    doc.insert(
        "fresh".to_owned(),
        json!({"name": "Fresh", "api": "https://fresh.example/v1", "models": {"f1": {"name": "F1", "tool_call": true, "limit": {"context": 64000}}}}),
    );
    serde_json::to_vec(&Value::Object(doc)).unwrap()
}

/// Serves `status` and `body` to every request, on a port of its own; returns the URL.
async fn serve(status: &'static str, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let body = body.clone();
            tokio::spawn(async move {
                let mut buffer = [0_u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    format!("http://{address}/api.json")
}

fn client() -> EgressClient {
    EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap()
}

#[tokio::test]
async fn a_refresh_keeps_the_fetched_catalogue_and_load_merges_it() {
    let url = serve("200 OK", models_dev()).await;
    let dir = tempfile::tempdir().unwrap();
    refresh(&client(), Some(&url), dir.path()).await.unwrap();
    let loaded = Catalog::load(Some(dir.path())).unwrap();
    let fresh = loaded.provider("fresh").expect("the fetched provider is there");
    assert!(
        !fresh.verified,
        "a provider the snapshot does not know must be confirmed"
    );
    assert_eq!(loaded.context_window("fresh", "f1"), Some(64_000));
    assert!(
        loaded.provider("anthropic").is_some_and(|p| p.verified),
        "the embedded providers stay trusted"
    );
}

#[tokio::test]
async fn a_fresh_cache_is_not_fetched_again() {
    let url = serve("200 OK", models_dev()).await;
    let dir = tempfile::tempdir().unwrap();
    assert!(
        refresh_if_stale(&client(), Some(&url), dir.path()).await.unwrap(),
        "no cache: it fetches"
    );
    assert!(
        !refresh_if_stale(&client(), Some(&url), dir.path()).await.unwrap(),
        "a day-old limit: it does not"
    );
}

#[tokio::test]
async fn a_failing_server_or_a_bad_body_leaves_the_cache_alone() {
    let dir = tempfile::tempdir().unwrap();
    let down = serve("503 Service Unavailable", b"busy".to_vec()).await;
    assert!(matches!(
        refresh(&client(), Some(&down), dir.path()).await,
        Err(Error::Fetch(_))
    ));
    let page = serve("200 OK", b"<html>captive portal</html>".to_vec()).await;
    assert!(matches!(
        refresh(&client(), Some(&page), dir.path()).await,
        Err(Error::Parse(_))
    ));
    let small = serve(
        "200 OK",
        serde_json::to_vec(&json!({"a": {"name": "A", "models": {}}})).unwrap(),
    )
    .await;
    assert!(matches!(
        refresh(&client(), Some(&small), dir.path()).await,
        Err(Error::TooSmall(1))
    ));
    assert!(
        seshat_model_catalog::cache_age(dir.path()).is_none(),
        "nothing was kept"
    );
}

#[tokio::test]
async fn the_egress_policy_decides_where_the_fetch_may_go() {
    let url = serve("200 OK", models_dev()).await;
    let denied = EgressClient::new(Arc::new(EgressPolicy::deny_all()), Duration::from_secs(5)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        refresh(&denied, Some(&url), dir.path()).await,
        Err(Error::Fetch(_))
    ));
}
