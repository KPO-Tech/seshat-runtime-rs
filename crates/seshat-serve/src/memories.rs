//! The Memories page's routes (14.8c4c, records since 14.18b2): what memory holds, a memory written by hand, a
//! memory deleted, in the shapes of the page (`components/settings/MemoriesSettings.tsx`).
//!
//! A memory is a record of the person's own scope. The page's fields keep their names: `id` the record's id, `type`
//! its kind, `value` its content, `key` its key (empty for most), `source` where it came from; the record adds its
//! `category`, `scope`, `origin` (and `origin_source`), `status`, the `session` it came from, and its dates in
//! seconds. There is no importance (the page sends 0.5, read back as it is).

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_host::{Memory, MemoryCategory, MemoryChange, MemoryId, MemoryOrigin, MemoryScope, NewMemory};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/memories", get(list).post(create).delete(forget_all))
        .route("/memories/export", get(export))
        .route("/memories/pending", get(pending))
        .route("/memories/{id}", delete(forget).put(change))
        .route("/memories/{id}/retire", post(retire))
        .route("/memories/{id}/history", get(history))
        .route("/memories/{id}/resolve", post(resolve))
        .route("/sessions/{id}/memory-requests", get(requests))
}

/// A record as the page reads it.
fn memory_json(memory: &Memory) -> Value {
    let (origin, origin_source) = match &memory.origin {
        MemoryOrigin::Stated => ("stated", None),
        MemoryOrigin::Inferred => ("inferred", None),
        MemoryOrigin::Source(source) => ("source", Some(source.as_str())),
    };
    json!({
        "id": memory.id.0.to_string(),
        "type": memory.kind,
        "key": memory.key.as_deref().unwrap_or_default(),
        "value": memory.content,
        "category": memory.category.as_str(),
        "scope": {"kind": memory.scope.kind(), "id": memory.scope.id()},
        "origin": origin,
        "origin_source": origin_source,
        "status": memory.status.as_str(),
        "session": memory.session,
        "importance": 0.5,
        "source": origin,
        "created_at": memory.created_at / 1000,
        "updated_at": memory.updated_at / 1000,
    })
}

