//! The llama.cpp and vLLM engines against a fake server that answers by path.
#![cfg(all(feature = "llamacpp", feature = "vllm"))]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::ErrorKind;
use seshat_model_local::llamacpp::LlamaCppEngine;
use seshat_model_local::vllm::VllmEngine;
use seshat_model_local::{Capability, LocalEngine};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Route = (&'static str, &'static str, &'static str);

/// Serves `routes` (path, status, body); any other path is a 404. Returns the address and the heads it saw.
async fn serve(routes: Vec<Route>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let routes = routes.clone();
            let log = Arc::clone(&log);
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
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                log.lock().unwrap().push(head);
                let (status, body) = routes
                    .iter()
                    .find(|(p, _, _)| *p == path)
                    .map_or(("404 Not Found", "{}"), |(_, s, b)| (*s, *b));
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            });
        }
    });
    (url, seen)
}

fn client() -> EgressClient {
    EgressClient::new(Arc::new(EgressPolicy::default()), Duration::from_secs(5)).unwrap()
}

const LLAMA_MODELS: &str = r#"{"object":"list","data":[{"id":"gemma-3-4b-it-Q4_K_M.gguf","object":"model","meta":{"n_ctx_train":131072,"n_params":3880000000,"n_embd":2560,"size":2489894016}}]}"#;
const LLAMA_PROPS: &str = r#"{"build_info":"b6123-abcdef","default_generation_settings":{"n_ctx":8192},"modalities":{"vision":true,"audio":false}}"#;

#[tokio::test]
async fn llamacpp_is_detected_and_described() {
    let (url, _) = serve(vec![
        ("/health", "200 OK", r#"{"status":"ok"}"#),
        ("/props", "200 OK", LLAMA_PROPS),
        ("/v1/models", "200 OK", LLAMA_MODELS),
    ])
    .await;
    let engine = LlamaCppEngine::new(client(), url.clone());
    let detected = engine.detect().await.unwrap();
    assert_eq!(detected.version.as_deref(), Some("b6123-abcdef"));
    assert_eq!(detected.url, url);

    let model = engine.describe("gemma-3-4b-it-Q4_K_M.gguf").await.unwrap();
    assert_eq!(model.context_max, Some(131_072));
    assert_eq!(model.context_set, Some(8192));
    assert_eq!(model.parameters, Some(3_880_000_000));
    assert!(model.capabilities.contains(&Capability::Text));
    assert!(model.capabilities.contains(&Capability::Vision));
    assert!(!model.capabilities.contains(&Capability::AudioIn));
    assert_eq!(engine.installed().await.unwrap().len(), 1);
    assert_eq!(engine.loaded().await.unwrap()[0].context_set, Some(8192));
    assert_eq!(
        engine.describe("nope").await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}

#[tokio::test]
async fn llamacpp_works_without_props_and_says_when_it_is_loading() {
    let (url, _) = serve(vec![
        ("/health", "200 OK", "{}"),
        ("/v1/models", "200 OK", LLAMA_MODELS),
    ])
    .await;
    let engine = LlamaCppEngine::new(client(), url);
    assert_eq!(engine.detect().await.unwrap().version, None);
    let model = engine.describe("gemma-3-4b-it-Q4_K_M.gguf").await.unwrap();
    assert_eq!(model.context_set, None);

    let (url, _) = serve(vec![(
        "/health",
        "503 Service Unavailable",
        r#"{"error":{"message":"Loading model"}}"#,
    )])
    .await;
    let loading = LlamaCppEngine::new(client(), url).detect().await.unwrap_err();
    assert_eq!(loading.kind(), ErrorKind::Unavailable);
}

#[tokio::test]
async fn vllm_is_detected_and_lists_its_model() {
    let (url, _) = serve(vec![
        ("/version", "200 OK", r#"{"version":"0.10.1"}"#),
        (
            "/v1/models",
            "200 OK",
            r#"{"object":"list","data":[{"id":"Qwen/Qwen3-8B","object":"model","max_model_len":40960}]}"#,
        ),
    ])
    .await;
    let engine = VllmEngine::new(client(), url);
    assert_eq!(engine.detect().await.unwrap().version.as_deref(), Some("0.10.1"));
    let model = engine.describe("Qwen/Qwen3-8B").await.unwrap();
    assert_eq!(model.context_max, Some(40_960));
    assert_eq!(engine.loaded().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_key_is_sent_as_a_bearer_token_and_a_refusal_is_auth() {
    let (url, seen) = serve(vec![("/version", "401 Unauthorized", "{}")]).await;
    let engine = VllmEngine::new(client(), url).with_api_key("secret");
    assert_eq!(engine.detect().await.unwrap_err().kind(), ErrorKind::Auth);
    let head = seen.lock().unwrap()[0].to_ascii_lowercase();
    assert!(head.contains("authorization: bearer secret"), "{head}");
}

#[tokio::test]
async fn nothing_listening_is_unavailable() {
    let engine = VllmEngine::new(client(), "http://127.0.0.1:1");
    assert_eq!(engine.detect().await.unwrap_err().kind(), ErrorKind::Unavailable);
}

#[test]
fn addresses_resolve() {
    assert_eq!(seshat_model_local::llamacpp::resolve_url(None), "http://localhost:8080");
    assert_eq!(
        seshat_model_local::vllm::resolve_url(Some("gpu-box:9000/")),
        "http://gpu-box:9000"
    );
}
