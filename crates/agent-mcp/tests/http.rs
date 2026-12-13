//! Streamable HTTP against a small server written here: JSON and SSE answers, the session and version headers, the
//! caller's headers, an ended session, refused credentials, the standing GET stream and the closing DELETE.
#![cfg(feature = "http")]
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use seshat_agent_mcp::http::{HeaderFuture, HeaderSource, HttpConfig};
use seshat_agent_mcp::{McpOptions, McpServer};
use seshat_agent_tools::CancellationToken;
use seshat_core_types::ErrorKind;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// One request as the server saw it.
#[derive(Clone, Debug)]
struct Seen {
    /// `GET`, `POST` or `DELETE`.
    method: String,
    headers: Vec<(String, String)>,
    /// `Null` for a request without a body.
    body: Value,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the server answers: status, extra headers, content type, body.
type Answer = (u16, Vec<(String, String)>, &'static str, String);
type Handler = Arc<dyn Fn(&Seen) -> Answer + Send + Sync>;

/// Serves `handler` on a local port; returns the URL and what it saw.
async fn serve(handler: Handler) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let (handler, log) = (Arc::clone(&handler), Arc::clone(&log));
            tokio::spawn(async move {
                let (read, mut write) = socket.into_split();
                let mut read = BufReader::new(read);
                loop {
                    let mut headers = Vec::new();
                    let mut line = String::new();
                    if read.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let method = line.split_whitespace().next().unwrap_or_default().to_owned();
                    loop {
                        line.clear();
                        read.read_line(&mut line).await.unwrap();
                        let Some((name, value)) = line.trim_end().split_once(": ") else {
                            break;
                        };
                        headers.push((name.to_ascii_lowercase(), value.to_owned()));
                    }
                    let length: usize = headers
                        .iter()
                        .find(|(name, _)| name == "content-length")
                        .map_or(0, |(_, value)| value.parse().unwrap());
                    let mut body = vec![0; length];
                    read.read_exact(&mut body).await.unwrap();
                    let seen = Seen {
                        method,
                        headers,
                        body: if body.is_empty() {
                            Value::Null
                        } else {
                            serde_json::from_slice(&body).unwrap()
                        },
                    };
                    log.lock().unwrap().push(seen.clone());
                    let (status, extra, kind, body) = handler(&seen);
                    let mut head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n",
                        body.len()
                    );
                    for (name, value) in extra {
                        let _ = write!(head, "{name}: {value}\r\n");
                    }
                    head.push_str("\r\n");
                    write.write_all(head.as_bytes()).await.unwrap();
                    write.write_all(body.as_bytes()).await.unwrap();
                }
            });
        }
    });
    (url, seen)
}

fn result(seen: &Seen, result: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": seen.body["id"], "result": result}).to_string()
}

/// A server that opens session `s<n>` at each `initialize`, answers `tools/list` as SSE and `tools/call` as JSON,
/// and forgets its sessions once `expire` is set.
fn handler(sessions: Arc<AtomicUsize>, expire: Arc<AtomicUsize>) -> Handler {
    Arc::new(move |seen| {
        let method = seen.body["method"].as_str().unwrap_or_default();
        let current = format!("s{}", sessions.load(Ordering::SeqCst));
        if method != "initialize" && seen.header("mcp-session-id") != Some(current.as_str()) {
            return (404, vec![], "text/plain", String::new());
        }
        match method {
            "initialize" => {
                let session = format!("s{}", sessions.fetch_add(1, Ordering::SeqCst) + 1);
                let init = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "web"}});
                (
                    200,
                    vec![("mcp-session-id".to_owned(), session)],
                    "application/json",
                    result(seen, &init),
                )
            }
            "notifications/initialized" => (202, vec![], "text/plain", String::new()),
            "tools/list" => {
                let tools = json!({"tools": [{"name": "time", "description": "The time."}]});
                let body = format!(": warming up\n\nevent: message\ndata: {}\n\n", result(seen, &tools));
                (200, vec![], "text/event-stream", body)
            }
            "tools/call" => {
                if expire.load(Ordering::SeqCst) == 1 {
                    expire.store(2, Ordering::SeqCst);
                    // Forget the session: the next request with it gets a 404.
                    sessions.fetch_add(1, Ordering::SeqCst);
                    return (404, vec![], "text/plain", String::new());
                }
                let text = json!({"content": [{"type": "text", "text": "noon"}]});
                (200, vec![], "application/json", result(seen, &text))
            }
            _ => (400, vec![], "text/plain", String::new()),
        }
    })
}

