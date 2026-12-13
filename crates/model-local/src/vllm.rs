//! The vLLM engine: detection and the models it serves (13.6).
//!
//! vLLM speaks the `OpenAI` API, so the chat is [`seshat_model_api::openai`]; this module adds `/version` and the
//! `max_model_len` of `/v1/models`. It serves the model it was started with, so there is no [`crate::ModelManager`].

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::Deserialize;
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::openai::OpenAiModel;

use crate::served::{PROBE_TIMEOUT, Served, resolve};
use crate::{Capability, Detected, EngineFuture, LocalEngine, LocalModel};

/// Where `vllm serve` listens unless told otherwise.
pub const DEFAULT_URL: &str = "http://localhost:8000";

/// The address to use from a value the caller read from the environment: none or empty is [`DEFAULT_URL`].
#[must_use]
pub fn resolve_url(host: Option<&str>) -> String {
    resolve(host, DEFAULT_URL)
}

#[derive(Deserialize)]
struct Version {
    version: Option<String>,
}

#[derive(Deserialize)]
struct Models {
    #[serde(default)]
    data: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    max_model_len: Option<u64>,
}

/// A vLLM server.
#[derive(Clone, Debug)]
pub struct VllmEngine {
    served: Served,
}

impl VllmEngine {
    /// An engine for the server at `url` (see [`resolve_url`]).
    #[must_use]
    pub fn new(client: EgressClient, url: impl Into<String>) -> Self {
        Self {
            served: Served::new(client, url, "vLLM"),
        }
    }

    /// Sends this key as a bearer token (`vllm serve --api-key`).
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

    async fn served_models(&self) -> seshat_core_types::Result<Vec<LocalModel>> {
        let models: Models = self.served.get("/v1/models", None).await?;
        // vLLM does not say what a model reads or calls: only that it answers text.
        Ok(models
            .data
            .into_iter()
            .map(|entry| LocalModel {
                name: entry.id,
                context_max: entry.max_model_len,
                capabilities: BTreeSet::from([Capability::Text]),
                ..LocalModel::default()
            })
            .collect())
    }
}

impl LocalEngine for VllmEngine {
    fn name(&self) -> &'static str {
        "vllm"
    }

    fn detect(&self) -> EngineFuture<'_, Detected> {
        Box::pin(async move {
            let version: Version = self.served.get("/version", Some(PROBE_TIMEOUT)).await?;
            Ok(Detected {
                version: version.version,
                url: self.served.url().to_owned(),
            })
        })
    }

    fn installed(&self) -> EngineFuture<'_, Vec<LocalModel>> {
        Box::pin(self.served_models())
    }

    // The server holds the model it serves in memory: what it does not say is how much that takes.
    fn loaded(&self) -> EngineFuture<'_, Vec<LocalModel>> {
        Box::pin(self.served_models())
    }

    fn describe<'a>(&'a self, name: &'a str) -> EngineFuture<'a, LocalModel> {
        Box::pin(async move {
            self.served_models()
                .await?
                .into_iter()
                .find(|m| m.name == name)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidInput,
                        format!("vLLM does not serve a model named `{name}`"),
                    )
                })
        })
    }
}
