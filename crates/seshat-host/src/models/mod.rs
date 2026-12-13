//! Calling a provider: the model client, the live list of its models, and that list merged with the catalogue.

pub(crate) mod account;
pub(crate) mod downloads;
pub(crate) mod gpu;
pub(crate) mod installer;
pub(crate) mod llama_server;
pub(crate) mod local;
pub(crate) mod local_models;
pub(crate) mod ollama_models;
pub(crate) mod providers;
pub(crate) mod semantic;
pub(crate) mod server_process;
pub(crate) mod title_model;

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderName, HeaderValue};
use serde_json::Value;
use seshat_core_egress::{EgressClient, EgressPolicy, SendError};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::Model;
use seshat_model_api::anthropic::{AnthropicConfig, AnthropicModel};
use seshat_model_api::codex::{CodexConfig, CodexModel, TokenSource};
use seshat_model_api::gemini::{GeminiConfig, GeminiModel};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
use seshat_model_catalog::Catalog;
use seshat_model_local::ollama::{OllamaEngine, OllamaModel, OllamaOptions};
use seshat_model_local::{Capability, LocalEngine};

use crate::models::providers::{ProviderConfig, ProviderKind};

const LIST_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A listing larger than this is not a listing.
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Words that mark a model id as not meant for chat: embeddings, speech, images, moderation, realtime.
const NOT_CHAT: &[&str] = &[
    "embed",
    "tts",
    "whisper",
    "moderation",
    "dall-e",
    "image",
    "rerank",
    "transcribe",
    "speech",
    "realtime",
    "audio",
];

/// What a provider takes to reason as little as it can, for the jobs that do not need to think first (a summary). Checked against
/// the providers' own APIs (2026-11-27): `DeepSeek` turns thinking off; Z.AI's models always think (switching off is refused with a
/// 400) but accept a low effort. A provider not listed gets nothing, and reasons as it does.
fn minimal_reasoning_fields(config: &ProviderConfig) -> Option<Value> {
    let name = config.catalog_id.as_deref().unwrap_or(&config.id);
    let host = config.base_url.as_str();
    if name == "deepseek" || host.contains("api.deepseek.com") {
        Some(serde_json::json!({"thinking": {"type": "disabled"}}))
    } else if name == "zai" || host.contains("api.z.ai") {
        Some(serde_json::json!({"reasoning_effort": "low"}))
    } else {
        None
    }
}

/// The model client of `config` for `model`.
///
/// # Errors
/// A hosted provider has no key (an [`ErrorKind::Auth`] error that says what to set), or the client cannot be built.
pub fn build_model(
    config: &ProviderConfig,
    model: &str,
    key: Option<&str>,
    egress: Arc<EgressPolicy>,
) -> seshat_core_types::Result<Arc<dyn Model>> {
    if key.is_none() && !matches!(config.kind, ProviderKind::Ollama | ProviderKind::ChatGpt) && !config.is_local() {
        return Err(no_key(config));
    }
    Ok(match config.kind {
        ProviderKind::OpenAi => {
            let mut built = OpenAiConfig::new(&config.base_url, model).with_egress(egress);
            if let Some(key) = key {
                built = built.with_api_key(key);
            }
            if let Some(fields) = minimal_reasoning_fields(config) {
                built = built.with_minimal_reasoning(fields);
            }
            Arc::new(OpenAiModel::new(built)?)
        }
        ProviderKind::Anthropic => {
            let mut built = AnthropicConfig::new(&config.base_url, model).with_egress(egress);
            if let Some(key) = key {
                built = built.with_api_key(key);
            }
            Arc::new(AnthropicModel::new(built)?)
        }
        ProviderKind::Gemini => {
            let mut built = GeminiConfig::new(&config.base_url, model).with_egress(egress);
            if let Some(key) = key {
                built = built.with_api_key(key);
            }
            Arc::new(GeminiModel::new(built)?)
        }
        ProviderKind::ChatGpt => {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "ChatGPT is called through its account: use `Host::model` or `build_chatgpt_model`",
            ));
        }
        ProviderKind::Ollama => {
            let client = EgressClient::new(egress, CONNECT_TIMEOUT)?;
            Arc::new(OllamaModel::new(
                OllamaEngine::new(client, &config.base_url),
                model,
                OllamaOptions::default(),
            ))
        }
    })
}

