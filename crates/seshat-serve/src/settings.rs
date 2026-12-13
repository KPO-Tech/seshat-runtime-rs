//! The settings routes: providers and their models, the system status and the person's preferences.
//!
//! The shapes are the frontend's own (`components/config/providers/providerTypes.ts`, `api/types.ts`): a *setting* is
//! the host's provider record seen as the page sees it.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use seshat_core_types::ErrorKind;
use seshat_host::{
    ConflictMode, ModelEntry, ModelSource, ProviderConfig, ProviderKind, Providers, Selection, live_models,
    merge_models,
};
use seshat_model_api::CancellationToken;
use seshat_model_catalog::{Catalog, ModelPolicy, Protocol};

use crate::app::{App, Shared, core_error, error};

const PREFERENCES: &str = "preferences";
const CUSTOM_MODELS: &str = "custom_models";
const SYNCED_MODELS: &str = "synced_models";
/// The providers offered first, in this order: the ones the runtime has always shipped (Anthropic, `OpenAI`, `ChatGPT`,
/// Gemini, Z.ai, `OpenRouter`, `DeepSeek`, `OpenCode`, Mistral, `MiniMax`, Kimi, Ollama). The others of the catalogue come
/// after them, behind a search.
const MAIN: [&str; 14] = [
    "anthropic",
    "openai",
    "chatgpt",
    "google",
    "zai",
    "openrouter",
    "deepseek",
    "opencode",
    "mistral",
    "minimax",
    "moonshotai",
    "ollama",
    "llamacpp",
    "vllm",
];
const OLLAMA_URL: &str = "http://localhost:11434";
/// The OpenAI-style roots of the two engines that serve one model: no key, on this machine.
const LLAMACPP_URL: &str = "http://localhost:8080/v1";
const VLLM_URL: &str = "http://localhost:8000/v1";

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/system/status", get(system_status))
        .route("/users/me/preferences", get(get_preferences).put(put_preferences))
        .route("/models", get(models_catalog))
        .route("/settings/providers/catalog", get(provider_choices))
        .route("/local/engines", get(local_engines))
        .route("/settings/providers/check-key", post(check_key))
        .route("/settings/embedding/check", post(check_embedding))
        .route("/settings/providers", get(list_providers).post(create_provider))
        .route(
            "/settings/providers/{id}",
            get(get_provider).put(update_provider).delete(delete_provider),
        )
        .route("/settings/providers/{id}/set-default", post(set_default))
        .route("/settings/providers/{id}/models", get(list_models).post(create_model))
        .route("/settings/providers/{id}/models/sync", post(sync_models))
        .route("/settings/providers/{id}/oauth/start", post(oauth_start))
        .route("/settings/providers/{id}/oauth/poll", post(oauth_poll))
        .route(
            "/settings/providers/{id}/oauth",
            axum::routing::delete(oauth_disconnect),
        )
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn lookup(app: &App, id: &str) -> Result<ProviderConfig, Response> {
    match app.host.providers().get(id) {
        Ok(Some(config)) => Ok(config),
        Ok(None) => Err(error(
            StatusCode::NOT_FOUND,
            format!("there is no provider setting `{id}`"),
        )),
        Err(failure) => Err(core_error(&failure)),
    }
}

// ---- status and tasks ----

async fn system_status(State(app): State<Shared>) -> Json<Value> {
    let running = app.host.sandbox_running();
    Json(json!({
        "mode": "standalone",
        "sandbox_confined": running,
        "sandbox_kind": if running { "sandbox" } else { "" },
        "document_reader_configured": false,
        "document_conversion_available": false,
        "document_local_basic_available": false,
        "document_pdfsmart_available": false,
        "document_nativedoc_compiled": false,
        "document_nativedoc_runtime_initialized": false,
        "document_nativedoc_models_available": false,
        "document_nativedoc_ready": false,
        "document_vision_fallback_configured": false,
        "document_external_configured": false,
        "document_hybrid_chunking_configured": false,
        "local_stt_configured": false,
        "image_generation_configured": false,
    }))
}

// ---- preferences ----

const TEXT_FIELDS: [&str; 7] = [
    "preferred_name",
    "profession",
    "about",
    "working_style",
    "response_style",
    "extra_context",
    "interactive_permission_mode",
];

