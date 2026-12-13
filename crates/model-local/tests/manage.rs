//! Downloading, loading and unloading against a fake server that records what it is asked.
#![cfg(feature = "ollama")]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use futures_util::StreamExt;
use seshat_core_types::ErrorKind;
use seshat_model_local::ollama::resolve_url;
use seshat_model_local::{CancellationToken, LocalEngine, ModelManager, ModelState};

mod support;

use support::{Reply, engine, failure, ok, serve};

#[tokio::test]
async fn a_pull_streams_its_progress_even_when_a_line_is_cut_in_two() {
    let server = serve(vec![(
        "/api/pull",
        vec![Reply::Chunks(vec![
            "{\"status\":\"pulling manifest\"}\n{\"status\":\"pulling abc\",\"digest\":\"sha256:abc\",\"to",
            "tal\":1000,\"completed\":250}\n",
            "{\"status\":\"pulling abc\",\"digest\":\"sha256:abc\",\"total\":1000,\"completed\":1000}\n{\"status\":\"verifying sha256 digest\"}\n{\"status\":\"success\"}",
        ])],
    )])
    .await;
    let events: Vec<_> = server
        .engine()
        .pull("tiny:latest", CancellationToken::new())
        .collect()
        .await;
    let events: Vec<_> = events.into_iter().map(Result::unwrap).collect();
    let statuses: Vec<_> = events.iter().map(|event| event.status.as_str()).collect();
    assert_eq!(
        statuses,
        [
            "pulling manifest",
            "pulling abc",
            "pulling abc",
            "verifying sha256 digest",
            "success"
        ]
    );
    assert_eq!((events[1].total, events[1].completed), (Some(1000), Some(250)));
    assert_eq!(events[1].digest.as_deref(), Some("sha256:abc"));
    assert!(events.last().unwrap().is_done());
    assert!(!events[0].is_done());
    let sent = server.requests("/api/pull");
    assert_eq!(sent[0]["model"], "tiny:latest");
    assert_eq!(sent[0]["stream"], true);
}

#[tokio::test]
async fn a_pull_that_fails_in_the_stream_says_why() {
    let server = serve(vec![(
        "/api/pull",
        vec![Reply::Chunks(vec![
            "{\"status\":\"pulling manifest\"}\n",
            "{\"error\":\"pull model manifest: file does not exist\"}\n",
        ])],
    )])
    .await;
    let mut events = server.engine().pull("nope", CancellationToken::new());
    assert_eq!(events.next().await.unwrap().unwrap().status, "pulling manifest");
    let error = events.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
    assert!(error.message().contains("file does not exist"), "{}", error.message());
}

