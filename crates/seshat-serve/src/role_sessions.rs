//! The routes of a role's session (29.2): the roles that work for a conversation, each as the card of a session of its own,
//! and the call that gives a role its session there (the one it has, else a new one). The session is then read like any other,
//! with `GET /sessions/{id}`.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;
use seshat_agent_loop::session::SessionId;

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/sessions/{id}/roles", get(list))
        .route("/sessions/{id}/roles/{team}/{role}", post(start))
}

async fn list(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let parent = SessionId::new(id);
    match app.host.sessions().meta(&parent).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.role_sessions(&parent).await {
        Ok(cards) => {
            let roles: Vec<_> = cards
                .iter()
                .map(|card| {
                    json!({
                        "session_id": card.session.id.as_str(),
                        "team": card.team,
                        "role": card.role,
                        "name": card.session.task,
                        "created_at": card.session.created_at,
                        "updated_at": card.session.updated_at,
                        "message_count": card.session.message_count,
                    })
                })
                .collect();
            Json(json!({"count": roles.len(), "roles": roles})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// Gives the role its session under the conversation, or finds the one it has.
async fn start(State(app): State<Shared>, Path((id, team, role)): Path<(String, String, String)>) -> Response {
    let parent = SessionId::new(id);
    match app.host.sessions().meta(&parent).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.role_session(&parent, &team, &role).await {
        Ok(session) => Json(json!({"session_id": session.as_str(), "team": team, "role": role})).into_response(),
        Err(failure) => core_error(&failure),
    }
}