/// The `ChatGPT` account as a model: the sign-in gives it a valid token for each call.
///
/// # Errors
/// The client cannot be built.
pub fn build_chatgpt_model(
    config: &ProviderConfig,
    model: &str,
    tokens: Arc<dyn TokenSource>,
    egress: Arc<EgressPolicy>,
) -> seshat_core_types::Result<Arc<dyn Model>> {
    Ok(Arc::new(CodexModel::new(
        CodexConfig::new(model, tokens)
            .with_base_url(&config.base_url)
            .with_egress(egress),
    )?))
}

fn no_key(config: &ProviderConfig) -> Error {
    let how = match &config.api_key_env {
        Some(var) => format!("store one for it, or set {var}"),
        None => "store one for it".to_owned(),
    };
    Error::new(
        ErrorKind::Auth,
        format!("there is no API key for `{}`: {how}", config.name),
    )
}

/// The ids of the models the provider offers to this account, asked live. It is also the check of a key: a refused
/// key is an [`ErrorKind::Auth`] error.
///
/// # Errors
/// The provider cannot be reached (`Unavailable`), refuses the key (`Auth`), answers something that is not a listing
/// (`Provider`), or the egress policy blocks it (`Denied`).
pub async fn live_models(
    config: &ProviderConfig,
    key: Option<&str>,
    egress: Arc<EgressPolicy>,
) -> seshat_core_types::Result<Vec<String>> {
    let client = EgressClient::new(egress, CONNECT_TIMEOUT)?;
    let base = config.base_url.trim_end_matches('/');
    let request = match config.kind {
        ProviderKind::Ollama => return ollama_models(client, base).await,
        ProviderKind::ChatGpt => {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "ChatGPT has no model list to ask: use the catalogue",
            ));
        }
        ProviderKind::OpenAi => {
            let mut request = client.get(&format!("{base}/models"));
            if let Some(key) = key {
                request = request.header(AUTHORIZATION, header(&format!("Bearer {key}"))?);
            }
            request
        }
        ProviderKind::Gemini => {
            let mut request = client.get(&format!("{base}/models?pageSize=1000"));
            if let Some(key) = key {
                request = request.header(HeaderName::from_static("x-goog-api-key"), header(key)?);
            }
            request
        }
        ProviderKind::Anthropic => {
            let url = if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            };
            let mut request = client.get(&url).header(
                HeaderName::from_static("anthropic-version"),
                HeaderValue::from_static(ANTHROPIC_VERSION),
            );
            if let Some(key) = key {
                request = request.header(HeaderName::from_static("x-api-key"), header(key)?);
            }
            request
        }
    };
    let mut response = request
        .header(ACCEPT, HeaderValue::from_static("application/json"))
        .timeout(LIST_TIMEOUT)
        .send()
        .await
        .map_err(|e| match e {
            SendError::Denied(error) => error,
            SendError::Http(error) => Error::new(
                ErrorKind::Unavailable,
                format!("`{}` could not be reached", config.name),
            )
            .with_source(error),
            other => Error::new(ErrorKind::Unavailable, other.to_string()),
        })?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(Error::new(
            ErrorKind::Auth,
            format!("`{}` refused the key ({status})", config.name),
        ));
    }
    if !status.is_success() {
        return Err(Error::new(
            ErrorKind::Provider,
            format!("`{}` answered {status} to the model list", config.name),
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| Error::new(ErrorKind::Unavailable, "the model list was cut short").with_source(e))?
    {
        if body.len() + chunk.len() > MAX_LIST_BYTES {
            return Err(Error::new(ErrorKind::Provider, "the model list is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    ids_from_listing(&body, config.kind).ok_or_else(|| {
        Error::new(
            ErrorKind::Provider,
            format!("`{}` did not answer with a model list", config.name),
        )
    })
}

fn header(value: &str) -> seshat_core_types::Result<HeaderValue> {
    HeaderValue::from_str(value)
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "the key has a character a header cannot hold"))
}

/// `{"data": [{"id": ...}]}`, the shape of both OpenAI-compatible and Anthropic listings, or Gemini's
/// `{"models": [{"name": "models/...", "supportedGenerationMethods": [...]}]}`.
fn ids_from_listing(body: &[u8], kind: ProviderKind) -> Option<Vec<String>> {
    let json: Value = serde_json::from_slice(body).ok()?;
    if kind == ProviderKind::Gemini
        && let Some(models) = json.get("models").and_then(Value::as_array)
    {
        return Some(
            models
                .iter()
                .filter(|m| {
                    m.get("supportedGenerationMethods")
                        .and_then(Value::as_array)
                        .is_some_and(|methods| methods.iter().any(|v| v == "generateContent"))
                })
                .filter_map(|m| m.get("name").and_then(Value::as_str))
                .map(|name| name.strip_prefix("models/").unwrap_or(name).to_owned())
                .collect(),
        );
    }
    let data = json.get("data")?.as_array()?;
    Some(
        data.iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect(),
    )
}

/// The models an Ollama server holds, without the ones that only embed.
async fn ollama_models(client: EgressClient, base: &str) -> seshat_core_types::Result<Vec<String>> {
    let installed = OllamaEngine::new(client, base).installed().await?;
    Ok(installed
        .into_iter()
        .filter(|m| !m.capabilities.contains(&Capability::Embeddings) || m.capabilities.contains(&Capability::Text))
        .map(|m| m.name)
        .collect())
}

/// Where the facts about a model in a merged list came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelSource {
    /// In the catalogue only (no live list was asked or it failed).
    Catalog,
    /// In the live list only: the catalogue knows nothing of it, so only its id is known.
    Live,
    /// In both: the catalogue's facts, and the account offers it.
    Both,
}

