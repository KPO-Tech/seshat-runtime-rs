//! The routes of a team's playbooks (29.6a): the person keeps them, starts a run, reads where it stands, answers a gate, and stops it.
//! The run goes on in the host; a gate (or a step that may have run twice) waits here for the person's word.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::session::SessionId;
use seshat_host::{Playbook, PlaybookAnswer, TurnRequest, WakeTemplate};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/teams/{team}/playbooks", get(list).put(keep))
        .route("/teams/{team}/playbooks/{id}", delete(remove))
        .route("/teams/{team}/playbooks/{id}/runs", post(start))
        .route("/teams/{team}/playbook-runs", get(runs))
        .route("/playbook-runs/{id}", get(one))
        .route("/playbook-runs/{id}/answer", post(answer))
        .route("/playbook-runs/{id}/stop", post(stop))
}

/// How a role's step is made: the host's default model serves a role that names none, as for a woken role.
fn template() -> WakeTemplate {
    Arc::new(TurnRequest::new)
}

async fn list(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    match app.host.playbooks_of(&team) {
        Ok(all) => Json(json!({"count": all.len(), "playbooks": all})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `PUT /teams/{team}/playbooks`: keeps a playbook (a new one, or the same id again).
async fn keep(State(app): State<Shared>, Path(team): Path<String>, Json(playbook): Json<Playbook>) -> Response {
    match app.host.playbook_put(&team, &playbook) {
        Ok(()) => Json(json!({"id": playbook.id})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `DELETE /teams/{team}/playbooks/{id}`: deletes a playbook; its runs stay.
async fn remove(State(app): State<Shared>, Path((team, id)): Path<(String, String)>) -> Response {
    match app.host.playbook_remove(&team, &id) {
        Ok(true) => Json(json!({"removed": id})).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "playbook not found"),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct Start {
    /// The conversation the roles' sessions hang from.
    origin: String,
    request: String,
}

async fn start(
    State(app): State<Shared>,
    Path((team, id)): Path<(String, String)>,
    Json(body): Json<Start>,
) -> Response {
    let origin = SessionId::new(body.origin);
    match app.host.sessions().meta(&origin).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match Arc::clone(&app.host)
        .start_playbook(template(), &origin, &team, &id, &body.request)
        .await
    {
        Ok(run) => Json(run).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn runs(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    match app.host.playbook_runs(&team) {
        Ok(all) => Json(json!({"count": all.len(), "runs": all})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn one(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.playbook_run(&id) {
        Ok(Some(run)) => Json(run).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "run not found"),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct Answer {
    /// `approve` or `reject` for a gate; `redo` or `skip` for a step that may already have run.
    answer: String,
    /// Why, with `reject`.
    #[serde(default)]
    feedback: String,
}

async fn answer(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<Answer>) -> Response {
    let given = match body.answer.as_str() {
        "approve" => PlaybookAnswer::Approve,
        "reject" => PlaybookAnswer::Reject(body.feedback),
        "redo" => PlaybookAnswer::Redo,
        "skip" => PlaybookAnswer::Skip,
        other => {
            return error(
                StatusCode::BAD_REQUEST,
                format!("`{other}` is not an answer: approve, reject, redo or skip"),
            );
        }
    };
    match Arc::clone(&app.host).answer_playbook(template(), &id, &given) {
        Ok(run) => Json(run).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn stop(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.stop_playbook(&id) {
        Ok(run) => Json(run).into_response(),
        Err(failure) => core_error(&failure),
    }
}
