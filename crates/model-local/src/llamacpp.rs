//! The llama.cpp engine (`llama-server`): detection, the model it serves and what it can do (13.5).
//!
//! `llama-server` speaks the `OpenAI` API, so the chat is [`seshat_model_api::openai`]; what this module adds is what that API
//! does not say: `/health`, `/props` (build, context size, image and audio input) and the `meta` of `/v1/models`.
//! It serves the model it was started with, so there is no [`crate::ModelManager`] here.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::Deserialize;
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::openai::OpenAiModel;

use crate::served::{PROBE_TIMEOUT, Served, resolve};
use crate::{Capability, Detected, EngineFuture, LocalEngine, LocalModel};

/// Where `llama-server` listens unless told otherwise.
pub const DEFAULT_URL: &str = "http://localhost:8080";

/// The address to use from the value of a variable the caller reads (`LLAMA_ARG_HOST` has no port, so the caller picks
/// the variable): none or empty is [`DEFAULT_URL`].
#[must_use]
pub fn resolve_url(host: Option<&str>) -> String {
    resolve(host, DEFAULT_URL)
}

#[derive(Deserialize)]
struct Models {
    #[serde(default)]
    data: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(default)]
    meta: Option<Meta>,
}

#[derive(Deserialize)]
struct Meta {
    n_ctx_train: Option<u64>,
    n_params: Option<u64>,
    n_embd: Option<u64>,
    size: Option<u64>,
}

#[derive(Default, Deserialize)]
struct Props {
    build_info: Option<String>,
    default_generation_settings: Option<Settings>,
    modalities: Option<Modalities>,
}

#[derive(Deserialize)]
struct Settings {
    n_ctx: Option<u64>,
}

#[derive(Default, Deserialize)]
struct Modalities {
    #[serde(default)]
    vision: bool,
    #[serde(default)]
    audio: bool,
}

/// A local `llama-server`.
#[derive(Clone, Debug)]
pub struct LlamaCppEngine {
    served: Served,
}

impl LlamaCppEngine {
    /// An engine for the server at `url` (see [`resolve_url`]).
    #[must_use]
    pub fn new(client: EgressClient, url: impl Into<String>) -> Self {
        Self {
            served: Served::new(client, url, "llama.cpp"),
        }
    }

    /// Sends this key as a bearer token (`llama-server --api-key`).
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.served = self.served.with_api_key(api_key);
        self
    }

    /// The address it talks to.
    #[must_use]
    pub fn url(&self) -> &str {
        self.served.url()
    }

    /// The chat model for `name` (the id `/v1/models` gives), through the `OpenAI` client.
    ///
    /// # Errors
    /// The key is not a valid header value, or the HTTP client cannot be built.
    pub fn model(&self, name: &str, egress: Arc<EgressPolicy>) -> seshat_core_types::Result<OpenAiModel> {
        self.served.model(name, egress)
    }

    async fn props(&self) -> Props {
        // `/props` is not served when the server runs with `--no-props` or a router: the rest still works.
        self.served.get("/props", Some(PROBE_TIMEOUT)).await.unwrap_or_default()
    }

    async fn served_models(&self) -> seshat_core_types::Result<Vec<LocalModel>> {
        let models: Models = self.served.get("/v1/models", None).await?;
        Ok(models.data.into_iter().map(from_entry).collect())
    }
}

fn from_entry(entry: Entry) -> LocalModel {
    let meta = entry.meta;
    LocalModel {
        name: entry.id,
        parameters: meta.as_ref().and_then(|m| m.n_params),
        size: meta.as_ref().and_then(|m| m.size),
        context_max: meta.as_ref().and_then(|m| m.n_ctx_train),
        embedding_size: meta.as_ref().and_then(|m| m.n_embd),
        capabilities: BTreeSet::from([Capability::Text]),
        ..LocalModel::default()
    }
}

/// Adds what `/props` says: the context the server runs with, and the inputs the model takes.
fn with_props(mut model: LocalModel, props: &Props) -> LocalModel {
    model.context_set = props.default_generation_settings.as_ref().and_then(|s| s.n_ctx);
    if let Some(modalities) = &props.modalities {
        if modalities.vision {
            model.capabilities.insert(Capability::Vision);
        }
        if modalities.audio {
            model.capabilities.insert(Capability::AudioIn);
        }
    }
    model
}

impl LocalEngine for LlamaCppEngine {
    fn name(&self) -> &'static str {
        "llamacpp"
    }

    fn detect(&self) -> EngineFuture<'_, Detected> {
        Box::pin(async move {
            // `/health` is 200 when the model is loaded and 503 while it loads: only 200 means ready.
            let _: serde_json::Value = self.served.get("/health", Some(PROBE_TIMEOUT)).await?;
            Ok(Detected {
                version: self.props().await.build_info,
                url: self.served.url().to_owned(),
            })
        })
    }

    fn installed(&self) -> EngineFuture<'_, Vec<LocalModel>> {
        Box::pin(self.served_models())
    }

    // The server holds the model it serves in memory: what it does not say is how much that takes.
    fn loaded(&self) -> EngineFuture<'_, Vec<LocalModel>> {
        Box::pin(async move {
            let (models, props) = tokio::join!(self.served_models(), self.props());
            Ok(models?.into_iter().map(|m| with_props(m, &props)).collect())
        })
    }

    fn describe<'a>(&'a self, name: &'a str) -> EngineFuture<'a, LocalModel> {
        Box::pin(async move {
            let (models, props) = tokio::join!(self.served_models(), self.props());
            let model = models?.into_iter().find(|m| m.name == name).ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidInput,
                    format!("llama.cpp does not serve a model named `{name}`"),
                )
            })?;
            Ok(with_props(model, &props))
        })
    }
}
