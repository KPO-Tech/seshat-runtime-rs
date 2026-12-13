//! The Hugging Face source against a fake Hub.
#![cfg(feature = "huggingface")]
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::ErrorKind;
use seshat_model_local::huggingface::{Fit, HubClient, fit, quantisation_of};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Route = (&'static str, &'static str, &'static str);

/// Serves `routes` (path without query, status, body). Returns the address and the request heads it saw.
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
                let target = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let path = target.split('?').next().unwrap_or("").to_owned();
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

fn hub(url: String) -> HubClient {
    HubClient::new(
        EgressClient::new(Arc::new(EgressPolicy::default()), Duration::from_secs(5)).unwrap(),
        url,
    )
}

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

const SEARCH: &str = r#"[
 {"id":"unsloth/gemma-3-4b-it-GGUF","downloads":900,"likes":12,"gated":false},
 {"modelId":"google/gemma-3-4b-it-qat-q4_0-gguf","downloads":300,"likes":40,"gated":"manual"}
]"#;

const TREE: &str = r#"[
 {"type":"file","path":"README.md","size":900},
 {"type":"file","path":"gemma-3-4b-it-Q8_0.gguf","size":4130000000,"lfs":{"oid":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","size":4130000000}},
 {"type":"file","path":"gemma-3-4b-it-Q4_K_M.gguf","size":2490000000,"lfs":{"oid":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":2490000000}},
 {"type":"file","path":"mmproj-F16.gguf","size":851000000,"lfs":{"oid":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","size":851000000}},
 {"type":"file","path":"big-Q6_K-00002-of-00002.gguf","size":3000,"lfs":{"oid":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","size":3000}},
 {"type":"file","path":"big-Q6_K-00001-of-00002.gguf","size":5000,"lfs":{"oid":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","size":5000}},
 {"type":"directory","path":"images"}
]"#;

#[test]
fn quantisations_are_read_from_names_and_folders() {
    for (path, want) in [
        ("gemma-3-4b-it-Q4_K_M.gguf", Some("Q4_K_M")),
        ("model.Q5_K_S.gguf", Some("Q5_K_S")),
        ("Qwen3-8B-IQ3_XXS.gguf", Some("IQ3_XXS")),
        ("model-BF16.gguf", Some("BF16")),
        ("model-f16.gguf", Some("F16")),
        ("Q4_K_M/model-00001-of-00002.gguf", Some("Q4_K_M")),
        ("model-Q4_K.gguf", Some("Q4_K")),
        ("SmolLM2-135M-Instruct-Q4_0_4_8.gguf", Some("Q4_0_4_8")),
        ("SmolLM2-135M-Instruct-Q2_K_L.gguf", Some("Q2_K_L")),
        ("m-UD-Q4_K_XL.gguf", Some("Q4_K_XL")),
        ("model-Q8_0-00001-of-00004.gguf", Some("Q8_0")),
        ("mistral-7b-instruct.gguf", None),
        ("LlamaQ4_K_Mish.gguf", None),
    ] {
        assert_eq!(quantisation_of(path).as_deref(), want, "{path}");
    }
}

#[test]
fn fit_says_fits_tight_or_too_big() {
    let gib = 1024 * 1024 * 1024;
    assert_eq!(fit(2 * gib, 8 * gib), Fit::Fits);
    assert_eq!(fit(2 * gib, 2 * gib + gib / 4), Fit::Tight);
    assert_eq!(fit(9 * gib, 8 * gib), Fit::TooBig);
}

#[tokio::test]
async fn search_lists_repositories_with_their_gating() {
    let (url, seen) = serve(vec![("/api/models", "200 OK", SEARCH)]).await;
    let repos = hub(url).with_token("hf_secret").search("gemma 3", 20).await.unwrap();
    assert_eq!(repos.len(), 2);
    assert_eq!(repos[0].id, "unsloth/gemma-3-4b-it-GGUF");
    assert_eq!(repos[0].downloads, 900);
    assert!(!repos[0].gated);
    assert_eq!(repos[1].id, "google/gemma-3-4b-it-qat-q4_0-gguf");
    assert!(repos[1].gated);
    let head = seen.lock().unwrap()[0].clone();
    assert!(head.contains("search=gemma%203"), "{head}");
    assert!(head.contains("filter=gguf"), "{head}");
    assert!(
        head.to_ascii_lowercase().contains("authorization: bearer hf_secret"),
        "{head}"
    );
}

#[tokio::test]
async fn variants_group_split_files_and_put_projectors_last() {
    let (url, _) = serve(vec![("/api/models/o/r/tree/main", "200 OK", TREE)]).await;
    let client = hub(url.clone());
    let variants = client.variants("o/r").await.unwrap();
    let names: Vec<_> = variants
        .iter()
        .map(|v| (v.quantisation.clone().unwrap(), v.projector, v.files.len()))
        .collect();
    assert_eq!(
        names,
        [
            ("Q6_K".to_owned(), false, 2),
            ("Q4_K_M".to_owned(), false, 1),
            ("Q8_0".to_owned(), false, 1),
            ("F16".to_owned(), true, 1)
        ]
    );
    let split = &variants[0];
    assert_eq!(split.size(), 8000);
    assert_eq!(split.entry_file().unwrap().path, "big-Q6_K-00001-of-00002.gguf");
    assert_eq!(variants[1].files[0].sha256.as_deref(), Some(SHA_A));
    assert_eq!(variants[2].files[0].sha256.as_deref(), Some(SHA_B));

    let dir = std::path::Path::new("models");
    let requests = client.requests(&variants[1], dir);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].url,
        format!("{url}/o/r/resolve/main/gemma-3-4b-it-Q4_K_M.gguf")
    );
    assert_eq!(requests[0].dest, dir.join("o--r").join("gemma-3-4b-it-Q4_K_M.gguf"));
    assert_eq!(requests[0].sha256.as_deref(), Some(SHA_A));
}

#[tokio::test]
async fn missing_and_gated_repositories_are_told_apart() {
    let (url, _) = serve(vec![("/api/models/o/gated/tree/main", "401 Unauthorized", "{}")]).await;
    let client = hub(url);
    assert_eq!(client.variants("o/gated").await.unwrap_err().kind(), ErrorKind::Auth);
    assert_eq!(
        client.variants("o/none").await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}

/// Against the real Hub, when `SESHAT_LIVE_HF=1` (it needs the network, no token).
#[tokio::test]
async fn live_search_and_files() {
    if std::env::var("SESHAT_LIVE_HF").as_deref() != Ok("1") {
        return;
    }
    let client = hub("https://huggingface.co".to_owned());
    let repos = client.search("gemma-3-4b", 3).await.unwrap();
    assert!(!repos.is_empty());
    let variants = client.variants("unsloth/gemma-3-4b-it-GGUF").await.unwrap();
    let q4 = variants
        .iter()
        .find(|v| v.quantisation.as_deref() == Some("Q4_K_M"))
        .unwrap();
    assert!(q4.size() > 1_000_000_000);
    assert_eq!(q4.files[0].sha256.as_deref().map(str::len), Some(64));
    assert!(variants.iter().any(|v| v.projector));
}
