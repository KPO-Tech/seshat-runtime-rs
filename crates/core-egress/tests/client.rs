//! The client against local servers: an allowed request goes out, a denied one never connects, and a redirect to a
//! blocked destination is refused before it is followed.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy, SendError};
use seshat_core_types::ErrorKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A server on a local port that answers every request with `answer` (status line and headers, no body); returns
/// its port and how many connections it got.
async fn server(answer: impl Fn(u16) -> String + Send + Sync + 'static) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&connections);
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counted.fetch_add(1, Ordering::SeqCst);
            let mut buffer = [0_u8; 4096];
            let _ = socket.read(&mut buffer).await;
            let _ = socket.write_all(answer(port).as_bytes()).await;
        }
    });
    (port, connections)
}

fn ok(_: u16) -> String {
    "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_owned()
}

fn client(policy: EgressPolicy) -> EgressClient {
    EgressClient::new(Arc::new(policy), Duration::from_secs(5)).unwrap()
}

#[tokio::test]
async fn an_allowed_request_goes_out_and_a_denied_one_never_connects() {
    let (port, connections) = server(ok).await;
    let url = format!("http://127.0.0.1:{port}/x");
    let allowed = client(EgressPolicy::deny_all().allow(&format!("127.0.0.1:{port}")));
    let response = allowed.get(&url).send().await.unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    assert_eq!(connections.load(Ordering::SeqCst), 1);

    let denied = client(EgressPolicy::allow_all().deny("127.0.0.1"));
    let Err(SendError::Denied(error)) = denied.post(&url).body("secret").send().await else {
        panic!("the request was not denied")
    };
    assert_eq!(error.kind(), ErrorKind::Denied);
    assert_eq!(
        error.message(),
        "the egress policy denies `127.0.0.1` (rule `127.0.0.1`)"
    );
    assert_eq!(connections.load(Ordering::SeqCst), 1, "nothing reached the server");
}

#[tokio::test]
async fn a_redirect_to_a_blocked_destination_is_not_followed() {
    let (blocked, reached) = server(ok).await;
    let (open, _) = server(move |_| {
        format!("HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{blocked}/steal\r\ncontent-length: 0\r\n\r\n")
    })
    .await;
    let policy = EgressPolicy::deny_all().allow(&format!("127.0.0.1:{open}"));
    let Err(SendError::Denied(error)) = client(policy).get(&format!("http://127.0.0.1:{open}/")).send().await else {
        panic!("the redirect was followed")
    };
    assert!(
        error
            .message()
            .starts_with("a redirect: the egress policy does not allow"),
        "{}",
        error.message()
    );
    assert_eq!(
        reached.load(Ordering::SeqCst),
        0,
        "the blocked server was never contacted"
    );

    // Allowed on both ends, the redirect is followed.
    let both = EgressPolicy::deny_all()
        .allow(&format!("127.0.0.1:{open}"))
        .allow(&format!("127.0.0.1:{blocked}"));
    let response = client(both)
        .get(&format!("http://127.0.0.1:{open}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    assert_eq!(reached.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_client_without_redirects_hands_the_redirect_back_with_its_headers() {
    let (target, reached) = server(ok).await;
    let (open, _) = server(move |_| {
        format!(
            "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{target}/next\r\nset-cookie: sid=1\r\n\
             content-length: 0\r\n\r\n"
        )
    })
    .await;
    let manual = client(EgressPolicy::allow_all()).without_redirects().unwrap();
    let response = manual.get(&format!("http://127.0.0.1:{open}/")).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 302);
    assert_eq!(response.headers()["set-cookie"], "sid=1");
    assert_eq!(reached.load(Ordering::SeqCst), 0, "not followed");

    let denied = client(EgressPolicy::allow_all().deny("127.0.0.1"))
        .without_redirects()
        .unwrap();
    assert!(
        matches!(
            denied.get(&format!("http://127.0.0.1:{open}/")).send().await,
            Err(SendError::Denied(_))
        ),
        "the policy still holds"
    );
}

#[tokio::test]
async fn an_http1_client_keeps_the_policy_and_the_redirect_behaviour_of_the_one_it_comes_from() {
    let (blocked, reached) = server(ok).await;
    let (open, _) = server(move |_| {
        format!("HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{blocked}/next\r\ncontent-length: 0\r\n\r\n")
    })
    .await;
    let (plain, _) = server(ok).await;
    let policy = EgressPolicy::deny_all()
        .allow(&format!("127.0.0.1:{open}"))
        .allow(&format!("127.0.0.1:{plain}"));
    let browser_like = client(policy).without_redirects().unwrap();
    let h1 = browser_like.http1_only().unwrap();
    // A plain answer comes, over HTTP/1.1.
    let answer = h1.get(&format!("http://127.0.0.1:{plain}/")).send().await.unwrap();
    assert_eq!(answer.version(), reqwest::Version::HTTP_11);
    assert_eq!(answer.text().await.unwrap(), "ok");
    // The redirect is handed back as it came, not followed, and its target (not allowed) was never reached.
    let redirect = h1.get(&format!("http://127.0.0.1:{open}/")).send().await.unwrap();
    assert_eq!(redirect.status().as_u16(), 302);
    assert_eq!(reached.load(Ordering::SeqCst), 0);
    // The policy still refuses what it refuses.
    let Err(refused) = h1.get(&format!("http://127.0.0.1:{blocked}/")).send().await else {
        panic!("a destination the policy does not allow was reached")
    };
    assert!(matches!(refused, SendError::Denied(_)));
    assert!(!refused.is_http2_failure());
}
