//! Downloading, loading and unloading models (13.3).

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::{StreamExt, stream};
use reqwest::Method;
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use serde::Deserialize;
use serde_json::json;
use seshat_core_types::{Error, ErrorKind};
use tokio_util::sync::CancellationToken;

use super::ndjson::Lines;
use super::{OllamaEngine, same_model};
use crate::{EngineFuture, LocalEngine, ModelManager, ModelState, PullProgress, PullStream};

/// Loading reads the weights from disk: a big model takes a while.
const LOAD_TIMEOUT: Duration = Duration::from_mins(5);

/// A line of the download stream.
#[derive(Deserialize)]
struct PullLine {
    status: Option<String>,
    digest: Option<String>,
    total: Option<u64>,
    completed: Option<u64>,
    error: Option<String>,
}

impl ModelManager for OllamaEngine {
    fn pull(&self, name: &str, cancel: CancellationToken) -> PullStream {
        let engine = self.clone();
        let body = json!({ "model": name, "stream": true });
        Box::pin(
            stream::once(async move {
                let response = tokio::select! {
                    () = cancel.cancelled() => return Err(Error::cancelled()),
                    response = engine.send("/api/pull", Some(&body), None) => response?,
                };
                Ok(Lines::new(response, cancel, None))
            })
            .map(|lines| match lines {
                Ok(lines) => stream::try_unfold(lines, |mut lines| async move {
                    let Some(line) = lines.next_line().await? else {
                        return Ok(None);
                    };
                    let progress = parse_line(&line)?;
                    Ok(Some((progress, lines)))
                })
                .left_stream(),
                Err(error) => stream::once(async move { Err(error) }).right_stream(),
            })
            .flatten(),
        )
    }

    fn load<'a>(&'a self, name: &'a str, keep_alive: Option<Duration>) -> EngineFuture<'a, ()> {
        Box::pin(self.keep(name, keep_alive.map(|duration| duration.as_secs())))
    }

    fn unload<'a>(&'a self, name: &'a str) -> EngineFuture<'a, ()> {
        Box::pin(self.keep(name, Some(0)))
    }

    fn state<'a>(&'a self, name: &'a str) -> EngineFuture<'a, ModelState> {
        Box::pin(async move {
            let (installed, loaded) = tokio::join!(self.installed(), self.loaded());
            if loaded?.iter().any(|model| same_model(&model.name, name)) {
                Ok(ModelState::Loaded)
            } else if installed?.iter().any(|model| same_model(&model.name, name)) {
                Ok(ModelState::Installed)
            } else {
                Ok(ModelState::NotInstalled)
            }
        })
    }
}