fn preferences(app: &App) -> seshat_core_types::Result<Value> {
    let stored: Map<String, Value> = app.host.settings().get(PREFERENCES)?.unwrap_or_default();
    let mut out = Map::new();
    for field in TEXT_FIELDS {
        out.insert(
            field.to_owned(),
            stored.get(field).cloned().unwrap_or_else(|| json!("")),
        );
    }
    for field in ["automation_permission_mode"] {
        if let Some(value) = stored.get(field) {
            out.insert(field.to_owned(), value.clone());
        }
    }
    // The most model calls of a turn: null until the person sets one (the host's default, 100, applies).
    out.insert(
        "max_turns".into(),
        stored.get("max_turns").cloned().unwrap_or(Value::Null),
    );
    // The model a turn goes over to when the first keeps failing, `{"provider": ..., "model": ...}`; null until chosen (17.5).
    out.insert(
        "fallback_model".into(),
        stored.get("fallback_model").cloned().unwrap_or(Value::Null),
    );
    // The model that writes the summary of a long conversation, same shape; null: the conversation's own (17.10).
    out.insert(
        "summary_model".into(),
        stored.get("summary_model").cloned().unwrap_or(Value::Null),
    );
    // The model that makes the vectors of the memory search by meaning, `{"provider": ..., "model": ...}`: a local Ollama or a
    // provider with an OpenAI-style embeddings endpoint; null: the memory is searched by words (20.3).
    out.insert(
        "embedding_model".into(),
        stored.get("embedding_model").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "max_sub_agent_depth".into(),
        stored.get("max_sub_agent_depth").cloned().unwrap_or(json!(1)),
    );
    let memory = app.host.memory_settings()?;
    // Learning is the extraction after a turn (14.18d2c); recall stays on, so what the person writes is always used.
    out.insert("memory_enabled".into(), memory.auto_extract.into());
    out.insert("memory_conflicts".into(), memory.conflicts.as_str().into());
    // Null when the person never chose: Automatic, on for models of 200,000 tokens or more (14.16c, 14.17b).
    out.insert(
        "rich_answers_enabled".into(),
        stored
            .get("rich_answers_enabled")
            .filter(|v| v.is_boolean())
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert(
        "rich_families".into(),
        stored.get("rich_families").cloned().unwrap_or_else(|| json!({})),
    );
    // What each family of rich answer components adds to the prompt, in words (14.16b).
    out.insert("rich_family_words".into(), json!(seshat_host::rich_family_words()));
    // Full access (27.4): off until the person turns it on, with its warning; a turn in that mode is refused while it is off.
    out.insert(
        "full_access_enabled".into(),
        stored.get("full_access_enabled").cloned().unwrap_or(json!(false)),
    );
    out.insert(
        "natural_writing_enabled".into(),
        stored.get("natural_writing_enabled").cloned().unwrap_or(json!(false)),
    );
    out.insert("user_id".into(), app.host.identity().current().id.into());
    out.insert("updated_at".into(), now().into());
    Ok(Value::Object(out))
}

async fn get_preferences(State(app): State<Shared>) -> Response {
    match preferences(&app) {
        Ok(value) => Json(value).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn put_preferences(State(app): State<Shared>, Json(body): Json<Map<String, Value>>) -> Response {
    // What the page may set; read-only fields (`rich_family_words`, dates, the user) are dropped.
    let mut kept: Map<String, Value> = match app.host.settings().get(PREFERENCES) {
        Ok(stored) => stored.unwrap_or_default(),
        Err(failure) => return core_error(&failure),
    };
    for field in TEXT_FIELDS {
        if let Some(value) = body.get(field) {
            kept.insert(field.to_owned(), value.clone());
        }
    }
    for field in [
        "automation_permission_mode",
        "max_sub_agent_depth",
        "max_turns",
        "fallback_model",
        "summary_model",
        "embedding_model",
        "rich_answers_enabled",
        "rich_families",
        "natural_writing_enabled",
        "full_access_enabled",
    ] {
        match body.get(field) {
            // Null sets a choice back to its default (Automatic for the rich answers, 14.17b).
            Some(Value::Null) => {
                kept.remove(field);
            }
            Some(value) => {
                kept.insert(field.to_owned(), value.clone());
            }
            None => {}
        }
    }
    if let Err(failure) = app.host.settings().set(PREFERENCES, &kept) {
        return core_error(&failure);
    }
    let enabled = body.get("memory_enabled").and_then(Value::as_bool);
    let conflicts = body
        .get("memory_conflicts")
        .and_then(Value::as_str)
        .and_then(ConflictMode::parse);
    if enabled.is_some() || conflicts.is_some() {
        let result = app.host.memory_settings().and_then(|mut current| {
            if let Some(enabled) = enabled {
                current.enabled = true;
                current.auto_extract = enabled;
            }
            if let Some(conflicts) = conflicts {
                current.conflicts = conflicts;
            }
            app.host.set_memory_settings(&current)
        });
        if let Err(failure) = result {
            return core_error(&failure);
        }
    }
    get_preferences(State(app)).await
}

// ---- providers ----

fn auth_kind(config: &ProviderConfig) -> &'static str {
    match config.kind {
        ProviderKind::ChatGpt => "oauth",
        ProviderKind::Ollama => "none",
        _ if config.id == "llamacpp" || config.id == "vllm" => "none",
        _ => "api_key",
    }
}

/// The `ChatGPT` sign-in a page started, followed in the background until the person has typed the code.
#[derive(Default)]
pub(crate) struct OAuth {
    state: Mutex<OAuthState>,
}

#[derive(Default)]
enum OAuthState {
    #[default]
    Idle,
    Pending,
    Failed(String),
}

fn oauth(app: &App) -> std::sync::MutexGuard<'_, OAuthState> {
    app.oauth.state.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn setting_json(app: &App, config: &ProviderConfig) -> Value {
    let providers = app.host.providers();
    let catalog = app.host.catalog();
    let selection = providers.selection().ok().flatten();
    let is_default = selection.as_ref().is_some_and(|s| s.provider == config.id);
    let has_key = match config.kind {
        ProviderKind::ChatGpt => app.host.chatgpt().is_signed_in().await.unwrap_or(false),
        ProviderKind::Ollama => false,
        _ => providers
            .api_key(config, catalog, |name| std::env::var(name).ok())
            .ok()
            .flatten()
            .is_some(),
    };
    let model_id = match (&selection, is_default) {
        (Some(s), true) => s.model.clone(),
        _ => default_model_of(catalog, config).unwrap_or_default(),
    };
    let pending = matches!(*oauth(app), OAuthState::Pending) && config.kind == ProviderKind::ChatGpt;
    // Whether it is offered in the chat's model picker is `in_chat`; the status is the connection alone.
    let status = if pending && !has_key {
        "pending"
    } else if has_key {
        "connected"
    } else if config.kind == ProviderKind::Ollama || config.is_local() {
        // Nothing to sign in to: the page counts a server that needs no key as ready to answer.
        "ready"
    } else {
        "unconfigured"
    };
    let mut value = json!({
        "id": config.id,
        "user_id": app.host.identity().current().id,
        // The ChatGPT account reads the `openai` catalogue for its models, but it is its own provider on the page.
        "provider": if config.kind == ProviderKind::ChatGpt {
            "chatgpt".to_owned()
        } else {
            config.catalog_id.clone().unwrap_or_else(|| config.id.clone())
        },
        "name": config.name,
        "auth_kind": auth_kind(config),
        "base_url": config.base_url,
        "model_id": model_id,
        "has_api_key": has_key,
        "is_default": is_default,
        "connection_status": status,
        "in_chat": config.enabled,
        "created_at": 0,
        "updated_at": now(),
    });
    if let OAuthState::Failed(message) = &*oauth(app)
        && config.kind == ProviderKind::ChatGpt
    {
        value["last_error"] = message.clone().into();
    }
    value
}

fn default_model_of(catalog: Option<&Catalog>, config: &ProviderConfig) -> Option<String> {
    let id = config.catalog_id.as_deref()?;
    catalog?
        .default_model(id, &ModelPolicy::runtime())
        .map(|m| m.id.clone())
}

async fn list_providers(State(app): State<Shared>) -> Response {
    match app.host.providers().list() {
        Ok(all) => {
            let mut settings = Vec::new();
            for config in &all {
                settings.push(setting_json(&app, config).await);
            }
            Json(json!({"count": settings.len(), "settings": settings})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

async fn get_provider(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match lookup(&app, &id) {
        Ok(config) => Json(setting_json(&app, &config).await).into_response(),
        Err(response) => response,
    }
}

#[derive(Debug, Default, Deserialize)]
struct SettingBody {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    model_id: String,
    /// Whether the provider is offered in the chat's model picker (the card's switch); absent leaves it as it is.
    #[serde(default)]
    in_chat: Option<bool>,
}

fn slug(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "provider".to_owned()
    } else {
        cleaned
    }
}

/// The record a new setting for catalogue provider `provider` stands for: not stored yet.
fn resolve_new(app: &App, body: &SettingBody) -> Result<ProviderConfig, Response> {
    let provider = body.provider.trim();
    if provider.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "provider is required"));
    }
    let name = body.name.trim();
    let url = body.base_url.trim();
    let mut config = match provider {
        "chatgpt" => ProviderConfig::chatgpt(),
        "ollama" => ProviderConfig::new(
            "ollama",
            "Ollama",
            ProviderKind::Ollama,
            if url.is_empty() { OLLAMA_URL } else { url },
        ),
        "llamacpp" => ProviderConfig::new(
            "llamacpp",
            "llama.cpp",
            ProviderKind::OpenAi,
            if url.is_empty() { LLAMACPP_URL } else { url },
        ),
        "vllm" => ProviderConfig::new(
            "vllm",
            "vLLM",
            ProviderKind::OpenAi,
            if url.is_empty() { VLLM_URL } else { url },
        ),
        _ => {
            let catalog = app.host.catalog();
            let known = catalog.and_then(|c| c.provider(provider));
            match (known, url.is_empty()) {
                (Some(entry), _) if entry.verified && callable(entry) => {
                    // The catalogue's own record (URL, key variable, protocol); an explicit URL replaces its address.
                    let Some(catalog) = catalog else {
                        return Err(error(StatusCode::BAD_REQUEST, "the host has no catalogue"));
                    };
                    let mut record =
                        Providers::config_from_catalog(catalog, provider).map_err(|failure| core_error(&failure))?;
                    if !url.is_empty() {
                        url.trim_end_matches('/').clone_into(&mut record.base_url);
                    }
                    record
                }
                (_, false) => {
                    let mut record = ProviderConfig::new(slug(provider), provider, ProviderKind::OpenAi, url);
                    record.catalog_id = known.map(|e| e.id.clone());
                    record
                }
                (_, true) => {
                    return Err(error(StatusCode::BAD_REQUEST, "base_url is required for this provider"));
                }
            }
        }
    };
    if !name.is_empty() {
        name.clone_into(&mut config.name);
    }
    Ok(config)
}

fn callable(entry: &seshat_model_catalog::Provider) -> bool {
    matches!(&entry.protocol, Some(Protocol::OpenAiCompatible))
        || matches!(&entry.protocol, Some(Protocol::Other(p)) if p.contains("anthropic") || p == "@ai-sdk/google")
        || entry.id == "openai"
        || entry.id == "anthropic"
}

/// Asks an embedding model for a vector, to see that the choice works (20.3): `{provider, model}` in, `{ok, dims, millis}` out.
async fn check_embedding(State(app): State<Shared>, Json(body): Json<SettingBody>) -> Response {
    let model = body.model_id.trim();
    if body.provider.trim().is_empty() || model.is_empty() {
        return error(StatusCode::BAD_REQUEST, "name a provider and a model");
    }
    match app.host.check_embedder(body.provider.trim(), model).await {
        Ok(found) => Json(json!({"ok": true, "dims": found.dims, "millis": found.millis})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn create_provider(State(app): State<Shared>, Json(body): Json<SettingBody>) -> Response {
    let config = match resolve_new(&app, &body) {
        Ok(config) => config,
        Err(response) => return response,
    };
    let providers = app.host.providers();
    let saved = match providers.upsert(config) {
        Ok(saved) => saved,
        Err(failure) => return core_error(&failure),
    };
    if !body.api_key.trim().is_empty()
        && let Err(failure) = providers.set_key(&saved.id, &body.api_key)
    {
        return core_error(&failure);
    }
    (StatusCode::CREATED, Json(setting_json(&app, &saved).await)).into_response()
}

async fn update_provider(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<SettingBody>) -> Response {
    let mut config = match lookup(&app, &id) {
        Ok(config) => config,
        Err(response) => return response,
    };
    if !body.name.trim().is_empty() {
        body.name.trim().clone_into(&mut config.name);
    }
    if !body.base_url.trim().is_empty() {
        body.base_url.trim().clone_into(&mut config.base_url);
    }
    if let Some(in_chat) = body.in_chat {
        config.enabled = in_chat;
    }
    let providers = app.host.providers();
    let config = match providers.upsert(config) {
        Ok(saved) => saved,
        Err(failure) => return core_error(&failure),
    };
    if !body.api_key.trim().is_empty()
        && let Err(failure) = providers.set_key(&config.id, &body.api_key)
    {
        return core_error(&failure);
    }
    if !body.model_id.trim().is_empty() {
        let is_default = providers
            .selection()
            .ok()
            .flatten()
            .is_none_or(|s| s.provider == config.id);
        if is_default && let Err(failure) = providers.select(&Selection::new(&config.id, body.model_id.trim())) {
            return core_error(&failure);
        }
    }
    Json(setting_json(&app, &config).await).into_response()
}

async fn delete_provider(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.providers().remove(&id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no provider setting `{id}`")),
        Err(failure) => core_error(&failure),
    }
}

/// Makes the provider the default. `?model=` names the model it opens on (the one the person just picked): without it, the
/// model already chosen, the catalogue's own, or the first custom one.
async fn set_default(
    State(app): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    let config = match lookup(&app, &id) {
        Ok(config) => config,
        Err(response) => return response,
    };
    let providers = app.host.providers();
    let chosen = query
        .get("model")
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty());
    let model = chosen
        .or_else(|| {
            providers
                .selection()
                .ok()
                .flatten()
                .filter(|s| s.provider == id)
                .map(|s| s.model)
        })
        .or_else(|| default_model_of(app.host.catalog(), &config))
        .or_else(|| custom_models(&app, &id).into_iter().next().map(|m| m.model_id));
    let Some(model) = model else {
        return error(
            StatusCode::BAD_REQUEST,
            "no model is known for this provider yet: sync or add one first",
        );
    };
    match providers.select(&Selection::new(&id, model)) {
        Ok(()) => Json(setting_json(&app, &config).await).into_response(),
        Err(failure) => core_error(&failure),
    }
}

// ---- the models of a setting ----

#[derive(Clone, Debug, Default, serde::Serialize, Deserialize)]
struct CustomModel {
    model_id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    context_window: u32,
    #[serde(default)]
    max_output: u32,
}

fn custom_models(app: &App, id: &str) -> Vec<CustomModel> {
    let all: BTreeMap<String, Vec<CustomModel>> = app
        .host
        .settings()
        .get(CUSTOM_MODELS)
        .ok()
        .flatten()
        .unwrap_or_default();
    all.get(id).cloned().unwrap_or_default()
}

fn model_json(app: &App, config: &ProviderConfig, entries: &[ModelEntry]) -> Vec<Value> {
    let selection = app.host.providers().selection().ok().flatten();
    let mut out: Vec<Value> = entries
        .iter()
        .enumerate()
        .map(|(order, entry)| {
            json!({
                "id": entry.id,
                "provider_setting_id": config.id,
                "model_id": entry.id,
                "display_name": entry.name,
                "context_window": entry.context_window.unwrap_or(0),
                "max_output": 0,
                "default_temperature": 1.0,
                "description": "",
                "is_default": selection.as_ref().is_some_and(|s| s.provider == config.id && s.model == entry.id),
                "sort_order": order,
                "source": if entry.source == ModelSource::Live { "user" } else { "catalog" },
                "created_at": 0,
                "updated_at": 0,
            })
        })
        .collect();
    for custom in custom_models(app, &config.id) {
        if out.iter().any(|m| m["model_id"] == custom.model_id.as_str()) {
            continue;
        }
        let order = out.len();
        out.push(json!({
            "id": custom.model_id,
            "provider_setting_id": config.id,
            "model_id": custom.model_id,
            "display_name": if custom.display_name.is_empty() { custom.model_id.clone() } else { custom.display_name.clone() },
            "context_window": custom.context_window,
            "max_output": custom.max_output,
            "default_temperature": 1.0,
            "description": "",
            "is_default": selection.as_ref().is_some_and(|s| s.provider == config.id && s.model == custom.model_id),
            "sort_order": order,
            "source": "user",
            "created_at": 0,
            "updated_at": 0,
        }));
    }
    out
}

/// The model ids a provider's own list gave the last time it was asked, kept in the settings.
fn synced_ids(app: &App, id: &str) -> Option<Vec<String>> {
    let all: BTreeMap<String, Vec<String>> = app.host.settings().get(SYNCED_MODELS).ok().flatten()?;
    all.get(id).cloned()
}

/// Asks the provider for its models and keeps the answer, so the picker can list them without asking again.
async fn sync_now(app: &App, config: &ProviderConfig) -> seshat_core_types::Result<Vec<String>> {
    let key = app
        .host
        .providers()
        .api_key(config, app.host.catalog(), |name| std::env::var(name).ok())?;
    let ids = live_models(config, key.as_deref(), app.host.egress()).await?;
    let mut all: BTreeMap<String, Vec<String>> = app.host.settings().get(SYNCED_MODELS)?.unwrap_or_default();
    all.insert(config.id.clone(), ids.clone());
    app.host.settings().set(SYNCED_MODELS, &all)?;
    Ok(ids)
}

/// The models to offer for a setting: what the catalogue knows narrowed to what the account offers, what the provider's
/// own list gave, and the model that is the default. A provider the catalogue does not know (a local server) is asked for
/// its list the first time.
async fn models_of(app: &App, config: &ProviderConfig) -> Vec<ModelEntry> {
    let catalog = app.host.catalog();
    // What is downloaded can be chosen before it runs: the models folder is the list, and the server is started on the one a
    // chat asks for. The model the server reported (a path) stays when it is not one of the files.
    if config.id == "llamacpp" {
        let mut entries = app.host.llama_model_entries();
        let chosen = app
            .host
            .providers()
            .selection()
            .ok()
            .flatten()
            .filter(|s| s.provider == config.id)
            .map(|s| s.model);
        if let Some(model) = chosen {
            let name = std::path::Path::new(&model)
                .file_name()
                .map_or_else(|| model.clone(), |n| n.to_string_lossy().into_owned());
            if !entries.iter().any(|e| e.id == name || e.id == model) {
                entries.extend(merge_models(catalog, None, Some(&[model])));
            }
        }
        return entries;
    }
    let mut live = synced_ids(app, &config.id);
    // A server on this machine is asked every time: what was pulled or deleted since the last ask shows at once.
    if config.is_local() && !matches!(config.id.as_str(), "llamacpp") {
        let fresh = tokio::time::timeout(std::time::Duration::from_secs(2), sync_now(app, config))
            .await
            .ok()
            .and_then(Result::ok);
        live = fresh.or(live);
    }
    let catalogued = !merge_models(catalog, config.catalog_id.as_deref(), None).is_empty();
    if live.is_none() && !catalogued {
        live = tokio::time::timeout(std::time::Duration::from_secs(4), sync_now(app, config))
            .await
            .ok()
            .and_then(Result::ok);
    }
    let chosen = app
        .host
        .providers()
        .selection()
        .ok()
        .flatten()
        .filter(|s| s.provider == config.id)
        .map(|s| s.model);
    match (live, chosen) {
        (Some(mut ids), chosen) => {
            ids.extend(chosen.filter(|model| !ids.contains(model)));
            merge_models(catalog, config.catalog_id.as_deref(), Some(&ids))
        }
        (None, Some(model)) if !catalogued => merge_models(catalog, config.catalog_id.as_deref(), Some(&[model])),
        (None, _) => merge_models(catalog, config.catalog_id.as_deref(), None),
    }
}

async fn list_models(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match lookup(&app, &id) {
        Ok(config) => {
            let entries = models_of(&app, &config).await;
            let models = model_json(&app, &config, &entries);
            Json(json!({"count": models.len(), "models": models})).into_response()
        }
        Err(response) => response,
    }
}

async fn sync_models(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let config = match lookup(&app, &id) {
        Ok(config) => config,
        Err(response) => return response,
    };
    let live = sync_now(&app, &config).await;
    let synced = live.is_ok();
    let entries = models_of(&app, &config).await;
    let models = model_json(&app, &config, &entries);
    let mut body = json!({"count": models.len(), "models": models, "synced": synced});
    if let Err(failure) = &live {
        body["error"] = failure.message().into();
    }
    Json(body).into_response()
}

#[derive(Debug, Default, Deserialize)]
struct CustomModelBody {
    #[serde(default)]
    model_id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    context_window: u32,
    #[serde(default)]
    max_output: u32,
    #[serde(default)]
    is_default: bool,
}

async fn create_model(
    State(app): State<Shared>,
    Path(id): Path<String>,
    Json(body): Json<CustomModelBody>,
) -> Response {
    let config = match lookup(&app, &id) {
        Ok(config) => config,
        Err(response) => return response,
    };
    let model_id = body.model_id.trim();
    if model_id.is_empty() {
        return error(StatusCode::BAD_REQUEST, "model_id is required");
    }
    let mut all: BTreeMap<String, Vec<CustomModel>> = app
        .host
        .settings()
        .get(CUSTOM_MODELS)
        .ok()
        .flatten()
        .unwrap_or_default();
    let list = all.entry(id.clone()).or_default();
    list.retain(|m| m.model_id != model_id);
    list.push(CustomModel {
        model_id: model_id.to_owned(),
        display_name: body.display_name.trim().to_owned(),
        context_window: body.context_window,
        max_output: body.max_output,
    });
    if let Err(failure) = app.host.settings().set(CUSTOM_MODELS, &all) {
        return core_error(&failure);
    }
    if body.is_default
        && let Err(failure) = app.host.providers().select(&Selection::new(&id, model_id))
    {
        return core_error(&failure);
    }
    let entries = merge_models(app.host.catalog(), config.catalog_id.as_deref(), None);
    let models = model_json(&app, &config, &entries);
    let created = models
        .into_iter()
        .find(|m| m["model_id"] == model_id)
        .unwrap_or(Value::Null);
    (StatusCode::CREATED, Json(created)).into_response()
}

// ---- the catalogue ----

fn choice_json(entry: &seshat_model_catalog::Provider, main: bool) -> Value {
    json!({
        "id": entry.id,
        "name": entry.name,
        "description": "",
        "auth_type": "api_key",
        "key_env_vars": entry.env,
        "base_url": entry.base_url.clone().unwrap_or_default(),
        "model_count": entry.models.len(),
        "unverified": !entry.verified && !main,
    })
}

async fn provider_choices(State(app): State<Shared>) -> Json<Value> {
    let catalog = app.host.catalog();
    let mut main: Vec<Value> = Vec::new();
    for id in MAIN {
        match id {
            "chatgpt" => main.push(json!({
                "id": "chatgpt", "name": "ChatGPT", "description": "Your ChatGPT account, by device sign-in",
                "auth_type": "oauth", "key_env_vars": [], "base_url": "", "model_count": 0, "unverified": false,
            })),
            "llamacpp" => main.push(json!({
                "id": "llamacpp", "name": "llama.cpp", "description": "llama-server on this machine",
                "auth_type": "none", "key_env_vars": [], "base_url": LLAMACPP_URL, "model_count": 0, "unverified": false,
            })),
            "vllm" => main.push(json!({
                "id": "vllm", "name": "vLLM", "description": "A vLLM server",
                "auth_type": "none", "key_env_vars": [], "base_url": VLLM_URL, "model_count": 0, "unverified": false,
            })),
            "ollama" => main.push(json!({
                "id": "ollama", "name": "Ollama", "description": "Models on this machine",
                "auth_type": "none", "key_env_vars": [], "base_url": OLLAMA_URL, "model_count": 0, "unverified": false,
            })),
            other => {
                if let Some(entry) = catalog.and_then(|c| c.provider(other)) {
                    main.push(choice_json(entry, true));
                }
            }
        }
    }
    let mut more: Vec<&seshat_model_catalog::Provider> = catalog
        .map(|c| {
            c.providers()
                .filter(|p| callable(p) && !MAIN.contains(&p.id.as_str()))
                .collect()
        })
        .unwrap_or_default();
    more.sort_by_key(|p| p.name.to_lowercase());
    let more: Vec<Value> = more.into_iter().map(|p| choice_json(p, false)).collect();
    Json(json!({"main": main, "more": more}))
}

async fn models_catalog(State(app): State<Shared>) -> Json<Value> {
    let Some(catalog) = app.host.catalog() else {
        return Json(json!({"providers": [], "count": 0}));
    };
    let mut providers: Vec<&seshat_model_catalog::Provider> =
        catalog.providers().filter(|p| p.verified && callable(p)).collect();
    providers.sort_by_key(|p| p.name.to_lowercase());
    let providers: Vec<Value> = providers
        .into_iter()
        .map(|p| {
            let models: Vec<Value> = p
                .sorted_models()
                .into_iter()
                .map(|m| {
                    json!({
                        "id": m.id,
                        "description": m.name,
                        "context_window": m.context_window,
                        "max_output": m.max_output.unwrap_or(0),
                    })
                })
                .collect();
            json!({"name": p.id, "display_name": p.name, "description": "", "auth_type": "api_key", "models": models})
        })
        .collect();
    Json(json!({"count": providers.len(), "providers": providers}))
}

async fn check_key(State(app): State<Shared>, Json(body): Json<SettingBody>) -> Response {
    let config = match resolve_new(&app, &body) {
        Ok(config) => config,
        Err(response) => return response,
    };
    let key = body.api_key.trim();
    if key.is_empty() && !config.is_local() && config.kind != ProviderKind::Ollama {
        return Json(json!({"status": "unchecked", "message": "no key to check"})).into_response();
    }
    let key = (!key.is_empty()).then_some(key);
    let verdict = match live_models(&config, key, app.host.egress()).await {
        Ok(_) => json!({"status": "ok"}),
        Err(failure) => {
            let status = match failure.kind() {
                ErrorKind::Auth => "rejected",
                ErrorKind::Unavailable | ErrorKind::Denied => "unreachable",
                _ => "unchecked",
            };
            json!({"status": status, "message": failure.message()})
        }
    };
    Json(verdict).into_response()
}

// ---- the ChatGPT sign-in ----

async fn oauth_start(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let config = match lookup(&app, &id) {
        Ok(config) => config,
        Err(response) => return response,
    };
    if config.kind != ProviderKind::ChatGpt {
        return error(StatusCode::BAD_REQUEST, "this provider does not sign in by device code");
    }
    let account = app.host.chatgpt();
    let code = match account.start(app.host.egress()).await {
        Ok(code) => code,
        Err(failure) => return core_error(&failure),
    };
    let answer = json!({
        "status": "pending",
        "user_code": code.user_code,
        "verification_url": code.verification_url,
        "poll_interval_seconds": code.interval.as_secs(),
        "expires_at": now() + 900,
    });
    *oauth(&app) = OAuthState::Pending;
    let (egress, app) = (app.host.egress(), Arc::clone(&app));
    tokio::spawn(async move {
        let outcome = account.finish(egress, &code, &CancellationToken::new()).await;
        *oauth(&app) = match outcome {
            Ok(()) => OAuthState::Idle,
            Err(failure) => OAuthState::Failed(failure.message().to_owned()),
        };
    });
    Json(answer).into_response()
}

async fn oauth_poll(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match lookup(&app, &id) {
        Ok(config) => Json(setting_json(&app, &config).await).into_response(),
        Err(response) => response,
    }
}

async fn oauth_disconnect(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let config = match lookup(&app, &id) {
        Ok(config) => config,
        Err(response) => return response,
    };
    *oauth(&app) = OAuthState::Idle;
    if let Err(failure) = app.host.chatgpt().sign_out().await {
        return core_error(&failure);
    }
    Json(setting_json(&app, &config).await).into_response()
}

/// Which local engines answer, and the models they hold: what the page offers to download for, or to pick from.
async fn local_engines(State(app): State<Shared>) -> Json<Value> {
    let found = app.host.local_engines().await;
    // An engine the person already runs is set up as a provider here: no setup step.
    app.host.adopt_local_engines(&found);
    let engines: Vec<Value> = found
        .into_iter()
        .map(|e| {
            let models: Vec<Value> = e
                .models
                .iter()
                .map(|m| json!({"name": m.name, "size": m.size, "context_max": m.context_max, "parameters": m.parameters}))
                .collect();
            json!({
                "id": e.id, "name": e.name, "url": e.url, "running": e.running,
                "version": e.version, "models": models,
            })
        })
        .collect();
    Json(json!({"engines": engines}))
}
