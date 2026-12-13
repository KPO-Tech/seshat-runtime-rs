//! The agent presets' routes (14.8c4b), in the shapes of the page (`components/skills/agents/agentTypes.ts`).

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use serde_json::{Value, json};
use seshat_host::AgentPreset;

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/agents", get(list).post(create))
        .route("/agents/{slug}", put(update).delete(remove))
}

/// A preset as the page reads it.
fn agent_json(preset: &AgentPreset) -> Value {
    json!({
        "id": preset.slug,
        "slug": preset.slug,
        "name": preset.name,
        "when_to_use": preset.when_to_use,
        "system_prompt": preset.system_prompt,
        "model": preset.model,
        "tools": preset.tools.clone().unwrap_or_default(),
        "disallowed_tools": preset.disallowed_tools,
        "max_turns": preset.max_turns,
        "permission_mode": preset.permission_mode,
        "mcp_servers": preset.mcp_servers,
        "icon": preset.icon,
        "enabled": preset.enabled,
        "source": "user",
    })
}

/// A preset from the page's body; `slug` names the one updated (else the body's).
fn from_body(body: &Value, slug: Option<&str>) -> Result<AgentPreset, Response> {
    let text = |key: &str| body[key].as_str().unwrap_or("").trim().to_owned();
    let optional = |key: &str| Some(text(key)).filter(|value| !value.is_empty());
    let list = |key: &str| -> Vec<String> {
        body[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let slug = slug.map_or_else(|| text("slug"), str::to_owned);
    if slug.is_empty() {
        return Err(error(StatusCode::BAD_REQUEST, "an agent needs a slug"));
    }
    let mut preset = AgentPreset::new(slug, text("name"));
    preset.when_to_use = text("when_to_use");
    body["system_prompt"]
        .as_str()
        .unwrap_or("")
        .clone_into(&mut preset.system_prompt);
    preset.model = optional("model");
    // No tool listed means every tool, as the page means it.
    preset.tools = Some(list("tools")).filter(|tools| !tools.is_empty());
    preset.disallowed_tools = list("disallowed_tools");
    preset.max_turns = body["max_turns"]
        .as_u64()
        .and_then(|turns| u32::try_from(turns).ok())
        .filter(|turns| *turns > 0);
    preset.permission_mode = optional("permission_mode");
    preset.mcp_servers = list("mcp_servers");
    preset.icon = optional("icon");
    preset.enabled = body["enabled"].as_bool().unwrap_or(true);
    Ok(preset)
}

fn save(app: &Shared, preset: AgentPreset) -> Response {
    match app.host.agents().upsert(preset) {
        Ok(saved) => Json(agent_json(&saved)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn list(State(app): State<Shared>) -> Response {
    match app.host.agents().list() {
        Ok(all) => {
            let agents: Vec<Value> = all.iter().map(agent_json).collect();
            Json(json!({"count": agents.len(), "agents": agents})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

async fn create(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let preset = match from_body(&body, None) {
        Ok(preset) => preset,
        Err(response) => return response,
    };
    match app.host.agents().get(&preset.slug) {
        Ok(Some(_)) => error(
            StatusCode::CONFLICT,
            format!("an agent `{}` exists already", preset.slug),
        ),
        Ok(None) => save(&app, preset),
        Err(failure) => core_error(&failure),
    }
}

async fn update(State(app): State<Shared>, Path(slug): Path<String>, Json(body): Json<Value>) -> Response {
    match app.host.agents().get(&slug) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, format!("there is no agent `{slug}`")),
        Err(failure) => return core_error(&failure),
    }
    match from_body(&body, Some(&slug)) {
        Ok(preset) => save(&app, preset),
        Err(response) => response,
    }
}

async fn remove(State(app): State<Shared>, Path(slug): Path<String>) -> Response {
    match app.host.agents().remove(&slug) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no agent `{slug}`")),
        Err(failure) => core_error(&failure),
    }
}
