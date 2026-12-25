//! The analytics routes (phase 32): a page reads the full result of an analysis, which the agent never receives.
//!
//! The engine keeps results in a folder of the host that the agent's file tools and commands cannot read
//! (`Host::analytics_dir`); this route is the one way a page gets them, behind the token.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value};
use seshat_model_api::CancellationToken;

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/analytics/results/{project}/{result}", get(result))
        .route("/analytics/dashboard/{project}", post(dashboard))
}

/// `GET /analytics/results/<project>/<result>`: the stored result as JSON, as the engine wrote it.
async fn result(State(app): State<Shared>, Path((project, result)): Path<(String, String)>) -> Response {
    let host = app.host.clone();
    let found = tokio::task::spawn_blocking(move || host.analytics_result(&project, &result)).await;
    match found {
        Ok(Ok(Some(text))) => {
            let mut response = text.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            // A result holds the person's data: nothing may keep a copy.
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Ok(Ok(None)) => error(StatusCode::NOT_FOUND, "there is no such result"),
        Ok(Err(failure)) => core_error(&failure),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "the result could not be read"),
    }
}

/// `POST /analytics/dashboard/<project>`: the person's hand on the dashboard (`{"action": "read" | "change" | "arrange" |
/// "recompute", ...}`); the answer is the engine's layout, never a value of the data.
async fn dashboard(
    State(app): State<Shared>,
    Path(project): Path<String>,
    Json(arguments): Json<Map<String, Value>>,
) -> Response {
    let cancel = CancellationToken::new();
    match app.host.analytics_dashboard(&project, arguments, &cancel).await {
        Ok(text) => {
            let mut response = text.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(failure) => core_error(&failure),
    }
}