#[tokio::test]
async fn a_pull_refused_before_it_starts_is_an_error_item() {
    let server = serve(vec![(
        "/api/pull",
        vec![failure("500 Internal Server Error", r#"{"error":"disk full"}"#)],
    )])
    .await;
    let mut events = server.engine().pull("big", CancellationToken::new());
    let error = events.next().await.unwrap().unwrap_err();
    assert!(error.message().contains("disk full"), "{}", error.message());
    assert!(events.next().await.is_none());
}

#[tokio::test]
async fn a_cancelled_pull_stops() {
    let server = serve(vec![(
        "/api/pull",
        vec![Reply::Stall("{\"status\":\"pulling manifest\"}\n")],
    )])
    .await;
    let cancel = CancellationToken::new();
    let mut events = server.engine().pull("slow", cancel.clone());
    assert!(events.next().await.unwrap().is_ok());
    cancel.cancel();
    let next = tokio::time::timeout(Duration::from_secs(5), events.next())
        .await
        .unwrap();
    assert_eq!(next.unwrap().unwrap_err().kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn load_sends_an_empty_generation_with_the_keep_alive() {
    let server = serve(vec![(
        "/api/generate",
        vec![ok(r#"{"done":true,"done_reason":"load"}"#)],
    )])
    .await;
    server
        .engine()
        .load("lfm3", Some(Duration::from_mins(5)))
        .await
        .unwrap();
    let sent = server.requests("/api/generate");
    assert_eq!(sent[0]["model"], "lfm3");
    assert_eq!(sent[0]["keep_alive"], 300);
    assert!(sent[0].get("prompt").is_none());
}

#[tokio::test]
async fn load_falls_back_to_an_embedding_for_a_model_that_cannot_generate() {
    let server = serve(vec![
        (
            "/api/generate",
            vec![failure(
                "400 Bad Request",
                r#"{"error":"emb does not support generate"}"#,
            )],
        ),
        ("/api/embed", vec![ok(r#"{"model":"emb","embeddings":[[0.1]]}"#)]),
    ])
    .await;
    server.engine().load("emb", None).await.unwrap();
    let sent = server.requests("/api/embed");
    assert_eq!(sent[0]["model"], "emb");
    assert!(sent[0].get("keep_alive").is_none());
}

#[tokio::test]
async fn load_of_a_model_that_is_not_installed_is_invalid_input() {
    let server = serve(vec![(
        "/api/generate",
        vec![failure("404 Not Found", r#"{"error":"model x not found"}"#)],
    )])
    .await;
    let error = server.engine().load("x", None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

#[tokio::test]
async fn unload_sets_the_keep_alive_to_zero() {
    let server = serve(vec![(
        "/api/generate",
        vec![ok(r#"{"done":true,"done_reason":"unload"}"#)],
    )])
    .await;
    server.engine().unload("lfm3").await.unwrap();
    assert_eq!(server.requests("/api/generate")[0]["keep_alive"], 0);
}

#[tokio::test]
async fn state_tells_missing_installed_and_loaded() {
    let tags = r#"{"models":[{"name":"a:latest","size":1,"details":{}},{"name":"b:latest","size":1,"details":{}}]}"#;
    let ps = r#"{"models":[{"name":"b:latest","size":1,"size_vram":1,"context_length":4096,"details":{}}]}"#;
    let server = serve(vec![("/api/tags", vec![ok(tags)]), ("/api/ps", vec![ok(ps)])]).await;
    let engine = server.engine();
    assert_eq!(engine.state("a").await.unwrap(), ModelState::Installed);
    assert_eq!(engine.state("b:latest").await.unwrap(), ModelState::Loaded);
    assert_eq!(engine.state("c").await.unwrap(), ModelState::NotInstalled);
}

/// A real Ollama, with `SESHAT_LIVE_TESTS=1`. It pulls, loads and unloads the first installed model (a model already
/// there answers a pull at once, so nothing big is downloaded; `SESHAT_LIVE_OLLAMA_PULL` names a small model to really
/// download).
#[tokio::test]
async fn live_management() {
    if std::env::var("SESHAT_LIVE_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set SESHAT_LIVE_TESTS=1 to run it");
        return;
    }
    let url = resolve_url(std::env::var("SESHAT_LIVE_OLLAMA_URL").ok().as_deref());
    let engine = engine(&url);
    let installed = engine.installed().await.unwrap();
    assert!(!installed.is_empty(), "no model installed on {url}");
    let name = installed[0].name.clone();

    let target = std::env::var("SESHAT_LIVE_OLLAMA_PULL").unwrap_or_else(|_| name.clone());
    let mut events = engine.pull(&target, CancellationToken::new());
    let mut last = None;
    while let Some(event) = events.next().await {
        last = Some(event.unwrap());
    }
    assert!(last.unwrap().is_done(), "the pull of {target} did not end in success");
    assert_ne!(engine.state(&target).await.unwrap(), ModelState::NotInstalled);

    engine.load(&name, Some(Duration::from_mins(1))).await.unwrap();
    assert_eq!(engine.state(&name).await.unwrap(), ModelState::Loaded);
    engine.unload(&name).await.unwrap();
    for _ in 0..20 {
        if engine.state(&name).await.unwrap() == ModelState::Installed {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{name} is still loaded after unload");
}

#[tokio::test]
async fn importing_a_gguf_creates_the_model_from_its_blob() {
    let sha = "ab".repeat(32);
    let blob = Box::leak(format!("/api/blobs/sha256:{sha}").into_boxed_str());
    // Ollama already holds the blob (the check answers 200): only the model is created.
    let server = serve(vec![
        (&*blob, vec![Reply::Full("200 OK", String::new())]),
        (
            "/api/create",
            vec![Reply::Chunks(vec![
                "{\"status\":\"parsing GGUF\"}\n{\"status\":\"using existing layer sha256:abc\"}\n",
                "{\"status\":\"writing manifest\"}\n{\"status\":\"success\"}",
            ])],
        ),
    ])
    .await;
    let events: Vec<_> = server
        .engine()
        .import(
            "gemma-3-4b-it-gguf:q4_k_m",
            std::path::Path::new("models/o--r/m-Q4_K_M.gguf"),
            &sha.to_uppercase(),
            CancellationToken::new(),
        )
        .collect()
        .await;
    let events: Vec<_> = events.into_iter().map(Result::unwrap).collect();
    assert!(events.last().unwrap().is_done());
    let sent = server.requests("/api/create");
    assert_eq!(sent[0]["model"], "gemma-3-4b-it-gguf:q4_k_m");
    assert_eq!(sent[0]["files"]["m-Q4_K_M.gguf"], format!("sha256:{sha}"));
    assert_eq!(sent[0]["stream"], true);
}

#[tokio::test]
async fn a_model_is_deleted_by_name_and_an_unknown_one_is_refused() {
    let server = serve(vec![(
        "/api/delete",
        vec![
            ok(""),
            failure("404 Not Found", "{\"error\":\"model 'nope' not found\"}"),
        ],
    )])
    .await;
    let engine = server.engine();
    engine.delete("tiny:latest").await.unwrap();
    assert_eq!(server.requests("/api/delete")[0]["model"], "tiny:latest");
    let error = engine.delete("nope").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}