impl OllamaEngine {
    /// Deletes a model from Ollama (its layers that no other model uses go with it).
    ///
    /// # Errors
    /// Ollama does not answer, or has no such model (an [`ErrorKind::InvalidInput`] error).
    pub async fn delete(&self, name: &str) -> seshat_core_types::Result<()> {
        let url = format!("{}/api/delete", self.url());
        let response = self
            .client()
            .request(Method::DELETE, &url)
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(json!({ "model": name }).to_string())
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|error| match error {
                seshat_core_egress::SendError::Denied(error) => error,
                _ => Error::new(
                    ErrorKind::Unavailable,
                    format!("Ollama does not answer at {}", self.url()),
                ),
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let kind = if status.as_u16() == 404 {
            ErrorKind::InvalidInput
        } else {
            ErrorKind::Provider
        };
        Err(Error::new(kind, format!("Ollama could not delete `{name}` ({status})")))
    }

    /// Imports a GGUF file as the model `name`: the file is uploaded as a blob (not again when Ollama already holds it,
    /// whatever it was called) and the model is created from it. `sha256` is the file's checksum in hexadecimal. The
    /// stream ends with `success`, like a download.
    #[must_use]
    pub fn import(&self, name: &str, file: &Path, sha256: &str, cancel: CancellationToken) -> PullStream {
        let engine = self.clone();
        let file: PathBuf = file.to_owned();
        let name = name.to_owned();
        let digest = format!("sha256:{}", sha256.to_ascii_lowercase());
        Box::pin(
            stream::once(async move {
                tokio::select! {
                    () = cancel.cancelled() => return Err(Error::cancelled()),
                    pushed = engine.push_blob(&digest, &file) => pushed?,
                }
                let file_name = file
                    .file_name()
                    .map_or_else(|| "model.gguf".to_owned(), |n| n.to_string_lossy().into_owned());
                let body = json!({ "model": name, "files": { file_name: digest }, "stream": true });
                let response = tokio::select! {
                    () = cancel.cancelled() => return Err(Error::cancelled()),
                    response = engine.send("/api/create", Some(&body), None) => response?,
                };
                Ok(Lines::new(response, cancel, None))
            })
            .map(|lines| match lines {
                Ok(lines) => stream::try_unfold(lines, |mut lines| async move {
                    let Some(line) = lines.next_line().await? else {
                        return Ok(None);
                    };
                    Ok(Some((parse_line(&line)?, lines)))
                })
                .left_stream(),
                Err(error) => stream::once(async move { Err(error) }).right_stream(),
            })
            .flatten(),
        )
    }

    /// Makes sure Ollama holds the file as the blob `digest` (`sha256:<hex>`): asks first, and uploads it only if not.
    async fn push_blob(&self, digest: &str, file: &Path) -> seshat_core_types::Result<()> {
        let url = format!("{}/api/blobs/{digest}", self.url());
        let unreachable = || {
            Error::new(
                ErrorKind::Unavailable,
                format!("Ollama does not answer at {}", self.url()),
            )
        };
        let known = self
            .client()
            .request(reqwest::Method::HEAD, &url)
            .send()
            .await
            .map_err(|_| unreachable())?;
        if known.status().is_success() {
            return Ok(());
        }
        let opened = tokio::fs::File::open(file)
            .await
            .map_err(|e| Error::new(ErrorKind::InvalidInput, format!("the model file cannot be read: {e}")))?;
        let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(opened));
        let response = self
            .client()
            .post(&url)
            .body(body)
            .send()
            .await
            .map_err(|_| unreachable())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::Provider,
                format!("Ollama refused the model file ({})", response.status()),
            ))
        }
    }

    /// Sets how long a model stays in memory (`Some(0)` drops it) with a request that makes no answer: an empty
    /// generation for a model that generates, a one-character embedding for one that only embeds.
    async fn keep(&self, name: &str, keep_alive: Option<u64>) -> seshat_core_types::Result<()> {
        let mut generate = json!({ "model": name });
        let mut embed = json!({ "model": name, "input": "." });
        if let Some(seconds) = keep_alive {
            generate["keep_alive"] = json!(seconds);
            embed["keep_alive"] = json!(seconds);
        }
        match self.send("/api/generate", Some(&generate), Some(LOAD_TIMEOUT)).await {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == ErrorKind::Provider && error.message().contains("does not support") => self
                .send("/api/embed", Some(&embed), Some(LOAD_TIMEOUT))
                .await
                .map(drop),
            Err(error) => Err(error),
        }
    }
}

fn parse_line(line: &[u8]) -> seshat_core_types::Result<PullProgress> {
    let parsed: PullLine = serde_json::from_slice(line).map_err(|error| {
        Error::new(ErrorKind::Provider, "Ollama's download sent something unexpected").with_source(error)
    })?;
    if let Some(message) = parsed.error {
        return Err(Error::new(
            ErrorKind::Provider,
            format!("Ollama could not download the model: {message}"),
        ));
    }
    Ok(PullProgress {
        status: parsed.status.unwrap_or_default(),
        digest: parsed.digest,
        total: parsed.total,
        completed: parsed.completed,
    })
}
