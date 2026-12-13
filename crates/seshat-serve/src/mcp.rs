//! The MCP routes (14.8c4a): the servers a person keeps, their import, their reload and the tools they offer, in the
//! shapes of the page (`components/config/mcp/mcpTypes.ts`).
//!
//! A server's environment values (stdio) and headers (HTTP) are secrets: they are read back as
//! [`MCP_KEPT_VALUE`], and that value sent back keeps the one kept (the page's on/off switch sends the whole server).

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde_json::{Map, Value, json};
use seshat_host::{MCP_KEPT_VALUE, McpServerConfig, McpTransport};
use seshat_model_api::CancellationToken;

use crate::app::{Shared, core_error, error};

/// How long a call to a server may take when none is set (the page's default).
const DEFAULT_TIMEOUT: u64 = 30;

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/mcp/config", get(list).post(create))
        .route("/mcp/config/import-json", post(import))
        .route("/mcp/config/{id}", put(update).delete(remove))
        .route("/mcp/reload", post(reload))
        .route("/mcp/tools", get(tools))
        // The organisation's catalogue is SeshatCloud's: there is none on a host of one person.
        .route("/mcp/org-catalog", get(no_catalog))
}

/// A server as the page reads it: its secret values masked.
fn server_json(config: &McpServerConfig) -> Value {
    let masked: Map<String, Value> = config
        .secret_names
        .iter()
        .map(|name| (name.clone(), json!(MCP_KEPT_VALUE)))
        .collect();
    let mut server = json!({
        "id": config.id,
        "name": config.id,
        "display_name": config.display_name.clone().unwrap_or_default(),
        "timeout_secs": config.timeout_secs.unwrap_or(DEFAULT_TIMEOUT),
        "enabled": config.enabled,
        "source": "local",
    });
    match &config.transport {
        McpTransport::Stdio { command, args } => {
            server["server_type"] = json!("stdio");
            server["command"] = json!(command);
            server["args"] = json!(args);
            server["env"] = Value::Object(masked);
        }
        McpTransport::Http { url } => {
            server["server_type"] = json!("http");
            server["url"] = json!(url);
            server["headers"] = Value::Object(masked);
        }
        _ => {}
    }
    server
}

fn bad_request(message: impl Into<String>) -> Response {
    error(StatusCode::BAD_REQUEST, message)
}

