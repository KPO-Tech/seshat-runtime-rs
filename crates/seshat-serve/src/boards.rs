//! The routes of a project's board (26.1), the person's: its cards read, added, changed, moved and removed, and its milestones
//! (26.6) added, changed and removed.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use serde::Deserialize;
use serde_json::json;
use seshat_host::{CardChange, Column, MilestoneChange, Mover, NewCard, NewMilestone};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/projects/{id}/board", get(board))
        .route("/projects/{id}/board/cards", post(add))
        .route("/projects/{id}/board/cards/{card}", patch(change).delete(remove))
        .route("/projects/{id}/board/cards/{card}/move", post(place))
        .route("/projects/{id}/board/milestones", post(add_milestone))
        .route("/projects/{id}/board/brief", put(write_brief))
        .route("/projects/{id}/board/brief/restore", post(restore_brief))
        .route("/projects/{id}/board/method", put(write_method))
        .route(
            "/projects/{id}/board/milestones/{milestone}",
            patch(change_milestone).delete(remove_milestone),
        )
}

/// Refuses a project that is not registered: no board is made for one.
fn known(app: &Shared, project: &str) -> Result<(), Box<Response>> {
    match app.host.projects().get(project) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(Box::new(error(StatusCode::NOT_FOUND, "project not found"))),
        Err(failure) => Err(Box::new(core_error(&failure))),
    }
}

fn no_card() -> Response {
    error(StatusCode::NOT_FOUND, "card not found")
}

fn no_milestone() -> Response {
    error(StatusCode::NOT_FOUND, "milestone not found")
}

/// `GET /projects/{id}/board`: the cards, column by column, and the milestones in their order.
async fn board(State(app): State<Shared>, Path(project): Path<String>) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match (
        app.host.boards().cards(&project),
        app.host.boards().milestones(&project),
        app.host.boards().brief(&project),
        app.host.boards().method(&project),
    ) {
        (Ok(cards), Ok(milestones), Ok(brief), Ok(on)) => Json(json!({
            "cards": cards,
            "milestones": milestones,
            "brief": brief,
            "method": {"on": on, "text": seshat_host::METHOD},
        }))
        .into_response(),
        (Err(failure), _, _, _) | (_, Err(failure), _, _) | (_, _, Err(failure), _) | (_, _, _, Err(failure)) => {
            core_error(&failure)
        }
    }
}

/// The body of `PUT /projects/{id}/board/method`.
#[derive(Deserialize)]
struct MethodBody {
    on: bool,
}

/// `PUT /projects/{id}/board/method`: the person turns the method of working with the board on or off.
async fn write_method(
    State(app): State<Shared>,
    Path(project): Path<String>,
    Json(body): Json<MethodBody>,
) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().set_method(&project, body.on) {
        Ok(()) => Json(json!({"on": body.on, "text": seshat_host::METHOD})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// The body of `PUT /projects/{id}/board/brief`.
#[derive(Deserialize)]
struct BriefBody {
    text: String,
}

/// `PUT /projects/{id}/board/brief`: the person writes the brief whole.
async fn write_brief(State(app): State<Shared>, Path(project): Path<String>, Json(body): Json<BriefBody>) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().set_brief(&project, &body.text, Mover::Person) {
        Ok(brief) => Json(brief).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// `POST /projects/{id}/board/brief/restore`: the brief goes back to the text before its last change.
async fn restore_brief(State(app): State<Shared>, Path(project): Path<String>) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().restore_brief(&project) {
        Ok(Some(brief)) => Json(brief).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "no earlier text of the brief"),
        Err(failure) => core_error(&failure),
    }
}

async fn add(State(app): State<Shared>, Path(project): Path<String>, Json(card): Json<NewCard>) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().add(&project, card, Mover::Person) {
        Ok(card) => (StatusCode::CREATED, Json(card)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn change(
    State(app): State<Shared>,
    Path((project, card)): Path<(String, String)>,
    Json(change): Json<CardChange>,
) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().change(&project, &card, change) {
        Ok(Some(card)) => Json(card).into_response(),
        Ok(None) => no_card(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Debug, Deserialize)]
struct MoveBody {
    column: Column,
    /// From the top of the column; the bottom without one.
    #[serde(default)]
    place: Option<usize>,
}

async fn place(
    State(app): State<Shared>,
    Path((project, card)): Path<(String, String)>,
    Json(to): Json<MoveBody>,
) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app
        .host
        .boards()
        .move_card(&project, &card, to.column, to.place, Mover::Person)
    {
        Ok(Some(card)) => Json(card).into_response(),
        Ok(None) => no_card(),
        Err(failure) => core_error(&failure),
    }
}

async fn remove(State(app): State<Shared>, Path((project, card)): Path<(String, String)>) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().remove(&project, &card) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => no_card(),
        Err(failure) => core_error(&failure),
    }
}

async fn add_milestone(
    State(app): State<Shared>,
    Path(project): Path<String>,
    Json(milestone): Json<NewMilestone>,
) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().add_milestone(&project, milestone) {
        Ok(milestone) => (StatusCode::CREATED, Json(milestone)).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn change_milestone(
    State(app): State<Shared>,
    Path((project, milestone)): Path<(String, String)>,
    Json(change): Json<MilestoneChange>,
) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().change_milestone(&project, &milestone, change) {
        Ok(Some(milestone)) => Json(milestone).into_response(),
        Ok(None) => no_milestone(),
        Err(failure) => core_error(&failure),
    }
}

async fn remove_milestone(State(app): State<Shared>, Path((project, milestone)): Path<(String, String)>) -> Response {
    if let Err(refused) = known(&app, &project) {
        return *refused;
    }
    match app.host.boards().remove_milestone(&project, &milestone) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => no_milestone(),
        Err(failure) => core_error(&failure),
    }
}
