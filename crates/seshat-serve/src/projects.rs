//! The projects routes (14.9h): the host's register of projects, which Studio's Projects page reads and changes
//! instead of keeping its own list in the page's browser storage; a project's checks and a session's last run of them
//! (14.20b), a session's review verdicts (14.20c), and following a project's changes (25.5).

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_host::{CancellationToken, Project, ProjectChange, ProjectRemoval};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/projects", get(list).post(add))
        .route("/projects/{id}", get(one).patch(change).delete(remove))
        .route("/projects/{id}/checks", get(project_checks))
        .route("/projects/{id}/follow", get(following).post(follow))
        .route("/sessions/{id}/checks", get(session_checks))
        .route("/sessions/{id}/reviews", get(session_reviews))
}

/// The review verdicts of a session (14.20c), the first first, each with the checks the host attached.
async fn session_reviews(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let session = seshat_agent_loop::session::SessionId::new(id);
    match app.host.sessions().meta(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.reviews(&session) {
        Ok(reviews) => Json(json!({"reviews": reviews, "count": reviews.len()})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// A project's checks (14.20b): those the person confirmed (`null` until they do) and those its files suggest.
async fn project_checks(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.projects().get(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "project not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.project_checks(&id) {
        Ok(checks) => Json(checks).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `GET /projects/{id}/follow`: whether the project's changes are followed, or can be.
async fn following(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let project = match app.host.projects().get(&id) {
        Ok(Some(project)) => project,
        Ok(None) => return error(StatusCode::NOT_FOUND, "project not found"),
        Err(failure) => return core_error(&failure),
    };
    match app.host.following(&project.path, &CancellationToken::new()).await {
        Ok(found) => Json(found).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `POST /projects/{id}/follow`: gives an empty project a repository; what the project then is.
async fn follow(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let project = match app.host.projects().get(&id) {
        Ok(Some(project)) => project,
        Ok(None) => return error(StatusCode::NOT_FOUND, "project not found"),
        Err(failure) => return core_error(&failure),
    };
    match app.host.follow(&project.path, &CancellationToken::new()).await {
        Ok(found) => Json(found).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// The last run of a session's checks, as the host saw it: `{"run": null}` when they never ran.
async fn session_checks(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let session = seshat_agent_loop::session::SessionId::new(id);
    match app.host.sessions().meta(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.session_checks(&session) {
        Ok(run) => {
            let passed = run.as_ref().map(seshat_host::ChecksRun::passed);
            Json(json!({"run": run, "passed": passed})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// What the sessions say of a project: how many are in it, and when the last one moved.
#[derive(Clone, Copy, Default)]
struct Activity {
    sessions: usize,
    last_active_at: Option<u64>,
}

async fn activity(app: &Shared) -> Result<HashMap<String, Activity>, Response> {
    let sessions = app.host.sessions().list(None).await.map_err(|e| core_error(&e))?;
    let mut by_project: HashMap<String, Activity> = HashMap::new();
    for info in sessions {
        if let Some(project) = info.meta.project {
            let entry = by_project.entry(project).or_default();
            entry.sessions += 1;
            entry.last_active_at = entry.last_active_at.max(Some(info.meta.updated_at));
        }
    }
    Ok(by_project)
}

fn project_json(project: &Project, activity: Activity) -> Value {
    json!({
        "id": project.id,
        "name": project.name,
        "path": project.path.to_string_lossy(),
        "description": project.description,
        "tags": project.tags,
        "color": project.color,
        "pinned": project.pinned,
        "archived": project.archived,
        "checks": project.checks,
        "session_count": activity.sessions,
        "last_active_at": activity.last_active_at,
    })
}

async fn list(State(app): State<Shared>) -> Response {
    let projects = match app.host.projects().list() {
        Ok(projects) => projects,
        Err(failure) => return core_error(&failure),
    };
    let activity = match activity(&app).await {
        Ok(activity) => activity,
        Err(response) => return response,
    };
    let list: Vec<Value> = projects
        .iter()
        .map(|p| project_json(p, activity.get(&p.id).copied().unwrap_or_default()))
        .collect();
    Json(json!({"projects": list, "count": list.len()})).into_response()
}

async fn answer(app: &Shared, project: &Project, status: StatusCode) -> Response {
    match activity(app).await {
        Ok(activity) => (
            status,
            Json(project_json(
                project,
                activity.get(&project.id).copied().unwrap_or_default(),
            )),
        )
            .into_response(),
        Err(response) => response,
    }
}

async fn one(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.projects().get(&id) {
        Ok(Some(project)) => answer(&app, &project, StatusCode::OK).await,
        Ok(None) => error(StatusCode::NOT_FOUND, "project not found"),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Debug, Deserialize)]
struct AddBody {
    path: String,
    #[serde(default)]
    name: String,
}

/// Registers a folder; the folder registered already is the same project (`200`), a new one is `201`.
async fn add(State(app): State<Shared>, Json(body): Json<AddBody>) -> Response {
    let projects = app.host.projects();
    let before = match projects.list() {
        Ok(list) => list.len(),
        Err(failure) => return core_error(&failure),
    };
    let folder = std::path::Path::new(body.path.trim());
    match projects.add(&body.name, folder) {
        Ok(project) => {
            // An empty folder is followed at once (25.5).
            app.host.follow_if_empty(&project.path, &CancellationToken::new()).await;
            let after = projects.list().map_or(before, |list| list.len());
            let status = if after > before {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            answer(&app, &project, status).await
        }
        Err(failure) => core_error(&failure),
    }
}

async fn change(State(app): State<Shared>, Path(id): Path<String>, Json(change): Json<ProjectChange>) -> Response {
    match app.host.projects().update(&id, change) {
        Ok(Some(project)) => answer(&app, &project, StatusCode::OK).await,
        Ok(None) => error(StatusCode::NOT_FOUND, "project not found"),
        Err(failure) => core_error(&failure),
    }
}

async fn remove(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.remove_project(&id).await {
        Ok(ProjectRemoval::Removed) => StatusCode::NO_CONTENT.into_response(),
        Ok(ProjectRemoval::InUse { sessions }) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": format!("{sessions} conversation(s) are in this project: archive it instead"),
                "sessions": sessions,
            })),
        )
            .into_response(),
        Ok(_) => error(StatusCode::NOT_FOUND, "project not found"),
        Err(failure) => core_error(&failure),
    }
}