#[tokio::test]
async fn json_and_sse_answers_with_the_session_and_version_headers() {
    let (sessions, expire) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (url, seen) = serve(handler(sessions, expire)).await;
    let config = HttpConfig::new(url).header("Authorization", "Bearer test-token");
    let server = McpServer::http("web", config, McpOptions::default());
    let cancel = CancellationToken::new();
    let tools = server.tools(&cancel).await.unwrap();
    assert_eq!(tools[0].spec().name, "mcp__web__time", "read from an SSE answer");
    assert_eq!(server.call("time", json!({}), &cancel).await.text_content(), "noon");

    // The posts; the standing GET stream, which this server does not offer, comes beside them.
    let seen: Vec<Seen> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.method == "POST")
        .cloned()
        .collect();
    let methods: Vec<&str> = seen.iter().map(|s| s.body["method"].as_str().unwrap()).collect();
    assert_eq!(
        methods,
        ["initialize", "notifications/initialized", "tools/list", "tools/call"]
    );
    assert!(
        seen.iter()
            .all(|s| s.header("authorization") == Some("Bearer test-token"))
    );
    assert!(
        seen.iter()
            .all(|s| s.header("accept") == Some("application/json, text/event-stream"))
    );
    assert_eq!(seen[0].header("mcp-session-id"), None);
    assert_eq!(seen[0].header("mcp-protocol-version"), None, "not agreed yet");
    assert!(seen[1..].iter().all(|s| s.header("mcp-session-id") == Some("s1")));
    assert!(
        seen[1..]
            .iter()
            .all(|s| s.header("mcp-protocol-version") == Some("2025-06-18"))
    );
}

/// A token that is another one each time it is asked for, until it is withdrawn.
#[derive(Debug, Default)]
struct Renewed {
    asked: AtomicUsize,
    withdrawn: AtomicUsize,
}

impl HeaderSource for Renewed {
    fn headers(&self) -> HeaderFuture<'_> {
        Box::pin(async {
            if self.withdrawn.load(Ordering::SeqCst) == 1 {
                return Err(seshat_core_types::Error::new(ErrorKind::Auth, "the connection ended"));
            }
            let n = self.asked.fetch_add(1, Ordering::SeqCst);
            Ok(vec![("Authorization".to_owned(), format!("Bearer token-{n}"))])
        })
    }
}

#[tokio::test]
async fn a_header_source_is_asked_before_each_request() {
    let (sessions, expire) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (url, seen) = serve(handler(sessions, expire)).await;
    let source = Arc::new(Renewed::default());
    let config = HttpConfig::new(url)
        .header("Authorization", "Bearer replaced")
        .header("X-Kept", "yes")
        .with_header_source(Arc::clone(&source) as Arc<dyn HeaderSource>);
    let server = McpServer::http("web", config, McpOptions::default());
    let cancel = CancellationToken::new();
    server.tools(&cancel).await.unwrap();
    server.call("time", json!({}), &cancel).await;

    let posts = || -> Vec<Seen> {
        let seen = seen.lock().unwrap();
        seen.iter().filter(|s| s.method == "POST").cloned().collect()
    };
    let sent = posts();
    let tokens: Vec<&str> = sent.iter().filter_map(|s| s.header("authorization")).collect();
    assert_eq!(tokens.len(), sent.len());
    assert!(
        tokens.iter().all(|t| t.starts_with("Bearer token-")),
        "the source's header replaces the fixed one: {tokens:?}"
    );
    let mut distinct = tokens.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), tokens.len(), "asked anew each time: {tokens:?}");
    assert!(sent.iter().all(|s| s.header("x-kept") == Some("yes")));

    // Once the source gives nothing, no request leaves and the call says why.
    source.withdrawn.store(1, Ordering::SeqCst);
    let failed = server.call("time", json!({}), &cancel).await;
    assert!(
        failed.is_error && failed.text_content().contains("the connection ended"),
        "{}",
        failed.text_content()
    );
    assert_eq!(posts().len(), sent.len());
}

#[tokio::test]
async fn an_ended_session_is_opened_again_for_the_next_call() {
    let (sessions, expire) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (url, seen) = serve(handler(Arc::clone(&sessions), Arc::clone(&expire))).await;
    let server = McpServer::http("web", HttpConfig::new(url), McpOptions::default());
    let cancel = CancellationToken::new();
    assert_eq!(server.call("time", json!({}), &cancel).await.text_content(), "noon");
    expire.store(1, Ordering::SeqCst);
    let ended = server.call("time", json!({}), &cancel).await;
    assert!(
        ended.is_error && ended.text_content().contains("ended the session"),
        "{}",
        ended.text_content()
    );
    assert_eq!(server.call("time", json!({}), &cancel).await.text_content(), "noon");
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.header("mcp-session-id"), Some("s3"), "a new session");
}

