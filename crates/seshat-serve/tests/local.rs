//! The local-models routes on a real port, against a fake Hugging Face: search, variants with their fit, a download that
//! is followed to its end, what is refused, and the settings.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TOKEN: &str = "local-token";

/// The SHA-256 of `hello`.
const HELLO_SHA: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

/// A fake Hub: the search, the tree of `o/r` and the file itself (`hello`).
async fn hub() -> String {
    let tree = format!(
        r#"[{{"type":"file","path":"m-Q4_K_M.gguf","size":5,"lfs":{{"oid":"{HELLO_SHA}","size":5}}}},{{"type":"file","path":"mmproj-F16.gguf","size":5,"lfs":{{"oid":"{HELLO_SHA}","size":5}}}}]"#
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let tree = tree.clone();
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buffer = [0u8; 4096];
                while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buffer[..n]);
                }
                let head = String::from_utf8_lossy(&data).to_string();
                let target = head.split_whitespace().nth(1).unwrap_or("");
                let path = target.split('?').next().unwrap_or("");
                let (status, body) = match path {
                    "/api/models" => (
                        "200 OK",
                        r#"[{"id":"o/r","downloads":5,"likes":1,"gated":false}]"#.to_owned(),
                    ),
                    "/api/models/o/r/tree/main" => ("200 OK", tree),
                    "/o/r/resolve/main/m-Q4_K_M.gguf" | "/o/r/resolve/main/mmproj-F16.gguf" => {
                        ("200 OK", "hello".to_owned())
                    }
                    "/api/models/o/gated/tree/main" => ("401 Unauthorized", "{}".to_owned()),
                    _ => ("404 Not Found", "{}".to_owned()),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            });
        }
    });
    url
}

struct Server {
    base: String,
    client: EgressClient,
    dir: tempfile::TempDir,
}

async fn start() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap().with_hub_url(hub().await));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(host, listener, ServeConfig::new(TOKEN), std::future::pending()));
    Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
        dir,
    }
}

impl Server {
    async fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Response {
        let mut request = self
            .client
            .request(method, &format!("{}/api/v1{path}", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            );
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string());
        }
        request.timeout(Duration::from_secs(20)).send().await.unwrap()
    }
}

async fn json(response: Response) -> Value {
    serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
}

#[tokio::test]
async fn a_model_is_searched_checked_against_the_machine_downloaded_and_followed() {
    let server = start().await;
    let models = server.dir.path().join("my models");
    let set = server
        .send(
            Method::PUT,
            "/local/settings",
            Some(&json!({"models_dir": models.to_string_lossy(), "hub_token": "hf_secret"})),
        )
        .await;
    let set = json(set).await;
    assert_eq!(set["models_dir"], models.to_string_lossy().as_ref());
    assert!(!set.to_string().contains("hf_secret"), "the token is never given back");

    let found = json(server.send(Method::GET, "/local/models/search?q=gemma", None).await).await;
    assert_eq!(found["repos"][0]["id"], "o/r");
    assert_eq!(
        server.send(Method::GET, "/local/models/search?q=", None).await.status(),
        StatusCode::BAD_REQUEST
    );

    let variants = json(server.send(Method::GET, "/local/models/variants?repo=o/r", None).await).await;
    assert_eq!(variants["variants"][0]["quantisation"], "Q4_K_M");
    assert_eq!(variants["variants"][0]["size"], 5);
    assert_eq!(variants["variants"][0]["fit"], "fits");
    assert_eq!(variants["variants"][1]["projector"], true);
    assert!(variants["machine"]["ram_total"].as_u64().unwrap() > 0);

    let started = server
        .send(
            Method::POST,
            "/local/downloads",
            Some(&json!({"repo": "o/r", "quantisation": "q4_k_m"})),
        )
        .await;
    assert_eq!(started.status(), StatusCode::ACCEPTED);
    let started = json(started).await;
    assert_eq!(
        (started["repo"].as_str(), started["total"].as_u64()),
        (Some("o/r"), Some(5))
    );

    let mut done = Value::Null;
    for _ in 0..100 {
        let list = json(server.send(Method::GET, "/local/downloads", None).await).await;
        if list["downloads"][0]["state"] == "done" {
            done = list["downloads"][0].clone();
            break;
        }
        assert_ne!(list["downloads"][0]["state"], "failed", "{list}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(done["downloaded"], 5, "{done}");
    let path = done["path"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "hello");
    assert!(std::path::Path::new(path).starts_with(&models));

    // The projector is its own download.
    let projector = server
        .send(
            Method::POST,
            "/local/downloads",
            Some(&json!({"repo": "o/r", "quantisation": "F16", "projector": true})),
        )
        .await;
    assert_eq!(projector.status(), StatusCode::ACCEPTED);
}

#[tokio::test]
async fn what_cannot_be_downloaded_is_refused_and_a_refused_token_is_not_a_logout() {
    let server = start().await;
    let bad = server
        .send(
            Method::POST,
            "/local/downloads",
            Some(&json!({"repo": "o/r", "quantisation": "Q9_Z"})),
        )
        .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let odd = server
        .send(
            Method::POST,
            "/local/downloads",
            Some(&json!({"repo": "../x", "quantisation": "Q4_K_M"})),
        )
        .await;
    assert_eq!(odd.status(), StatusCode::BAD_REQUEST);
    let gated = server
        .send(Method::GET, "/local/models/variants?repo=o/gated", None)
        .await;
    assert_eq!(
        gated.status(),
        StatusCode::FORBIDDEN,
        "a 401 would end the page's own session"
    );
    let none = server.send(Method::DELETE, "/local/downloads/dl-9", None).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
}
