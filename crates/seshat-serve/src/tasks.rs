//! The long jobs' routes (14.10d1), in the shapes of the page's `lib/tasks.ts`: the list with the count of active ones,
//! one task, its cancel, and forgetting one that is over.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;

use crate::app::{Shared, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/tasks", get(list))
        .route("/tasks/{id}", get(one).delete(forget))
        .route("/tasks/{id}/cancel", post(cancel))
}

fn missing(id: &str) -> Response {
    error(StatusCode::NOT_FOUND, format!("there is no task `{id}`"))
}

async fn list(State(app): State<Shared>) -> Response {
    let tasks = app.host.background_tasks().list();
    let active = tasks.iter().filter(|task| task.status.is_active()).count();
    Json(json!({"tasks": tasks, "active": active})).into_response()
}

async fn one(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.background_tasks().get(&id) {
        Some(task) => Json(task).into_response(),
        None => missing(&id),
    }
}

/// Stops a task that waits or runs; one that is over is answered as it is.
async fn cancel(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.background_tasks().cancel(&id) {
        Some(task) => Json(task).into_response(),
        None => missing(&id),
    }
}

/// Forgets a task that is over; one still active must be cancelled first.
async fn forget(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let tasks = app.host.background_tasks();
    if tasks.forget(&id) {
        return StatusCode::NO_CONTENT.into_response();
    }
    match tasks.get(&id) {
        Some(_) => error(
            StatusCode::CONFLICT,
            format!("the task `{id}` is still running: cancel it first"),
        ),
        None => missing(&id),
    }
}