#[tokio::test]
async fn refused_credentials_are_an_auth_error() {
    let (url, _) = serve(Arc::new(|_| (401, vec![], "text/plain", String::new()))).await;
    let server = McpServer::http("web", HttpConfig::new(url), McpOptions::default());
    let error = server.client().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
}

#[tokio::test]
async fn a_server_the_egress_policy_blocks_is_never_contacted() {
    let (url, seen) = serve(Arc::new(|_| (200, vec![], "application/json", String::new()))).await;
    let policy = Arc::new(seshat_core_egress::EgressPolicy::deny_all());
    let server = McpServer::http("web", HttpConfig::new(url).with_egress(policy), McpOptions::default());
    let error = server.client().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Denied);
    assert!(seen.lock().unwrap().is_empty());
}

/// A server whose session `s1` has a standing stream: each GET brings one `list_changed` notice (at most `streams`
/// times; then GET gets `405`), and the closing DELETE is answered 200.
fn listening(streams: usize) -> Handler {
    let served = Arc::new(AtomicUsize::new(0));
    Arc::new(move |seen| match (seen.method.as_str(), seen.body["method"].as_str()) {
        ("GET", _) if served.fetch_add(1, Ordering::SeqCst) < streams => {
            let notice = json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"});
            (200, vec![], "text/event-stream", format!("data: {notice}\n\n"))
        }
        ("GET", _) => (405, vec![], "text/plain", String::new()),
        ("DELETE", _) => (200, vec![], "text/plain", String::new()),
        (_, Some("initialize")) => {
            let init = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "live"}});
            (
                200,
                vec![("mcp-session-id".to_owned(), "s1".to_owned())],
                "application/json",
                result(seen, &init),
            )
        }
        (_, Some("tools/list")) => {
            let tools = json!({"tools": [{"name": "time", "description": "The time."}]});
            (200, vec![], "application/json", result(seen, &tools))
        }
        _ => (202, vec![], "text/plain", String::new()),
    })
}

/// Waits up to 5 s for `seen` to hold a request matching `wanted`.
async fn until(seen: &Arc<Mutex<Vec<Seen>>>, wanted: impl Fn(&Seen) -> bool) -> bool {
    for _ in 0..100 {
        if seen.lock().unwrap().iter().any(&wanted) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn the_standing_stream_brings_notices_and_the_session_ends_with_a_delete() {
    let (url, seen) = serve(listening(1)).await;
    let server = McpServer::http("live", HttpConfig::new(&url), McpOptions::default());
    let mut changes = server.changes();
    let tools = server.tools(&CancellationToken::new()).await.unwrap();
    assert_eq!(tools.len(), 1);
    tokio::time::timeout(std::time::Duration::from_secs(5), changes.changed())
        .await
        .expect("the notice from the standing stream")
        .unwrap();
    let get = seen
        .lock()
        .unwrap()
        .iter()
        .find(|request| request.method == "GET")
        .cloned()
        .unwrap();
    assert_eq!(get.header("mcp-session-id"), Some("s1"));
    assert_eq!(get.header("accept"), Some("text/event-stream"));
    assert_eq!(get.header("mcp-protocol-version"), Some("2025-06-18"));
    // After its one stream it is asked again, gets a 405, and is left alone.
    let gets = |seen: &Arc<Mutex<Vec<Seen>>>| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|request| request.method == "GET")
            .count()
    };
    for _ in 0..100 {
        if gets(&seen) >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(gets(&seen), 2);

    drop(tools);
    drop(server);
    assert!(
        until(&seen, |request| request.method == "DELETE"
            && request.header("mcp-session-id") == Some("s1"))
        .await,
        "the session is ended"
    );
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert_eq!(gets(&seen), 2, "one stream, one 405, no more");
}

#[tokio::test]
async fn a_server_without_a_standing_stream_is_asked_once() {
    let (url, seen) = serve(listening(0)).await;
    let server = McpServer::http("live", HttpConfig::new(&url), McpOptions::default());
    server.tools(&CancellationToken::new()).await.unwrap();
    assert!(until(&seen, |request| request.method == "GET").await);
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let gets = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.method == "GET")
        .count();
    assert_eq!(gets, 1, "a 405 is not asked again");
}