/// Every memory of the person, whatever its status, the newest first.
async fn list(State(app): State<Shared>) -> Response {
    match app.host.memories().await {
        Ok(all) => {
            let memories: Vec<Value> = all.iter().map(memory_json).collect();
            Json(json!({"count": memories.len(), "memories": memories})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// A memory written by hand: `{type, key, value}`, the page's name and text; with both, it reads `name: text`, as the
/// memories moved from the old store do. The person stated it, in their own scope, or in the project `project` names.
async fn create(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let text = |key: &str| body[key].as_str().unwrap_or("").trim().to_owned();
    let (name, value) = (text("key"), text("value"));
    let content = match (name.is_empty(), value.is_empty()) {
        (false, false) => format!("{name}: {value}"),
        (false, true) => name,
        (true, _) => value,
    };
    if content.is_empty() {
        return error(StatusCode::BAD_REQUEST, "a memory needs a name or a text");
    }
    let kind = Some(text("type"))
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| "fact".to_owned());
    let category = MemoryCategory::of_entity_kind(&kind);
    // A project the page names takes it (14.18g2); otherwise the host puts it in the person's own scope.
    let scope = match body["project"].as_str().map(str::trim).filter(|id| !id.is_empty()) {
        Some(project) => MemoryScope::Project(project.to_owned()),
        None => MemoryScope::User(String::new()),
    };
    let memory = NewMemory::new(scope, category, kind, content, MemoryOrigin::Stated);
    match app.host.keep_memory(memory).await {
        Ok(kept) => Json(memory_json(&kept)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn forget(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let Ok(number) = id.trim().parse::<u64>() else {
        return error(StatusCode::NOT_FOUND, format!("there is no memory `{id}`"));
    };
    match app.host.forget_memory(MemoryId(number)).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no memory `{id}`")),
        Err(failure) => core_error(&failure),
    }
}

/// The longest a request for a session's memory requests waits for its extraction.
const MAX_WAIT_MS: u64 = 60_000;

/// A memory written in place of another, or that would be: `{new, old}`, `old` null when it is gone.
fn change_json(change: &MemoryChange) -> Value {
    json!({
        "new": memory_json(&change.new),
        "old": change.old.as_ref().map(memory_json),
    })
}

/// Every memory to confirm (14.18d2a), the newest first, with the one it would replace.
async fn pending(State(app): State<Shared>) -> Response {
    match app.host.pending_memories().await {
        Ok(changes) => {
            let changes: Vec<Value> = changes.iter().map(change_json).collect();
            Json(json!({"count": changes.len(), "changes": changes})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// Settles a memory to confirm: `{"keep": "new"}` makes it replace the old one, `{"keep": "old"}` sets it aside.
async fn resolve(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    let keep_new = match body["keep"].as_str() {
        Some("new") => true,
        Some("old") => false,
        _ => return error(StatusCode::BAD_REQUEST, "`keep` is \"new\" or \"old\""),
    };
    let Ok(number) = id.trim().parse::<u64>() else {
        return error(StatusCode::NOT_FOUND, format!("there is no memory to confirm `{id}`"));
    };
    match app.host.resolve_memory(MemoryId(number), keep_new).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no memory to confirm `{id}`")),
        Err(failure) => core_error(&failure),
    }
}

/// `?wait_ms=` for a session's memory requests.
#[derive(serde::Deserialize)]
struct Wait {
    #[serde(default)]
    wait_ms: u64,
}

/// What the extraction after a session's last turn asks (`to_confirm`) or says (`replaced`), once it has ended or
/// `wait_ms` (at most a minute) has passed: the page asks once the turn is done, as the extraction runs after it.
async fn requests(State(app): State<Shared>, Path(id): Path<String>, Query(wait): Query<Wait>) -> Response {
    let session = SessionId::new(id);
    match app.host.sessions().meta(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    let wait = std::time::Duration::from_millis(wait.wait_ms.min(MAX_WAIT_MS));
    match app.host.memory_requests(&session, wait).await {
        Ok(requests) => Json(json!({
            "to_confirm": requests.to_confirm.iter().map(change_json).collect::<Vec<_>>(),
            "replaced": requests.replaced.iter().map(change_json).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// A memory id of the address, or the answer that there is none.
fn memory_id(id: &str) -> Result<MemoryId, Response> {
    id.trim()
        .parse::<u64>()
        .map(MemoryId)
        .map_err(|_| error(StatusCode::NOT_FOUND, format!("there is no memory `{id}`")))
}

/// What the person changes in a memory: `{"value"}`, the new words. The memory is kept as a new version, stated by
/// them, and the old one stays in its history (14.18e1).
async fn change(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    let id = match memory_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let value = body["value"].as_str().unwrap_or("").trim().to_owned();
    if value.is_empty() {
        return error(StatusCode::BAD_REQUEST, "a memory needs a text");
    }
    match app.host.edit_memory(id, &value).await {
        Ok(memory) => Json(memory_json(&memory)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// Sets an active memory aside: kept, never recalled.
async fn retire(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let number = match memory_id(&id) {
        Ok(number) => number,
        Err(response) => return response,
    };
    match app.host.retire_memory(number).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, format!("there is no active memory `{id}`")),
        Err(failure) => core_error(&failure),
    }
}

/// The versions of a memory, from the first to the newest.
async fn history(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let number = match memory_id(&id) {
        Ok(number) => number,
        Err(response) => return response,
    };
    match app.host.memory_history(number).await {
        Ok(versions) if versions.is_empty() => error(StatusCode::NOT_FOUND, format!("there is no memory `{id}`")),
        Ok(versions) => {
            let versions: Vec<Value> = versions.iter().map(memory_json).collect();
            Json(json!({"count": versions.len(), "memories": versions})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// `?format=json|md` for the export.
#[derive(serde::Deserialize)]
struct Format {
    #[serde(default)]
    format: String,
}

/// Every memory of the person, whatever its status: JSON in the page's shape (the default), or Markdown to read.
async fn export(State(app): State<Shared>, Query(format): Query<Format>) -> Response {
    if format.format == "md" {
        return match app.host.memories_markdown().await {
            Ok(text) => ([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], text).into_response(),
            Err(failure) => core_error(&failure),
        };
    }
    match app.host.memories().await {
        Ok(all) => {
            let memories: Vec<Value> = all.iter().map(memory_json).collect();
            Json(json!({"count": memories.len(), "memories": memories})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// What `DELETE /memories` must carry, so a stray call cannot empty memory.
const DELETE_ALL: &str = "delete all";

/// Deletes every memory of the person: `{"confirm": "delete all"}`; says how many there were.
async fn forget_all(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    if body["confirm"].as_str() != Some(DELETE_ALL) {
        return error(
            StatusCode::BAD_REQUEST,
            format!("deleting every memory needs {{\"confirm\": \"{DELETE_ALL}\"}}"),
        );
    }
    match app.host.forget_all_memories().await {
        Ok(deleted) => Json(json!({"deleted": deleted})).into_response(),
        Err(failure) => core_error(&failure),
    }
}
