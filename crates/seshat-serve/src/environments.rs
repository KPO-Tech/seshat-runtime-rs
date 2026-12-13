//! The environments' routes (31.E9): what the page's card shows (each session's place, its state, how long it has been idle)
//! and what it can do (stop one, reset one, list what a crash left behind). All of it is the manager's own; a route only
//! words it.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde_json::json;

use crate::app::{Shared, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/environments", get(list))
        .route("/environments/leftovers", get(leftovers))
        .route("/environments/{session}/stop", post(stop))
        .route("/environments/{session}", delete(reset))
}

async fn list(State(app): State<Shared>) -> Response {
    let environments: Vec<_> = app
        .host
        .environments()
        .records()
        .iter()
        .map(|record| {
            json!({
                "id": record.id,
                "backend": record.backend.to_string(),
                "session": record.session,
                "state": record.state.to_string(),
                "idle_secs": record.idle.as_secs(),
            })
        })
        .collect();
    Json(json!({"count": environments.len(), "environments": environments})).into_response()
}

/// What the places hold that no environment accounts for. Nothing is removed by asking.
async fn leftovers(State(app): State<Shared>) -> Response {
    match app.host.environments().leftovers().await {
        Ok(found) => {
            let found: Vec<_> = found
                .iter()
                .map(|(backend, id)| json!({"backend": backend.to_string(), "id": id}))
                .collect();
            Json(json!({"count": found.len(), "leftovers": found})).into_response()
        }
        Err(failure) => error(StatusCode::BAD_GATEWAY, failure.to_string()),
    }
}

/// Stops the session's environment: what it holds stays, and its next turn starts it again.
async fn stop(State(app): State<Shared>, Path(session): Path<String>) -> Response {
    match app.host.environments().stop(&session).await {
        Ok(true) => Json(json!({"stopped": true})).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "that session has no running environment"),
        Err(failure) => error(StatusCode::BAD_GATEWAY, failure.to_string()),
    }
}

/// Resets: the environment is deleted with what it holds, and its next turn makes a new one.
async fn reset(State(app): State<Shared>, Path(session): Path<String>) -> Response {
    if app.host.environments().release(&session).await {
        Json(json!({"reset": true})).into_response()
    } else {
        error(StatusCode::NOT_FOUND, "that session has no environment")
    }
}
