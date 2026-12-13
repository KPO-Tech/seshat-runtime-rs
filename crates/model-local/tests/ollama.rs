//! The Ollama engine against a fake server that answers with answers recorded from a real Ollama (0.40.16).
#![cfg(feature = "ollama")]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::ErrorKind;
use seshat_model_local::ollama::{DEFAULT_URL, OllamaEngine, resolve_url};
use seshat_model_local::{Capability, LocalEngine, Memory};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Reads one request: its head, and its body when it has a `Content-Length`.
async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<(String, String)> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = socket.read(&mut buffer).await.unwrap();
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
        let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&data[..end]).to_string();
        let length = head
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|value| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        if data.len() >= end + 4 + length {
            let body = String::from_utf8_lossy(&data[end + 4..end + 4 + length]).to_string();
            return Some((head, body));
        }
    }
}

fn reply(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Serves the recorded answers by path (and, for `/api/show`, by the model in the body). Anything else is a 404.
async fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let Some((head, body)) = read_request(&mut socket).await else {
                    return;
                };
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let fixture = match path.as_str() {
                    "/api/version" => Some("version"),
                    "/api/tags" => Some("tags"),
                    "/api/ps" => Some("ps"),
                    "/api/show" if body.contains("embeddinggemma-2") => Some("show_first"),
                    "/api/show" if body.contains("lfm3-omni") => Some("show_omni"),
                    "/api/show" if body.contains("\"lfm3") => Some("show_lfm3"),
                    _ => None,
                };
                let response = match fixture {
                    Some(name) => {
                        let file = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
                        reply("200 OK", &std::fs::read_to_string(file).unwrap())
                    }
                    None => reply("404 Not Found", r#"{"error":"model not found"}"#),
                };
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.shutdown().await.ok();
            });
        }
    });
    url
}

fn engine(url: &str) -> OllamaEngine {
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(2)).unwrap();
    OllamaEngine::new(client, url)
}

#[tokio::test]
async fn detect_reads_the_version() {
    let url = serve().await;
    let found = engine(&url).detect().await.unwrap();
    assert_eq!(found.version.as_deref(), Some("0.40.16"));
    assert_eq!(found.url, url);
}

#[tokio::test]
async fn detect_says_unavailable_when_nothing_listens() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let error = engine(&url).detect().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unavailable);
}

#[tokio::test]
async fn detect_is_denied_by_the_egress_policy() {
    let url = serve().await;
    let client = EgressClient::new(Arc::new(EgressPolicy::deny_all()), Duration::from_secs(2)).unwrap();
    let error = OllamaEngine::new(client, url).detect().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Denied);
}

#[tokio::test]
async fn installed_lists_models_with_what_a_listing_tells() {
    let url = serve().await;
    let models = engine(&url).installed().await.unwrap();
    let names: Vec<_> = models.iter().map(|model| model.name.as_str()).collect();
    assert_eq!(names, ["embeddinggemma-2:latest", "lfm3-omni:latest", "lfm3:latest"]);
    let embedding = &models[0];
    assert_eq!(embedding.family.as_deref(), Some("gemma-embedding2"));
    assert_eq!(embedding.parameters, Some(271_000_000));
    assert_eq!(embedding.quantisation.as_deref(), Some("Q8_0"));
    assert_eq!(embedding.size, Some(1_284_852_670));
    assert!(embedding.capabilities.contains(&Capability::Embeddings));
    assert!(!embedding.is_loaded());
    assert_eq!(models[2].parameters, Some(1_700_000_000));
    assert!(models[2].capabilities.contains(&Capability::Text));
}

#[tokio::test]
async fn loaded_reports_memory_and_context() {
    let url = serve().await;
    let models = engine(&url).loaded().await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].name, "lfm3:latest");
    assert_eq!(models[0].context_set, Some(4096));
    let memory = models[0].memory.unwrap();
    assert_eq!(
        memory,
        Memory {
            total: 1_168_900_095,
            vram: 1_168_900_095
        }
    );
    assert_eq!(memory.ram(), 0);
}

#[tokio::test]
async fn describe_an_embedding_model() {
    let url = serve().await;
    let model = engine(&url).describe("embeddinggemma-2").await.unwrap();
    assert_eq!(model.name, "embeddinggemma-2:latest");
    assert_eq!(model.architecture.as_deref(), Some("gemma-embedding2"));
    assert_eq!(model.parameters, Some(271_002_648));
    assert_eq!(model.context_max, Some(262_144));
    assert_eq!(model.embedding_size, Some(768));
    assert_eq!(model.size, Some(1_284_852_670));
    assert_eq!(
        model.capabilities,
        [Capability::Embeddings, Capability::Vision, Capability::AudioIn].into()
    );
}

#[tokio::test]
async fn describe_an_omni_model_with_several_capabilities() {
    let url = serve().await;
    let model = engine(&url).describe("lfm3-omni:latest").await.unwrap();
    assert_eq!(model.context_max, Some(128_000));
    assert_eq!(model.embedding_size, Some(2048));
    assert_eq!(
        model.capabilities,
        [
            Capability::Text,
            Capability::Vision,
            Capability::AudioIn,
            Capability::AudioOut,
            Capability::Tools
        ]
        .into()
    );
}

#[tokio::test]
async fn describe_a_loaded_model_carries_its_memory() {
    let url = serve().await;
    let model = engine(&url).describe("lfm3").await.unwrap();
    assert_eq!(
        model.capabilities,
        [Capability::Text, Capability::Tools, Capability::Reasoning].into()
    );
    assert_eq!(model.context_max, Some(262_144));
    assert_eq!(model.context_set, Some(4096));
    assert!(model.is_loaded());
}

#[tokio::test]
async fn describe_an_unknown_model_is_invalid_input() {
    let url = serve().await;
    let error = engine(&url).describe("nope").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert!(error.message().contains("not found"), "{}", error.message());
}

#[test]
fn the_address_comes_from_ollama_host() {
    assert_eq!(resolve_url(None), DEFAULT_URL);
    assert_eq!(resolve_url(Some("  ")), DEFAULT_URL);
    assert_eq!(resolve_url(Some("127.0.0.1:11500")), "http://127.0.0.1:11500");
    assert_eq!(resolve_url(Some("https://gpu.lan:11434/")), "https://gpu.lan:11434");
}

/// A real Ollama, with `SESHAT_LIVE_TESTS=1` (and `SESHAT_LIVE_OLLAMA_URL` for another address than the default).
#[tokio::test]
async fn live_discovery() {
    if std::env::var("SESHAT_LIVE_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set SESHAT_LIVE_TESTS=1 to run it");
        return;
    }
    let url = resolve_url(std::env::var("SESHAT_LIVE_OLLAMA_URL").ok().as_deref());
    let engine = engine(&url);
    let found = engine.detect().await.unwrap();
    assert!(found.version.is_some());
    let installed = engine.installed().await.unwrap();
    assert!(!installed.is_empty(), "no model installed on {url}");
    let model = engine.describe(&installed[0].name).await.unwrap();
    assert!(
        model.architecture.is_some() && !model.capabilities.is_empty(),
        "{model:?}"
    );
}
