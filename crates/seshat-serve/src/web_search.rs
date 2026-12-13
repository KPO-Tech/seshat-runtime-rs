//! The web search routes (14.8c3): the preferences, the providers (changed and tested from the page), the domain
//! catalogue and the log of searches.
//!
//! The shapes are the frontend's own (`components/config/web-search/webSearchTypes.ts`).

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_host::{SearchKind, SearchProviderUpdate, SearchStatus, WebSearchPrefs, domain_catalog};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/web/search/settings", get(get_settings).put(put_settings))
        .route("/web/search/providers", get(list_providers))
        .route("/web/search/providers/{provider}", put(update_provider))
        .route("/web/search/providers/{provider}/test", post(test_provider))
        .route("/web/search/domain-catalog", get(catalog))
        .route("/web/search/logs", get(logs))
}

fn kind_of(word: &str) -> Result<SearchKind, Response> {
    SearchKind::parse(word).ok_or_else(|| error(StatusCode::NOT_FOUND, format!("unknown search provider `{word}`")))
}

fn settings_json(prefs: &WebSearchPrefs, used_today: u32) -> Value {
    json!({
        "user_id": "local",
        "enabled": prefs.enabled,
        // The Go backend chose providers by model provider setting; here the providers themselves say whether they are on.
        "provider_setting_ids": [],
        "allow_env_fallback": prefs.allow_env_fallback,
        "allowed_domains": prefs.allowed_domains,
        "blocked_domains": prefs.blocked_domains,
        "max_queries_per_day": prefs.max_queries_per_day,
        "semantic_rerank": prefs.semantic_rerank,
        "queries_today": used_today,
        // One person on one machine: no organization adds domains.
        "org_allowed_domains": [],
        "org_blocked_domains": [],
    })
}

async fn get_settings(State(app): State<Shared>) -> Response {
    match app.host.web_search().prefs() {
        Ok(prefs) => Json(settings_json(&prefs, app.host.searches_today())).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct SettingsBody {
    enabled: Option<bool>,
    allow_env_fallback: Option<bool>,
    allowed_domains: Option<Vec<String>>,
    blocked_domains: Option<Vec<String>>,
    max_queries_per_day: Option<i64>,
    semantic_rerank: Option<bool>,
}

async fn put_settings(State(app): State<Shared>, Json(body): Json<SettingsBody>) -> Response {
    let mut prefs = match app.host.web_search().prefs() {
        Ok(prefs) => prefs,
        Err(failure) => return core_error(&failure),
    };
    if let Some(limit) = body.max_queries_per_day {
        match u32::try_from(limit) {
            Ok(limit) => prefs.max_queries_per_day = limit,
            Err(_) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "max_queries_per_day must be a whole number from 0",
                );
            }
        }
    }
    if let Some(enabled) = body.enabled {
        prefs.enabled = enabled;
    }
    if let Some(fallback) = body.allow_env_fallback {
        prefs.allow_env_fallback = fallback;
    }
    if let Some(semantic) = body.semantic_rerank {
        prefs.semantic_rerank = semantic;
    }
    if let Some(domains) = body.allowed_domains {
        prefs.allowed_domains = domains;
    }
    if let Some(domains) = body.blocked_domains {
        prefs.blocked_domains = domains;
    }
    match app.host.web_search().set_prefs(&prefs) {
        Ok(saved) => {
            // Other domains, other searches: what was found under the old rules is not served again.
            app.host.clear_search_cache();
            Json(settings_json(&saved, app.host.searches_today())).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

fn provider_json(status: &SearchStatus, priority: usize) -> Value {
    let kind = status.config.kind;
    let default_url = kind.default_url().unwrap_or_default();
    // A key from the environment makes the provider as ready as a saved one; the page shows where it comes from.
    let has_key = status.has_key || (status.from_env && kind.needs_key());
    json!({
        "provider": kind.word(),
        "label": kind.label(),
        "enabled": status.config.enabled,
        "has_api_key": has_key,
        "base_url": status.config.base_url.as_deref().unwrap_or(default_url),
        "auth_username": status.config.auth_username.as_deref().unwrap_or_default(),
        "requires_api_key": kind.needs_key(),
        "requires_base_url": kind.needs_url(),
        "default_base_url": default_url,
        "priority": priority * 10 + 10,
        "source": if status.from_env { "environment" } else { "" },
        "usable": status.usable,
        "signup_url": kind.signup_url(),
        "free_tier": kind.free_tier(),
    })
}

async fn list_providers(State(app): State<Shared>) -> Response {
    // A SearXNG started since the last look (`make searxng-up`) is found and turned on here, before the list is read.
    app.host.detect_searxng().await;
    match app.host.web_search().list() {
        Ok(all) => {
            let providers: Vec<Value> = all.iter().enumerate().map(|(n, s)| provider_json(s, n)).collect();
            Json(json!({"count": providers.len(), "providers": providers})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize, Default)]
struct ProviderBody {
    enabled: Option<bool>,
    api_key: Option<String>,
    base_url: Option<String>,
    auth_username: Option<String>,
}

impl ProviderBody {
    fn update(self) -> SearchProviderUpdate {
        let mut update = SearchProviderUpdate::new();
        update.enabled = self.enabled;
        update.api_key = self.api_key;
        update.base_url = self.base_url;
        update.auth_username = self.auth_username;
        update
    }
}

async fn update_provider(
    State(app): State<Shared>,
    Path(provider): Path<String>,
    Json(body): Json<ProviderBody>,
) -> Response {
    let kind = match kind_of(&provider) {
        Ok(kind) => kind,
        Err(response) => return response,
    };
    if let Err(failure) = app.host.web_search().update(kind, body.update()) {
        return core_error(&failure);
    }
    // Another provider, or another key: the next search asks the providers as they are now.
    app.host.clear_search_cache();
    match app.host.web_search().list() {
        Ok(all) => match all.iter().position(|s| s.config.kind == kind) {
            Some(n) => Json(provider_json(&all[n], n)).into_response(),
            None => error(StatusCode::NOT_FOUND, format!("unknown search provider `{provider}`")),
        },
        Err(failure) => core_error(&failure),
    }
}

async fn test_provider(
    State(app): State<Shared>,
    Path(provider): Path<String>,
    body: Option<Json<ProviderBody>>,
) -> Response {
    let kind = match kind_of(&provider) {
        Ok(kind) => kind,
        Err(response) => return response,
    };
    let typed = body.map(|Json(body)| body).unwrap_or_default().update();
    match app.host.test_search_provider(kind, &typed).await {
        Ok(test) => Json(json!({"ok": test.ok, "latency_ms": test.latency_ms, "error": test.error})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn catalog() -> Response {
    match domain_catalog() {
        Ok(categories) => Json(json!({"categories": categories})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct LogQuery {
    limit: Option<usize>,
}

async fn logs(State(app): State<Shared>, Query(query): Query<LogQuery>) -> Response {
    let entries = app.host.search_log(query.limit.unwrap_or(50).clamp(1, 200));
    Json(json!({"count": entries.len(), "logs": entries})).into_response()
}
