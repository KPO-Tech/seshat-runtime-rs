//! Attached files and plans: the routes of the chat's side panels.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_host::FileRecord;
use seshat_tools_work::plan::{Plan, PlanStatus};

use crate::app::{App, Shared, core_error, error};

/// The largest upload.
pub(crate) const MAX_UPLOAD_BYTES: usize = 100 * 1024 * 1024;

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route(
            "/sessions/{id}/files",
            post(upload).get(list).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
        .route("/files/{id}", get(metadata).delete(remove))
        .route("/files/{id}/content", get(content))
        .route("/files/{id}/markdown", get(markdown))
        .route("/plans/{id}", get(get_plan).patch(patch_plan))
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// The content type a file name suggests; `application/octet-stream` when nothing does.
pub(crate) fn content_type(name: &str) -> &'static str {
    match extension(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "json" => "application/json",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// `images`, `documents` or `other`: what the composer groups attachments by.
fn category(name: &str) -> &'static str {
    match extension(name).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => "images",
        "pdf" | "txt" | "md" | "csv" | "json" | "html" | "htm" | "docx" | "xlsx" | "pptx" | "doc" | "xls" | "ppt"
        | "rtf" | "odt" | "ods" | "odp" => "documents",
        _ => "other",
    }
}

fn file_json(app: &App, record: &FileRecord, declared: Option<&str>) -> Value {
    let path = app
        .host
        .files()
        .content_path(&record.id)
        .ok()
        .flatten()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    json!({
        "id": record.id,
        "session_id": record.session,
        "filename": record.name,
        "content_type": declared.unwrap_or_else(|| content_type(&record.name)),
        "size": record.size,
        "category": category(&record.name),
        "local_path": path,
        "created_at": record.created_at,
    })
}

async fn upload(State(app): State<Shared>, Path(id): Path<String>, mut form: Multipart) -> Response {
    let session = SessionId::new(id);
    match app.host.sessions().meta(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    loop {
        let field = match form.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => return error(StatusCode::BAD_REQUEST, "the form has no `file` part"),
            Err(failure) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    format!("the upload could not be read: {failure}"),
                );
            }
        };
        if field.name() != Some("file") {
            continue;
        }
        let name = field.file_name().unwrap_or("file").to_owned();
        let declared = field.content_type().map(str::to_owned);
        let bytes = match field.bytes().await {
            Ok(bytes) => bytes,
            Err(failure) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    format!("the upload could not be read: {failure}"),
                );
            }
        };
        return match app.host.files().add(&session, &name, &bytes) {
            Ok(record) => (StatusCode::CREATED, Json(file_json(&app, &record, declared.as_deref()))).into_response(),
            Err(failure) => core_error(&failure),
        };
    }
}

async fn list(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.files().list(&SessionId::new(id)) {
        Ok(records) => {
            let files: Vec<Value> = records.iter().map(|r| file_json(&app, r, None)).collect();
            Json(json!({"count": files.len(), "files": files})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

async fn metadata(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.files().get(&id) {
        Ok(Some(record)) => Json(file_json(&app, &record, None)).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "file not found"),
        Err(failure) => core_error(&failure),
    }
}

async fn content(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let record = match app.host.files().get(&id) {
        Ok(Some(record)) => record,
        Ok(None) => return error(StatusCode::NOT_FOUND, "file not found"),
        Err(failure) => return core_error(&failure),
    };
    match app.host.files().read(&id) {
        Ok(Some(bytes)) => {
            let mut response = bytes.into_response();
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(content_type(&record.name)));
            if let Ok(value) = HeaderValue::from_str(&format!("inline; filename=\"{}\"", record.name.replace('"', "")))
            {
                response.headers_mut().insert(CONTENT_DISPOSITION, value);
            }
            response
        }
        Ok(None) => error(StatusCode::NOT_FOUND, "file not found"),
        Err(failure) => core_error(&failure),
    }
}

/// An attached file with no panel of its own, read as Markdown (an HTML page, TeX).
async fn markdown(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let record = match app.host.files().get(&id) {
        Ok(Some(record)) => record,
        Ok(None) => return error(StatusCode::NOT_FOUND, "file not found"),
        Err(failure) => return core_error(&failure),
    };
    let bytes = match app.host.files().read(&id) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return error(StatusCode::NOT_FOUND, "file not found"),
        Err(failure) => return core_error(&failure),
    };
    match seshat_host::file_markdown(&record.name, &bytes) {
        Some(text) => {
            let mut response = text.into_response();
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/markdown; charset=utf-8"));
            response
        }
        None => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "`{}` cannot be read as text here: sound needs speech-to-text, which the host does not have yet",
                record.name
            ),
        ),
    }
}

async fn remove(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.files().delete(&id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "file not found"),
        Err(failure) => core_error(&failure),
    }
}

// ---- plans ----

fn status_word(status: PlanStatus) -> &'static str {
    match status {
        PlanStatus::Approved => "validated",
        PlanStatus::ChangesRequested => "rejected",
        PlanStatus::Pending => "pending",
    }
}

fn plan_json(session: &str, plan: &Plan, versions: &[Plan]) -> Value {
    let versions: Vec<Value> = versions
        .iter()
        .map(|version| {
            json!({
                "version": version.version,
                "content": version.content,
                "status": status_word(version.status),
            })
        })
        .collect();
    json!({
        "versions": versions,
        "id": plan.id,
        "session_id": session,
        "slug": plan.slug,
        "filename": plan.filename,
        "content": plan.content,
        "status": status_word(plan.status),
        "version": plan.version,
        "created_at": 0,
        "updated_at": 0,
    })
}

/// The versions of the plan of `session` (14.20a), the first first; none when they cannot be read.
fn versions(app: &App, session: &str) -> Vec<Plan> {
    app.host.plan_versions(&SessionId::new(session)).unwrap_or_default()
}

/// The session a plan was submitted in, and the plan.
fn find(app: &App, id: &str) -> Result<(String, Plan), Response> {
    let Some(session) = app.plan_session(id) else {
        return Err(error(StatusCode::NOT_FOUND, "plan not found"));
    };
    match app.host.plan(&SessionId::new(&session)) {
        Ok(Some(plan)) if plan.id == id => Ok((session, plan)),
        Ok(_) => Err(error(StatusCode::NOT_FOUND, "plan not found")),
        Err(failure) => Err(core_error(&failure)),
    }
}

async fn get_plan(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match find(&app, &id) {
        Ok((session, plan)) => Json(plan_json(&session, &plan, &versions(&app, &session))).into_response(),
        Err(response) => response,
    }
}

#[derive(Debug, Default, Deserialize)]
struct PlanPatch {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

async fn patch_plan(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<PlanPatch>) -> Response {
    let (session, _) = match find(&app, &id) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let at = SessionId::new(&session);
    // An edit first, so that a decision sent with it is about what the person wrote.
    if let Some(content) = &body.content
        && let Err(failure) = app.host.edit_plan(&at, content)
    {
        return core_error(&failure);
    }
    let decided = match body.status.as_deref() {
        Some("validated") => app.host.approve_plan(&at, true),
        Some("rejected") => app.host.request_plan_changes(&at),
        Some("pending") | None => app.host.plan(&at),
        Some(other) => return error(StatusCode::BAD_REQUEST, format!("unknown plan status `{other}`")),
    };
    match decided {
        Ok(Some(plan)) => Json(plan_json(&session, &plan, &versions(&app, &session))).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "plan not found"),
        Err(failure) => core_error(&failure),
    }
}
