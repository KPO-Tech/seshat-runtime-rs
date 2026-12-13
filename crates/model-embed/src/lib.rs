//! Embeddings (phase 20.3): texts in, vectors out. An [`Embedder`] knows nothing of where it runs: [`OllamaEmbedder`] asks a
//! local Ollama (`/api/embed`), [`OpenAiEmbedder`] any provider that speaks OpenAI's `/embeddings` (OpenAI, Z.AI, a vLLM or
//! llama.cpp server, many others). The host chooses which from the person's settings; with none, nothing here is called.
//!
//! Models differ in how a text must be presented: some want a prefix on the question and another on the stored text, and a
//! model used without it is measurably worse. [`Prefixes::for_model`] knows the common ones.

// OpenAI, Ollama and the like are names, not code.
#![allow(clippy::doc_markdown)]

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, SendError};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_local::ollama::OllamaEngine;

/// A future an embedder returns.
pub type EmbedFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// What a text is for: a stored text, or a question looking for stored texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A text that is kept and searched (a memory, a passage).
    Document,
    /// What the person or the agent is looking for.
    Query,
}

/// Turns texts into vectors.
pub trait Embedder: Send + Sync {
    /// The model that makes the vectors: two models' vectors are never compared, so a vector is kept with this name.
    fn model(&self) -> &str;

    /// One vector per text, in order. Texts of any length are accepted; the model decides what it can read.
    ///
    /// # Errors
    ///
    /// The engine or provider does not answer, refuses, or answers something that is not one vector per text.
    fn embed<'a>(&'a self, texts: &'a [String], kind: Kind) -> EmbedFuture<'a, Vec<Vec<f32>>>;
}

/// The text put before a stored text and before a question, for a model that wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Prefixes {
    /// Before a stored text.
    pub document: &'static str,
    /// Before a question.
    pub query: &'static str,
}

impl Prefixes {
    /// The prefixes the model's maker documents, by the model's name; none for a model that takes the text as it is
    /// (`bge-m3`, OpenAI's and Z.AI's embeddings). Measured on the French set (phase 20): `embeddinggemma` is better with its
    /// prefixes (0.89 against 0.84 of questions answered first), `qwen3-embedding` without its instruction (0.91 against 0.84).
    #[must_use]
    pub fn for_model(model: &str) -> Self {
        let name = model.to_lowercase();
        if name.contains("embeddinggemma") {
            Self {
                document: "title: none | text: ",
                query: "task: search result | query: ",
            }
        } else if name.contains("nomic-embed") {
            Self {
                document: "search_document: ",
                query: "search_query: ",
            }
        } else if name.contains("multilingual-e5") || name.contains("/e5") || name.starts_with("e5") {
            Self {
                document: "passage: ",
                query: "query: ",
            }
        } else {
            Self::default()
        }
    }

    fn apply(self, texts: &[String], kind: Kind) -> Vec<String> {
        let prefix = match kind {
            Kind::Document => self.document,
            Kind::Query => self.query,
        };
        texts.iter().map(|text| format!("{prefix}{text}")).collect()
    }
}

/// The cosine of the angle between two vectors: 1 for the same direction, 0 for unrelated ones; 0 when one is empty or the
/// lengths differ.
#[must_use]
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// A vector as bytes (little-endian `f32`), to keep it in a database.
#[must_use]
pub fn to_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A vector from its bytes; `None` when they are not whole numbers.
#[must_use]
pub fn from_bytes(bytes: &[u8]) -> Option<Vec<f32>> {
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect(),
    )
}

/// An embedding model of a local Ollama.
pub struct OllamaEmbedder {
    engine: OllamaEngine,
    model: String,
    prefixes: Prefixes,
}

impl OllamaEmbedder {
    /// The model `model` of the Ollama `engine`, with the prefixes its maker documents.
    #[must_use]
    pub fn new(engine: OllamaEngine, model: impl Into<String>) -> Self {
        let model = model.into();
        let prefixes = Prefixes::for_model(&model);
        Self {
            engine,
            model,
            prefixes,
        }
    }
}

impl Embedder for OllamaEmbedder {
    fn model(&self) -> &str {
        &self.model
    }

    fn embed<'a>(&'a self, texts: &'a [String], kind: Kind) -> EmbedFuture<'a, Vec<Vec<f32>>> {
        Box::pin(async move {
            if texts.is_empty() {
                return Ok(Vec::new());
            }
            Ok(self
                .engine
                .embed(&self.model, &self.prefixes.apply(texts, kind))
                .await?
                .vectors)
        })
    }
}

