//! The sandbox route (14.8c4a): where commands run, in the shape of the Environment page
//! (`components/config/environment/sandboxApi.ts`): `local` on the machine, `project` in the sandbox. And what the
//! sandbox can do in a project's folder, with the repair of one whose rights are another account's (23.1).

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use std::path::PathBuf;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use seshat_host::{FolderRepair, SandboxFolder, SandboxSettings};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/settings/sandbox", get(get_sandbox).put(put_sandbox))
        .route("/settings/allowed-places", get(list_allowed).delete(forget_allowed))
        .route("/projects/{id}/sandbox", get(get_folder))
        .route("/projects/{id}/sandbox/prepare", post(prepare_folder))
        .route("/projects/{id}/sandbox/repair", post(repair_folder).delete(undo_repair))
}

/// The places the person allowed for good ("Always for this folder", 27.3), as they are shown: `path` and `write`.
async fn list_allowed(State(app): State<Shared>) -> Response {
    let places: Vec<Value> = app
        .host
        .always_places()
        .into_iter()
        .map(|place| {
            let text = place.path.display().to_string();
            let path = text.strip_prefix("\\\\?\\").map_or(text.clone(), str::to_owned);
            json!({"path": path, "write": place.write})
        })
        .collect();
    Json(json!({"places": places})).into_response()
}

/// Takes a place back: `DELETE /settings/allowed-places?path=...`. `404` when it is not on the list.
async fn forget_allowed(
    State(app): State<Shared>,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let Some(path) = query.get("path") else {
        return error(StatusCode::BAD_REQUEST, "the query needs a path");
    };
    match app.host.forget_always_place(path) {
        Ok(true) => Json(json!({"forgotten": true})).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "that place is not on the list"),
        Err(failure) => core_error(&failure),
    }
}

/// A project's folder as the page reads it: `off` when commands do not run in a sandbox.
fn folder_json(folder: Option<SandboxFolder>) -> Response {
    match folder {
        Some(folder) => Json(folder).into_response(),
        None => Json(json!({"state": "off", "reason": "", "repaired": false, "preparing": false})).into_response(),
    }
}

/// The answer for a project the host does not know, before the sandbox is asked anything.
fn unknown_project(app: &Shared, id: &str) -> Option<Response> {
    match app.host.projects().get(id) {
        Ok(Some(_)) => None,
        Ok(None) => Some(error(StatusCode::NOT_FOUND, "project not found")),
        Err(failure) => Some(core_error(&failure)),
    }
}

async fn get_folder(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if let Some(missing) = unknown_project(&app, &id) {
        return missing;
    }
    match app.host.sandbox_folder(&id).await {
        Ok(folder) => folder_json(folder),
        Err(failure) => core_error(&failure),
    }
}

/// Starts preparing the folder, so that its commands do not wait: the answer comes at once, `preparing` while it
/// goes on (23.2).
async fn prepare_folder(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if let Some(missing) = unknown_project(&app, &id) {
        return missing;
    }
    match app.host.sandbox_prepare_project(&id).await {
        Ok(folder) => folder_json(folder),
        Err(failure) => core_error(&failure),
    }
}

/// Repairs the folder: the answer comes once the person has answered Windows' administrator prompt. A refusal is
/// `409` with `"kind": "declined"`, and nothing changed.
async fn repair_folder(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if let Some(missing) = unknown_project(&app, &id) {
        return missing;
    }
    match app.host.sandbox_repair(&id).await {
        Ok(FolderRepair::Repaired(folder)) => folder_json(Some(folder)),
        Ok(FolderRepair::Declined) => (
            StatusCode::CONFLICT,
            Json(json!({"error": "the administrator prompt was refused: nothing changed", "kind": "declined"})),
        )
            .into_response(),
        // The host adds outcomes only with the routes that name them.
        Ok(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "an outcome this version does not know",
        ),
        Err(failure) => core_error(&failure),
    }
}

/// Takes a repair back, then answers the folder as it is.
async fn undo_repair(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if let Some(missing) = unknown_project(&app, &id) {
        return missing;
    }
    if let Err(failure) = app.host.sandbox_unrepair(&id).await {
        return core_error(&failure);
    }
    match app.host.sandbox_folder(&id).await {
        Ok(folder) => folder_json(folder),
        Err(failure) => core_error(&failure),
    }
}

/// The settings as the page reads them.
fn sandbox_json(app: &Shared, settings: &SandboxSettings) -> Value {
    let supported = seshat_host::sandbox_supported();
    let available = supported && settings.program.as_ref().is_some_and(|program| program.is_file());
    let mut answer = json!({
        "mode": if settings.enabled { "project" } else { "local" },
        "project_available": available,
        "direct_confined": app.host.sandbox_running(),
        "deny_read": settings.deny_read.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        "marked": app.host.sandbox_marked().iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
    });
    if !supported {
        answer["project_unavailable_reason"] = json!("the sandbox is not available on this platform yet");
    } else if !available {
        answer["project_unavailable_reason"] = json!(match &settings.program {
            Some(program) => format!("the sandbox program {} is not there", program.display()),
            None => "no sandbox program is set on this machine".to_owned(),
        });
    }
    answer
}

async fn get_sandbox(State(app): State<Shared>) -> Response {
    match app.host.sandbox_settings() {
        Ok(settings) => Json(sandbox_json(&app, &settings)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// Changes the `mode` and the folders kept unreadable (`deny_read`); a change of mode is applied at once, and one that
/// cannot start leaves the settings as they were, with the reason.
async fn put_sandbox(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let before = match app.host.sandbox_settings() {
        Ok(settings) => settings,
        Err(failure) => return core_error(&failure),
    };
    let mut settings = before.clone();
    if let Some(mode) = body.get("mode") {
        settings.enabled = match mode.as_str() {
            Some("project") => true,
            Some("local") => false,
            _ => return error(StatusCode::BAD_REQUEST, "`mode` is `local` or `project`"),
        };
        // The person chose: an app no longer turns it on by itself.
        settings.decided = true;
    }
    if let Some(paths) = body.get("deny_read") {
        let Some(paths) = paths.as_array() else {
            return error(StatusCode::BAD_REQUEST, "`deny_read` is a list of folders");
        };
        settings.deny_read = paths
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect();
        settings.deny_read_set = true;
    }
    // A `project` mode asks for the sandbox: the host refuses it where there is no backend, with the reason.
    if let Err(failure) = app.host.set_sandbox_settings(&settings) {
        return core_error(&failure);
    }
    // The folders' refusals are written before a sandbox uses them, and taken back when they leave the list or the
    // sandbox is turned off; one that cannot be written leaves the settings as they were, with the reason.
    if let Err(failure) = app.host.sandbox_protect(&before, &settings).await {
        let _ = app.host.set_sandbox_settings(&before);
        return error(StatusCode::BAD_REQUEST, failure.message().to_owned());
    }
    // A sandbox reads its list when it starts: a running one starts again with the new list.
    let restart = settings.enabled != before.enabled || (settings.enabled && settings.deny_read != before.deny_read);
    if restart && let Err(failure) = app.host.sandbox_apply().await {
        // Turns would be refused until it starts: the page is told why, and the settings go back.
        let _ = app.host.set_sandbox_settings(&before);
        let _ = app.host.sandbox_apply().await;
        return error(
            StatusCode::BAD_REQUEST,
            format!("the sandbox could not start: {}", failure.message()),
        );
    }
    Json(sandbox_json(&app, &settings)).into_response()
}