/// The text values of an object field (`env`, `headers`).
fn pairs(body: &Value, key: &str) -> BTreeMap<String, String> {
    body[key]
        .as_object()
        .map(|map| {
            map.iter()
                .filter_map(|(name, value)| value.as_str().map(|value| (name.trim().to_owned(), value.to_owned())))
                .filter(|(name, _)| !name.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// A server and its secret values from the page's body; `id` names the one updated (else its `name`).
fn from_body(body: &Value, id: Option<&str>) -> Result<(McpServerConfig, BTreeMap<String, String>), Response> {
    let id = id
        .map(str::to_owned)
        .or_else(|| body["name"].as_str().map(|name| name.trim().to_owned()))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| bad_request("an MCP server needs a name"))?;
    let text = |key: &str| body[key].as_str().unwrap_or("").trim().to_owned();
    let (transport, values) = if body["server_type"].as_str().unwrap_or("stdio") == "stdio" {
        let args = body["args"]
            .as_array()
            .map(|args| args.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        (
            McpTransport::Stdio {
                command: text("command"),
                args,
            },
            pairs(body, "env"),
        )
    } else {
        (McpTransport::Http { url: text("url") }, pairs(body, "headers"))
    };
    let mut config = McpServerConfig::new(id, transport);
    config.display_name = Some(text("display_name")).filter(|name| !name.is_empty());
    config.timeout_secs = body["timeout_secs"].as_u64().filter(|secs| *secs > 0);
    config.enabled = body["enabled"].as_bool().unwrap_or(true);
    Ok((config, values))
}

/// Keeps a server and its values, and answers it as the page reads it.
fn save(app: &Shared, config: McpServerConfig, values: &BTreeMap<String, String>) -> Response {
    let mcp = app.host.mcp();
    let id = config.id.clone();
    if let Err(failure) = mcp.upsert(config).and_then(|_| mcp.set_values(&id, values)) {
        return core_error(&failure);
    }
    match mcp.get(&id) {
        Ok(Some(saved)) => Json(server_json(&saved)).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, format!("there is no MCP server `{id}`")),
        Err(failure) => core_error(&failure),
    }
}

async fn list(State(app): State<Shared>) -> Response {
    match app.host.mcp().list() {
        Ok(all) => {
            // The connectors are MCP servers of the host, shown on their own (`/connectors/catalog`), never here.
            let servers: Vec<Value> = all
                .iter()
                .filter(|config| !config.id.starts_with(seshat_host::CONNECTOR_PREFIX))
                .map(server_json)
                .collect();
            Json(json!({"count": servers.len(), "servers": servers})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

async fn create(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let (config, values) = match from_body(&body, None) {
        Ok(found) => found,
        Err(response) => return response,
    };
    match app.host.mcp().get(&config.id) {
        Ok(Some(_)) => {
            return error(
                StatusCode::CONFLICT,
                format!("an MCP server `{}` exists already", config.id),
            );
        }
        Ok(None) => {}
        Err(failure) => return core_error(&failure),
    }
    save(&app, config, &values)
}

async fn update(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    match app.host.mcp().get(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, format!("there is no MCP server `{id}`")),
        Err(failure) => return core_error(&failure),
    }
    let (config, values) = match from_body(&body, Some(&id)) {
        Ok(found) => found,
        Err(response) => return response,
    };
    save(&app, config, &values)
}

async fn remove(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.mcp().remove(&id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no MCP server `{id}`")),
        Err(failure) => core_error(&failure),
    }
}

/// `POST /mcp/config/import-json`: the body's `{"mcpServers": ...}` (or its `json` text), else the host's own
/// `mcp.json` in its data folder, as the Go runtime read its own. The body is read raw: the page sends the button's
/// call with a JSON content type and nothing in it, which a JSON extractor refuses.
async fn import(State(app): State<Shared>, body: axum::body::Bytes) -> Response {
    let given = if body.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        match serde_json::from_slice::<Value>(&body) {
            Ok(body) => Some(body),
            Err(problem) => return bad_request(format!("the body is not JSON: {problem}")),
        }
    }
    .filter(|body| !body.is_null() && body != &json!({}));
    let text = match given {
        Some(Value::String(text)) => text,
        Some(body) => match body["json"].as_str() {
            Some(text) => text.to_owned(),
            None => body.to_string(),
        },
        None => {
            let file = app.host.data_dir().join("mcp.json");
            match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(_) => {
                    return bad_request(format!(
                        "there is no mcp.json to import in {}",
                        app.host.data_dir().display()
                    ));
                }
            }
        }
    };
    match app.host.mcp().import_json(&text) {
        Ok(added) => {
            let names: Vec<&str> = added.iter().map(|config| config.id.as_str()).collect();
            Json(json!({
                "imported": added.len(),
                "message": format!("Imported {} MCP server(s): {}", added.len(), names.join(", ")),
            }))
            .into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// `POST /mcp/reload`: stops what ran and starts every enabled server; each has its status.
async fn reload(State(app): State<Shared>) -> Response {
    match app.host.mcp_reload(&CancellationToken::new()).await {
        Ok(status) => {
            let servers: Vec<Value> = status
                .iter()
                .map(|server| {
                    json!({
                        "name": server.id,
                        "ok": server.ok,
                        "error": server.error,
                        "tools": server.tools,
                        "source": "local",
                    })
                })
                .collect();
            let reloaded = status.iter().filter(|server| server.ok).count();
            Json(json!({"reloaded": reloaded, "servers": servers})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// `GET /mcp/tools`: the tools of the running servers, by server.
async fn tools(State(app): State<Shared>) -> Response {
    let mut by_server: Map<String, Value> = Map::new();
    for tool in app.host.mcp_tools() {
        let entry = json!({"name": tool.name, "description": tool.description});
        match by_server.get_mut(&tool.server).and_then(Value::as_array_mut) {
            Some(list) => list.push(entry),
            None => {
                by_server.insert(tool.server, json!([entry]));
            }
        }
    }
    Json(json!({"tools": by_server})).into_response()
}

async fn no_catalog() -> Response {
    Json(json!({"mcp_org_catalog": [], "count": 0})).into_response()
}
