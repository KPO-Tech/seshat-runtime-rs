//! The Ollama engine: detection, listing, loaded models and a model's metadata (13.2).
//!
//! A thin client of Ollama's REST API over [`EgressClient`]; the JSON types stay in this module.

mod chat;
mod embed;
mod manage;
mod ndjson;
mod wire;

use std::collections::BTreeSet;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, SendError};
use seshat_core_types::{Error, ErrorKind};

use crate::{Capability, Detected, EngineFuture, LocalEngine, LocalModel, Memory};

pub use chat::{OllamaModel, OllamaOptions};
pub use embed::Embeddings;

/// Where Ollama listens unless told otherwise.
pub const DEFAULT_URL: &str = "http://localhost:11434";

/// The longest answer read: a listing of a few hundred models is far below it.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// A probe must not hang on a machine where nothing listens.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// The address to use from the value of `OLLAMA_HOST` (the caller reads the variable): none or empty is
/// [`DEFAULT_URL`]; a bare `host:port` gets `http://`; a trailing slash is dropped.
#[must_use]
pub fn resolve_url(host: Option<&str>) -> String {
    let host = host.map_or("", str::trim);
    if host.is_empty() {
        return DEFAULT_URL.to_owned();
    }
    let with_scheme = if host.contains("://") {
        host.to_owned()
    } else {
        format!("http://{host}")
    };
    with_scheme.trim_end_matches('/').to_owned()
}

/// A local Ollama server.
#[derive(Clone, Debug)]
pub struct OllamaEngine {
    client: EgressClient,
    url: String,
}

impl OllamaEngine {
    /// An engine for the server at `url` (see [`resolve_url`]).
    #[must_use]
    pub fn new(client: EgressClient, url: impl Into<String>) -> Self {
        Self {
            client,
            url: url.into().trim_end_matches('/').to_owned(),
        }
    }

    /// The address it talks to.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    fn client(&self) -> &EgressClient {
        &self.client
    }

    /// Sends a `GET` of `path`, or a `POST` of `body` to it; an answer that is not a success is an error.
    async fn send(
        &self,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
    ) -> seshat_core_types::Result<reqwest::Response> {
        let url = format!("{}{path}", self.url);
        let mut request = match body {
            Some(body) => self
                .client
                .post(&url)
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string()),
            None => self.client.get(&url),
        };
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let unreachable = || {
            Error::new(
                ErrorKind::Unavailable,
                format!("Ollama does not answer at {}", self.url),
            )
        };
        let response = request.send().await.map_err(|error| match error {
            SendError::Denied(error) => error,
            SendError::Http(error) => unreachable().with_source(error),
            _ => unreachable(),
        })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| Error::new(ErrorKind::Unavailable, "Ollama's answer was cut").with_source(error))?;
        let kind = if status.as_u16() == 404 {
            ErrorKind::InvalidInput
        } else {
            ErrorKind::Provider
        };
        let detail = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        Err(Error::new(kind, format!("Ollama {path} answered {status}: {detail}")))
    }

    /// A `GET` of `path`, or a `POST` of `body` to it, read as `T`.
    async fn call<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<Value>,
        timeout: Option<Duration>,
    ) -> seshat_core_types::Result<T> {
        let bytes = self
            .send(path, body.as_ref(), timeout)
            .await?
            .bytes()
            .await
            .map_err(|error| Error::new(ErrorKind::Unavailable, "Ollama's answer was cut").with_source(error))?;
        if bytes.len() > MAX_BODY {
            return Err(Error::new(
                ErrorKind::Provider,
                format!("Ollama {path} answered more than {MAX_BODY} bytes"),
            ));
        }
        serde_json::from_slice(&bytes).map_err(|error| {
            Error::new(
                ErrorKind::Provider,
                format!("Ollama {path} answered something unexpected"),
            )
            .with_source(error)
        })
    }
}

impl LocalEngine for OllamaEngine {
    fn name(&self) -> &'static str {
        "ollama"
    }

    fn detect(&self) -> EngineFuture<'_, Detected> {
        Box::pin(async move {
            let version: wire::Version = self.call("/api/version", None, Some(PROBE_TIMEOUT)).await?;
            Ok(Detected {
                version: version.version,
                url: self.url.clone(),
            })
        })
    }

    fn installed(&self) -> EngineFuture<'_, Vec<LocalModel>> {
        Box::pin(async move {
            let tags: wire::Listing = self.call("/api/tags", None, None).await?;
            Ok(tags.models.into_iter().map(from_entry).collect())
        })
    }

    fn loaded(&self) -> EngineFuture<'_, Vec<LocalModel>> {
        Box::pin(async move {
            let ps: wire::Listing = self.call("/api/ps", None, None).await?;
            Ok(ps.models.into_iter().map(from_entry).collect())
        })
    }

    fn describe<'a>(&'a self, name: &'a str) -> EngineFuture<'a, LocalModel> {
        Box::pin(async move {
            let show: wire::Show = self.call("/api/show", Some(json!({ "model": name })), None).await?;
            let (tags, ps) = tokio::join!(self.installed(), self.loaded());
            let mut model = from_show(name, &show);
            if let Some(listed) = tags?.into_iter().find(|listed| same_model(&listed.name, name)) {
                model.name = listed.name;
                model.size = listed.size;
            }
            if let Some(loaded) = ps?.into_iter().find(|loaded| same_model(&loaded.name, name)) {
                model.memory = loaded.memory;
                model.context_set = loaded.context_set;
            }
            Ok(model)
        })
    }
}