/// A model as the picker shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelEntry {
    /// Its id, as the provider calls it.
    pub id: String,
    /// A name to show.
    pub name: String,
    /// Its context window in tokens, when the catalogue knows it.
    pub context_window: Option<u32>,
    /// Whether it reasons.
    pub reasoning: bool,
    /// Whether it reads images.
    pub vision: bool,
    /// Whether the catalogue marks it as retired.
    pub deprecated: bool,
    /// Where the facts came from.
    pub source: ModelSource,
}

/// The models to offer for a provider: the catalogue's list of `catalog_id` narrowed to what `live` says the account
/// offers, plus the live ids the catalogue lacks (leaving out the ones that are plainly not chat models). Without a
/// live list, the catalogue's models as they are.
#[must_use]
pub fn merge_models(catalog: Option<&Catalog>, catalog_id: Option<&str>, live: Option<&[String]>) -> Vec<ModelEntry> {
    let known = catalog_id.and_then(|id| catalog?.provider(id));
    let mut entries = Vec::new();
    if let Some(provider) = known {
        for model in provider.sorted_models() {
            let offered = live.is_none_or(|ids| ids.contains(&model.id));
            if !offered {
                continue;
            }
            entries.push(ModelEntry {
                id: model.id.clone(),
                name: model.name.clone(),
                context_window: Some(model.context_window).filter(|&w| w > 0),
                reasoning: model.reasoning,
                vision: model.input_modalities.iter().any(|m| m == "image"),
                deprecated: model.is_deprecated(),
                source: if live.is_some() {
                    ModelSource::Both
                } else {
                    ModelSource::Catalog
                },
            });
        }
    }
    if let Some(ids) = live {
        let mut extra: Vec<&String> = ids
            .iter()
            .filter(|id| !entries.iter().any(|e| e.id == **id) && !is_not_chat(id))
            .collect();
        extra.sort();
        extra.dedup();
        for id in extra {
            entries.push(ModelEntry {
                id: id.clone(),
                name: id.clone(),
                context_window: None,
                reasoning: false,
                vision: false,
                deprecated: false,
                source: ModelSource::Live,
            });
        }
    }
    entries
}

fn is_not_chat(id: &str) -> bool {
    let id = id.to_lowercase();
    NOT_CHAT.iter().any(|word| id.contains(word))
}

#[cfg(test)]
mod tests {
    use super::ids_from_listing;
    use crate::ProviderKind;

    #[test]
    fn listings_of_the_three_shapes() {
        let openai = br#"{"data":[{"id":"a"},{"id":"b"}]}"#;
        assert_eq!(ids_from_listing(openai, ProviderKind::OpenAi).unwrap(), ["a", "b"]);
        let gemini = br#"{"models":[
            {"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent","countTokens"]},
            {"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]}]}"#;
        assert_eq!(
            ids_from_listing(gemini, ProviderKind::Gemini).unwrap(),
            ["gemini-2.5-flash"]
        );
        assert!(ids_from_listing(b"{}", ProviderKind::OpenAi).is_none());
        // The `models` shape is Gemini's only: for another provider it is not a model list.
        assert!(ids_from_listing(gemini, ProviderKind::OpenAi).is_none());
    }
}
