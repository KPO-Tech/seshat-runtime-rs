//! Local models: this machine, Hugging Face search and variants, and the downloads (15.3b).

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_core_types::{Error, ErrorKind};
use seshat_host::VariantFit;

use crate::app::{Shared, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/local/machine", get(machine))
        .route("/local/settings", get(get_settings).put(put_settings))
        .route("/local/models/search", get(search))
        .route("/local/models/variants", get(variants))
        .route("/local/downloads", get(list_downloads).post(start_download))
        .route("/local/downloads/{id}", delete(cancel_download))
        .route("/local/downloads/{id}/import", post(import_download))
        .route("/local/imports", get(list_imports))
        .route(
            "/local/server",
            get(server_status).post(start_server).delete(stop_server),
        )
        .route("/local/server/restart", post(restart_server))
        .route("/local/models", get(list_models).delete(delete_model))
        .route("/local/ollama/pull", post(start_pull))
        .route("/local/ollama/pulls", get(list_pulls).delete(cancel_pull))
        .route("/local/ollama/models", delete(delete_ollama_model))
        .route("/local/ollama/models/info", get(ollama_model_info))
        .route("/titles", get(titles_status).put(put_titles))
        .route("/titles/test", post(test_title))
        .route(
            "/titles/models/{id}",
            post(download_title_model).delete(delete_title_model),
        )
        .route("/local/install/plan", get(install_plan))
        .route(
            "/local/install",
            get(install_status).post(start_install).delete(cancel_install),
        )
}