/// Ollama calls `lfm3` and `lfm3:latest` the same model.
fn same_model(listed: &str, asked: &str) -> bool {
    let with_tag = |name: &str| {
        if name.contains(':') {
            name.to_owned()
        } else {
            format!("{name}:latest")
        }
    };
    with_tag(listed) == with_tag(asked)
}

/// What a listing tells; the capabilities are a guess until `describe` reads them.
fn from_entry(entry: wire::Entry) -> LocalModel {
    let guessed = guess(&entry.name, &entry.details);
    LocalModel {
        parameters: entry.details.parameter_size.as_deref().and_then(parse_parameters),
        memory: entry
            .size
            .zip(entry.size_vram)
            .map(|(total, vram)| Memory { total, vram }),
        family: entry.details.family,
        quantisation: entry.details.quantization_level,
        size: entry.size,
        context_set: entry.context_length,
        capabilities: BTreeSet::from([guessed]),
        name: entry.name,
        ..LocalModel::default()
    }
}

/// What `/api/show` tells (size and memory come from the listings).
fn from_show(name: &str, show: &wire::Show) -> LocalModel {
    let info = &show.model_info;
    let architecture = info
        .get("general.architecture")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let number = |suffix: &str| {
        architecture
            .as_deref()
            .and_then(|arch| info.get(&format!("{arch}.{suffix}")))
            .and_then(Value::as_u64)
    };
    let capabilities = show.capabilities.as_deref().map_or_else(
        || {
            let mut set = BTreeSet::from([guess(name, &show.details)]);
            if show.projector_info.is_some() {
                set.insert(Capability::Vision);
            }
            set
        },
        from_capabilities,
    );
    LocalModel {
        name: name.to_owned(),
        family: show.details.family.clone(),
        parameters: info
            .get("general.parameter_count")
            .and_then(Value::as_u64)
            .or_else(|| show.details.parameter_size.as_deref().and_then(parse_parameters)),
        quantisation: show.details.quantization_level.clone(),
        context_max: number("context_length"),
        embedding_size: number("embedding_length_out").or_else(|| number("embedding_length")),
        architecture,
        capabilities,
        ..LocalModel::default()
    }
}

/// Ollama's own names: `completion`, `vision`, `audio` (in), `speech` (out), `tools`, `thinking`, `embedding`.
/// Others (`insert`) say nothing we classify.
fn from_capabilities(listed: &[String]) -> BTreeSet<Capability> {
    listed
        .iter()
        .filter_map(|name| match name.as_str() {
            "completion" => Some(Capability::Text),
            "vision" => Some(Capability::Vision),
            "audio" => Some(Capability::AudioIn),
            "speech" => Some(Capability::AudioOut),
            "tools" => Some(Capability::Tools),
            "thinking" => Some(Capability::Reasoning),
            "embedding" => Some(Capability::Embeddings),
            _ => None,
        })
        .collect()
}

fn guess(name: &str, details: &wire::Details) -> Capability {
    if looks_like_embedding(name, details) {
        Capability::Embeddings
    } else {
        Capability::Text
    }
}

/// The guess for a model whose capabilities Ollama does not list (a listing, or an older server).
fn looks_like_embedding(name: &str, details: &wire::Details) -> bool {
    let embed = |text: &str| {
        let text = text.to_ascii_lowercase();
        text.contains("embed") || text == "bert"
    };
    embed(name) || details.family.as_deref().is_some_and(embed) || details.families.iter().any(|family| embed(family))
}

/// `1.7B`, `271.00M`, `70B` to a count of parameters.
fn parse_parameters(text: &str) -> Option<u64> {
    let text = text.trim();
    let last = text.chars().last()?;
    let (digits, scale) = match last.to_ascii_uppercase() {
        'K' => (&text[..text.len() - 1], 1e3),
        'M' => (&text[..text.len() - 1], 1e6),
        'B' => (&text[..text.len() - 1], 1e9),
        'T' => (&text[..text.len() - 1], 1e12),
        _ => (text, 1.0),
    };
    let value: f64 = digits.trim().parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    // A count of parameters is far below 2^53: the rounding is exact enough.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((value * scale).round() as u64)
}
