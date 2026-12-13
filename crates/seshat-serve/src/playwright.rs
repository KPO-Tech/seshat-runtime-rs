//! The Playwright engine routes (18.25): what is set up, the install in one step (Node.js, the package, a browser), the person's
//! choices (on or off, window shown or not) and the removal.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{Shared, core_error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/browser/playwright", get(status).delete(remove))
        .route("/browser/playwright/install", post(install))
        .route("/browser/playwright/cancel", post(cancel))
        .route("/browser/playwright/offer-answered", post(offer_answered))
        .route("/browser/playwright/settings", axum::routing::put(settings))
}

async fn status(State(app): State<Shared>) -> Json<Value> {
    Json(json!(app.host.playwright_status().await))
}

async fn install(State(app): State<Shared>) -> Response {
    match app.host.install_playwright().await {
        Ok(status) => (StatusCode::ACCEPTED, Json(json!(status))).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn offer_answered(State(app): State<Shared>) -> Response {
    match app.host.answer_playwright_offer().await {
        Ok(status) => Json(json!(status)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn cancel(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"cancelled": app.host.cancel_playwright_install()}))
}

#[derive(Deserialize)]
struct SettingsBody {
    enabled: Option<bool>,
    headed: Option<bool>,
}

async fn settings(State(app): State<Shared>, Json(body): Json<SettingsBody>) -> Response {
    let mut next = app.host.playwright_settings();
    if let Some(enabled) = body.enabled {
        next.enabled = enabled;
    }
    if let Some(headed) = body.headed {
        next.headed = headed;
    }
    match app.host.set_playwright_settings(next).await {
        Ok(status) => Json(json!(status)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn remove(State(app): State<Shared>) -> Response {
    match app.host.remove_playwright().await {
        Ok(status) => Json(json!(status)).into_response(),
        Err(failure) => core_error(&failure),
    }
}
