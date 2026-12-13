//! The connectors' routes (14.10e2), in the shapes of the Plugins page (`components/plugins/api/localConnectorsApi.ts`):
//! the list with where each stands, connecting with a key, disconnecting.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use serde::Deserialize;
use serde_json::json;

use crate::app::{Shared, core_error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/connectors/catalog", get(catalog))
        .route("/connectors/{kind}/connection", put(connect).delete(disconnect))
}

async fn catalog(State(app): State<Shared>) -> Response {
    match app.host.connectors().list() {
        Ok(connectors) => Json(json!({"count": connectors.len(), "connectors": connectors})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct Key {
    #[serde(default)]
    key: String,
}

/// Keeps the key, starts the connector, and answers how it now stands (connected, or in error with why).
async fn connect(State(app): State<Shared>, Path(kind): Path<String>, Json(body): Json<Key>) -> Response {
    match app.host.connectors().connect(&kind, &body.key).await {
        Ok(state) => Json(state).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn disconnect(State(app): State<Shared>, Path(kind): Path<String>) -> Response {
    match app.host.connectors().disconnect(&kind).await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(failure) => core_error(&failure),
    }
}
