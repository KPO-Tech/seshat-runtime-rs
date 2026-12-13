//! The scheduled jobs' routes (18.9): the list with each job's last runs, and pause, resume, run now and delete. Making and
//! changing a job is the agent's (`schedule_job`, `update_job`); the person looks at the jobs and stops or runs one.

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
        .route("/automation/jobs", get(list))
        .route("/automation/jobs/{id}", get(one).delete(delete))
        .route("/automation/jobs/{id}/pause", post(pause))
        .route("/automation/jobs/{id}/resume", post(resume))
        .route("/automation/jobs/{id}/run", post(run))
}

fn refused(message: String) -> Response {
    let status = if message.contains("does not exist") {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::CONFLICT
    };
    error(status, message)
}

async fn list(State(app): State<Shared>) -> Response {
    let jobs = app.host.automation();
    let rows: Vec<_> = jobs
        .jobs()
        .into_iter()
        .map(|job| {
            let runs = jobs.runs(&job.id);
            json!({"job": job, "runs": runs})
        })
        .collect();
    Json(json!({"jobs": rows})).into_response()
}

async fn one(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let jobs = app.host.automation();
    match jobs.job(&id) {
        Some(job) => Json(json!({"job": job, "runs": jobs.runs(&id)})).into_response(),
        None => refused(format!("job `{id}` does not exist")),
    }
}

async fn pause(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    app.host
        .automation()
        .pause(&id)
        .map_or_else(refused, |job| Json(job).into_response())
}

async fn resume(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    app.host
        .automation()
        .resume(&id)
        .map_or_else(refused, |job| Json(job).into_response())
}

async fn run(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    app.host
        .automation()
        .run_now(&id)
        .map_or_else(refused, |job| (StatusCode::ACCEPTED, Json(job)).into_response())
}

async fn delete(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    app.host
        .automation()
        .delete(&id)
        .map_or_else(refused, |_| StatusCode::NO_CONTENT.into_response())
}