/// A failure of the Hub or of the disk, as the page can show it. A refused token is a 403, not a 401: the page must not
/// take it for the end of its own session.
fn failure(error_: &Error) -> Response {
    let status = match error_.kind() {
        ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
        ErrorKind::Auth | ErrorKind::Denied => StatusCode::FORBIDDEN,
        ErrorKind::Unavailable => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error(status, error_.message())
}

async fn machine(State(app): State<Shared>) -> Json<Value> {
    let gpus = app.host.gpus().await;
    Json(json!({"machine": app.host.machine(), "gpus": gpus}))
}

async fn get_settings(State(app): State<Shared>) -> Json<Value> {
    Json(json!({
        "models_dir": app.host.models_dir().to_string_lossy(),
        "llama_server_path": app.host.llama_server_path(),
        "llama_autostart": app.host.llama_autostart(),
    }))
}

#[derive(Deserialize)]
struct SettingsBody {
    models_dir: Option<String>,
    /// Where `llama-server` is, when it is not on the PATH.
    llama_server_path: Option<String>,
    /// Whether llama-server starts with the host.
    llama_autostart: Option<bool>,
    /// A Hugging Face access token; never given back.
    hub_token: Option<String>,
}

async fn put_settings(State(app): State<Shared>, Json(body): Json<SettingsBody>) -> Response {
    if let Some(dir) = body.models_dir
        && let Err(e) = app.host.set_models_dir(&dir)
    {
        return failure(&e);
    }
    if let Some(enabled) = body.llama_autostart
        && let Err(e) = app.host.set_llama_autostart(enabled)
    {
        return failure(&e);
    }
    if let Some(path) = body.llama_server_path
        && let Err(e) = app.host.set_llama_server_path(&path)
    {
        return failure(&e);
    }
    if let Some(token) = body.hub_token
        && let Err(e) = app.host.set_hub_token(&token)
    {
        return failure(&e);
    }
    get_settings(State(app)).await.into_response()
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

async fn search(State(app): State<Shared>, Query(query): Query<SearchQuery>) -> Response {
    if query.q.trim().is_empty() {
        return error(StatusCode::BAD_REQUEST, "q is required");
    }
    match app
        .host
        .search_models(&query.q, query.limit.unwrap_or(20).clamp(1, 50))
        .await
    {
        Ok(repos) => {
            let repos: Vec<Value> = repos
                .iter()
                .map(|r| json!({"id": r.id, "downloads": r.downloads, "likes": r.likes, "gated": r.gated}))
                .collect();
            Json(json!({"count": repos.len(), "repos": repos})).into_response()
        }
        Err(e) => failure(&e),
    }
}

#[derive(Deserialize)]
struct VariantsQuery {
    #[serde(default)]
    repo: String,
}

fn variant_json(entry: &VariantFit) -> Value {
    let v = &entry.variant;
    json!({
        "quantisation": v.quantisation,
        "projector": v.projector,
        "size": v.size(),
        "parts": v.files.len(),
        "file": v.entry_file().map(|f| f.path.clone()),
        "fit": entry.fit.as_str(),
        "gpu_fit": entry.gpu_fit.map(fit_name),
    })
}

async fn variants(State(app): State<Shared>, Query(query): Query<VariantsQuery>) -> Response {
    if query.repo.trim().is_empty() {
        return error(StatusCode::BAD_REQUEST, "repo is required");
    }
    match app.host.model_variants(query.repo.trim()).await {
        Ok(found) => {
            let variants: Vec<Value> = found.iter().map(variant_json).collect();
            let gpus = app.host.gpus().await;
            Json(json!({
                "repo": query.repo.trim(), "variants": variants,
                "machine": app.host.machine(), "gpus": gpus,
            }))
            .into_response()
        }
        Err(e) => failure(&e),
    }
}

async fn list_downloads(State(app): State<Shared>) -> Json<Value> {
    let downloads = app.host.downloads();
    Json(json!({"count": downloads.len(), "downloads": downloads}))
}

#[derive(Deserialize)]
struct StartBody {
    #[serde(default)]
    repo: String,
    #[serde(default)]
    quantisation: String,
    #[serde(default)]
    projector: bool,
}

async fn start_download(State(app): State<Shared>, Json(body): Json<StartBody>) -> Response {
    match app
        .host
        .start_model_download(body.repo.trim(), &body.quantisation, body.projector)
        .await
    {
        Ok(info) => (StatusCode::ACCEPTED, Json(json!(info))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn cancel_download(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if app.host.cancel_download(&id) {
        Json(json!({"cancelled": id})).into_response()
    } else {
        error(StatusCode::NOT_FOUND, "no download is running with this id")
    }
}

fn fit_name(fit: seshat_host::Fit) -> &'static str {
    fit.as_str()
}

async fn import_download(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.import_into_ollama(&id) {
        Ok(info) => (StatusCode::ACCEPTED, Json(json!(info))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn list_imports(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"imports": app.host.imports()}))
}

async fn server_status(State(app): State<Shared>) -> Json<Value> {
    Json(json!(app.host.llama_server_status().await))
}

#[derive(Deserialize)]
struct ServerBody {
    /// The id of a finished download.
    download_id: Option<String>,
    /// The file name of a model in the models folder (what the llama.cpp card lists).
    model: Option<String>,
    port: Option<u16>,
    context: Option<u32>,
}

async fn start_server(State(app): State<Shared>, Json(body): Json<ServerBody>) -> Response {
    let path = if let Some(name) = &body.model {
        app.host
            .llama_models()
            .into_iter()
            .find(|m| &m.name == name)
            .map(|m| m.path)
    } else {
        app.host
            .downloads()
            .into_iter()
            .find(|d| Some(&d.id) == body.download_id.as_ref() && d.state == seshat_host::DownloadState::Done)
            .and_then(|d| d.path)
    };
    let Some(path) = path else {
        return error(StatusCode::BAD_REQUEST, "the model is not there or not finished");
    };
    match app.host.start_llama_server(&path, body.port, body.context).await {
        Ok(status) => (StatusCode::ACCEPTED, Json(json!(status))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn stop_server(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"stopped": app.host.stop_llama_server()}))
}

async fn install_plan(State(app): State<Shared>) -> Response {
    match app.host.llama_install_plan().await {
        Ok(plan) => Json(json!(plan)).into_response(),
        Err(e) => failure(&e),
    }
}

async fn install_status(State(app): State<Shared>) -> Json<Value> {
    Json(json!(app.host.llama_install_status()))
}

#[derive(Deserialize)]
struct InstallBody {
    choice: String,
}

async fn start_install(State(app): State<Shared>, Json(body): Json<InstallBody>) -> Response {
    match app.host.install_llama_cpp(&body.choice).await {
        Ok(status) => (StatusCode::ACCEPTED, Json(json!(status))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn cancel_install(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"cancelled": app.host.cancel_llama_install()}))
}

async fn restart_server(State(app): State<Shared>) -> Response {
    match app.host.restart_llama_server().await {
        Ok(status) => (StatusCode::ACCEPTED, Json(json!(status))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn titles_status(State(app): State<Shared>) -> Json<Value> {
    Json(json!(app.host.titles_status().await))
}

#[derive(Deserialize)]
struct TitlesBody {
    enabled: Option<bool>,
    model: Option<String>,
}

async fn put_titles(State(app): State<Shared>, Json(body): Json<TitlesBody>) -> Response {
    match app.host.set_titles(body.enabled, body.model.as_deref()).await {
        Ok(()) => Json(json!(app.host.titles_status().await)).into_response(),
        Err(e) => failure(&e),
    }
}

async fn download_title_model(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.download_title_model(&id).await {
        Ok(info) => (StatusCode::ACCEPTED, Json(json!(info))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn delete_title_model(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.delete_title_model(&id).await {
        Ok(deleted) => Json(json!({"deleted": deleted})).into_response(),
        Err(e) => failure(&e),
    }
}

#[derive(Deserialize)]
struct TestBody {
    text: String,
}

/// Names a sample text with the chosen model, to try it.
async fn test_title(State(app): State<Shared>, Json(body): Json<TestBody>) -> Response {
    match app.host.try_title(&body.text).await {
        Ok(title) => Json(json!({"title": title})).into_response(),
        Err(e) => failure(&e),
    }
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

#[derive(Deserialize)]
struct NameQuery {
    name: String,
}

async fn start_pull(State(app): State<Shared>, Json(body): Json<NameBody>) -> Response {
    match app.host.start_ollama_pull(&body.name) {
        Ok(info) => (StatusCode::ACCEPTED, Json(json!(info))).into_response(),
        Err(e) => failure(&e),
    }
}

async fn list_pulls(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"pulls": app.host.ollama_pulls()}))
}

async fn cancel_pull(State(app): State<Shared>, Query(query): Query<NameQuery>) -> Json<Value> {
    Json(json!({"cancelled": app.host.cancel_ollama_pull(&query.name)}))
}

async fn delete_ollama_model(State(app): State<Shared>, Query(query): Query<NameQuery>) -> Response {
    match app.host.delete_ollama_model(&query.name).await {
        Ok(()) => Json(json!({"deleted": true})).into_response(),
        Err(e) => failure(&e),
    }
}

/// What Ollama says about one of its models, in the shape the page lists models in.
async fn ollama_model_info(State(app): State<Shared>, Query(query): Query<NameQuery>) -> Response {
    match app.host.describe_ollama_model(&query.name).await {
        Ok(m) => Json(json!({
            "name": m.name, "family": m.family, "architecture": m.architecture, "parameters": m.parameters,
            "quantisation": m.quantisation, "size": m.size, "context_max": m.context_max,
            "embedding_size": m.embedding_size,
            "capabilities": m.capabilities.iter().map(|c| format!("{c:?}").to_lowercase()).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(e) => failure(&e),
    }
}

/// Every model on this machine, from every engine.
async fn list_models(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"models": app.host.local_models().await}))
}

#[derive(Deserialize)]
struct DeleteQuery {
    /// A file of the models folder, as the list gives it.
    file: Option<String>,
    /// A model of Ollama.
    ollama: Option<String>,
}

async fn delete_model(State(app): State<Shared>, Query(query): Query<DeleteQuery>) -> Response {
    match app
        .host
        .delete_local_model(query.file.as_deref(), query.ollama.as_deref())
        .await
    {
        Ok(()) => Json(json!({"deleted": true})).into_response(),
        Err(e) => failure(&e),
    }
}