/// An embedding model of a provider that speaks OpenAI's `POST {base}/embeddings`.
pub struct OpenAiEmbedder {
    client: EgressClient,
    url: String,
    key: Option<String>,
    model: String,
    prefixes: Prefixes,
}

/// How long a call to a provider may take.
const CALL_LIMIT: Duration = Duration::from_mins(2);

#[derive(Deserialize)]
struct Answer {
    data: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    index: usize,
    embedding: Vec<f32>,
}

impl OpenAiEmbedder {
    /// The model `model` of the provider at `base_url` (the same address as for its chat, without `/embeddings`), with its key
    /// when it needs one.
    #[must_use]
    pub fn new(client: EgressClient, base_url: &str, key: Option<String>, model: impl Into<String>) -> Self {
        let model = model.into();
        let prefixes = Prefixes::for_model(&model);
        Self {
            client,
            url: format!("{}/embeddings", base_url.trim_end_matches('/')),
            key,
            model,
            prefixes,
        }
    }
}

impl Embedder for OpenAiEmbedder {
    fn model(&self) -> &str {
        &self.model
    }

    fn embed<'a>(&'a self, texts: &'a [String], kind: Kind) -> EmbedFuture<'a, Vec<Vec<f32>>> {
        Box::pin(async move {
            if texts.is_empty() {
                return Ok(Vec::new());
            }
            let body =
                json!({"model": self.model, "input": self.prefixes.apply(texts, kind), "encoding_format": "float"});
            let mut request = self
                .client
                .post(&self.url)
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .timeout(CALL_LIMIT)
                .body(body.to_string());
            if let Some(key) = &self.key {
                let value = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| {
                    Error::new(
                        ErrorKind::Auth,
                        "the provider's key has characters a header cannot hold",
                    )
                })?;
                request = request.header(AUTHORIZATION, value);
            }
            let response = request.send().await.map_err(|error| match error {
                SendError::Denied(error) => error,
                SendError::Http(error) => {
                    Error::new(ErrorKind::Unavailable, "the embeddings provider does not answer").with_source(error)
                }
                _ => Error::new(ErrorKind::Unavailable, "the embeddings provider does not answer"),
            })?;
            let status = response.status();
            let bytes = response.bytes().await.map_err(|error| {
                Error::new(ErrorKind::Unavailable, "the provider's answer was cut").with_source(error)
            })?;
            if !status.is_success() {
                let detail = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_owned))
                    .unwrap_or_default();
                let kind = match status.as_u16() {
                    401 | 403 => ErrorKind::Auth,
                    404 | 400 => ErrorKind::InvalidInput,
                    _ => ErrorKind::Provider,
                };
                return Err(Error::new(kind, format!("{} answered {status}: {detail}", self.url)));
            }
            let mut answer: Answer = serde_json::from_slice(&bytes).map_err(|error| {
                Error::new(ErrorKind::Provider, "the embeddings answer is not what was expected").with_source(error)
            })?;
            answer.data.sort_by_key(|item| item.index);
            if answer.data.len() != texts.len() {
                return Err(Error::new(
                    ErrorKind::Provider,
                    format!(
                        "the provider returned {} vectors for {} texts",
                        answer.data.len(),
                        texts.len()
                    ),
                ));
            }
            Ok(answer.data.into_iter().map(|item| item.embedding).collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_is_one_for_the_same_direction_and_zero_for_nothing_in_common() {
        assert!((cosine(&[1.0, 2.0, 3.0], &[2.0, 4.0, 6.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
        assert!(cosine(&[], &[]).abs() < f32::EPSILON);
        assert!(cosine(&[1.0], &[1.0, 2.0]).abs() < f32::EPSILON);
        assert!(cosine(&[0.0, 0.0], &[1.0, 1.0]).abs() < f32::EPSILON);
    }

    #[test]
    fn a_vector_survives_its_bytes() {
        let vector = vec![0.5_f32, -1.25, 3.0e-7, 42.0];
        assert_eq!(from_bytes(&to_bytes(&vector)), Some(vector));
        assert_eq!(from_bytes(&[1, 2, 3]), None);
        assert_eq!(from_bytes(&[]), Some(Vec::new()));
    }

    #[test]
    fn the_prefixes_follow_the_model_that_wants_them() {
        assert_eq!(Prefixes::for_model("bge-m3:latest"), Prefixes::default());
        assert_eq!(Prefixes::for_model("qwen3-embedding:0.6b"), Prefixes::default());
        assert_eq!(Prefixes::for_model("text-embedding-3-small"), Prefixes::default());
        assert_eq!(
            Prefixes::for_model("embeddinggemma-2:latest").query,
            "task: search result | query: "
        );
        assert_eq!(Prefixes::for_model("nomic-embed-text").document, "search_document: ");
        assert_eq!(Prefixes::for_model("intfloat/multilingual-e5-large").query, "query: ");
        let texts = vec!["a".to_owned()];
        assert_eq!(
            Prefixes::for_model("nomic-embed-text").apply(&texts, Kind::Query),
            vec!["search_query: a".to_owned()]
        );
        assert_eq!(Prefixes::default().apply(&texts, Kind::Document), texts);
    }

    use std::sync::{Arc, Mutex};

    use seshat_core_egress::EgressPolicy;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Reads one request: its head and body (up to its `Content-Length`); `None` when the connection closes with nothing sent.
    async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<String> {
        let mut data = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let read = stream.read(&mut buffer).await.ok()?;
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
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if data.len() >= end + 4 + length {
                return Some(String::from_utf8_lossy(&data).to_string());
            }
        }
    }

    /// A server that answers every request with `status` and `body`, and keeps the requests it got. Each connection has its own
    /// task: a client may open one it does not use.
    async fn server(status: &'static str, body: String) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (kept, body) = (Arc::clone(&kept), body.clone());
                tokio::spawn(async move {
                    let Some(request) = read_request(&mut stream).await else {
                        return;
                    };
                    kept.lock().unwrap().push(request);
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(response.as_bytes()).await.unwrap();
                    stream.shutdown().await.ok();
                });
            }
        });
        (format!("http://{address}"), seen)
    }

    fn client() -> EgressClient {
        EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap()
    }

    #[tokio::test]
    async fn an_openai_compatible_provider_gets_the_key_and_the_prefixes_and_its_vectors_come_back_in_order() {
        // The provider answers out of order: the index says which text each vector is for.
        let body =
            json!({"data": [{"index": 1, "embedding": [0.0, 1.0]}, {"index": 0, "embedding": [1.0, 0.0]}]}).to_string();
        let (base, seen) = server("200 OK", body).await;
        let embedder = OpenAiEmbedder::new(
            client(),
            &format!("{base}/v1/"),
            Some("sk-test".into()),
            "nomic-embed-text",
        );
        let texts = vec!["first".to_owned(), "second".to_owned()];
        let vectors = embedder.embed(&texts, Kind::Query).await.unwrap();
        assert_eq!(vectors, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
        let request = seen.lock().unwrap()[0].clone();
        assert!(request.starts_with("POST /v1/embeddings "), "{request}");
        assert!(
            request.to_lowercase().contains("authorization: bearer sk-test"),
            "{request}"
        );
        assert!(
            request.contains("search_query: first") && request.contains("search_query: second"),
            "{request}"
        );
        assert_eq!(embedder.model(), "nomic-embed-text");
        assert!(embedder.embed(&[], Kind::Document).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_provider_that_refuses_or_miscounts_is_an_error_with_its_reason() {
        let (base, _) = server("401 Unauthorized", json!({"error": {"message": "bad key"}}).to_string()).await;
        let embedder = OpenAiEmbedder::new(client(), &base, Some("nope".into()), "m");
        let error = embedder.embed(&["a".to_owned()], Kind::Document).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Auth);
        assert!(error.message().contains("bad key"), "{}", error.message());
        let (base, _) = server(
            "200 OK",
            json!({"data": [{"index": 0, "embedding": [1.0]}]}).to_string(),
        )
        .await;
        let embedder = OpenAiEmbedder::new(client(), &base, None, "m");
        let error = embedder
            .embed(&["a".to_owned(), "b".to_owned()], Kind::Document)
            .await
            .unwrap_err();
        assert!(error.message().contains("1 vectors for 2 texts"), "{}", error.message());
    }

    #[tokio::test]
    async fn an_ollama_model_is_asked_with_its_prefixes() {
        let (base, seen) = server(
            "200 OK",
            json!({"embeddings": [[0.5, 0.5]], "prompt_eval_count": 3}).to_string(),
        )
        .await;
        let embedder = OllamaEmbedder::new(OllamaEngine::new(client(), &base), "embeddinggemma-2:latest");
        let vectors = embedder.embed(&["bonjour".to_owned()], Kind::Document).await.unwrap();
        assert_eq!(vectors, vec![vec![0.5, 0.5]]);
        let request = seen.lock().unwrap()[0].clone();
        assert!(request.starts_with("POST /api/embed "), "{request}");
        assert!(request.contains("title: none | text: bonjour"), "{request}");
    }
}
