//! The routes of a team's mailbox (29.3): the person writes to the roles, reads who said what, sees the wake-ups that wait, and
//! answers what a woken role was refused until the person allows it (29.4).
//! A message the person sends wakes its receivers; the loop that serves them runs with the server.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::session::SessionId;
use seshat_host::{MailKind, NewMeeting};

use crate::app::{Shared, core_error, error};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/teams/{team}/mailbox", get(log).post(send))
        .route("/wakeups", get(wakeups))
        .route("/teams/{team}/asks", get(asks))
        .route("/teams/{team}/asks/{id}", post(answer_ask))
        .route("/teams/{team}/meetings", get(meetings).post(call))
        .route("/teams/{team}/meetings/{id}", get(meeting))
        .route("/teams/{team}/meetings/{id}/close", post(end))
        .route("/teams/{team}/memory", get(memory).post(share))
        .route("/teams/{team}/memory/{id}", delete(forget))
}

async fn log(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    match app.host.mailbox_log(&team) {
        Ok(messages) => {
            let list: Vec<_> = messages
                .iter()
                .map(|message| {
                    json!({
                        "id": message.id,
                        "from": message.from,
                        "to": message.to,
                        "kind": message.kind.as_str(),
                        "thread": message.thread,
                        "caused_by": message.caused_by,
                        "depth": message.depth,
                        "body": message.body,
                        "artifact": message.artifact,
                        "at": message.at,
                    })
                })
                .collect();
            Json(json!({"count": list.len(), "messages": list})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct Send {
    /// The conversation the person is working in: the roles' sessions hang from it.
    origin: String,
    /// The roles' ids; absent for the whole team.
    #[serde(default)]
    to: Option<Vec<String>>,
    #[serde(default)]
    kind: Option<String>,
    body: String,
}

async fn send(State(app): State<Shared>, Path(team): Path<String>, Json(body): Json<Send>) -> Response {
    let origin = SessionId::new(body.origin);
    match app.host.sessions().meta(&origin).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    let kind = match body.kind.as_deref() {
        None => MailKind::Message,
        Some(word) => match MailKind::parse(word) {
            Some(kind) => kind,
            None => return error(StatusCode::BAD_REQUEST, format!("`{word}` is not a kind of message")),
        },
    };
    match app.host.mailbox_send(&origin, &team, body.to, kind, &body.body) {
        Ok(message) => Json(json!({"id": message.id, "thread": message.thread})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// The wake-ups waiting and running.
async fn wakeups(State(app): State<Shared>) -> Response {
    let list: Vec<_> = app
        .host
        .wakeups()
        .iter()
        .map(|wake| {
            json!({
                "id": wake.id,
                "team": wake.team,
                "role": wake.role,
                "reason": wake.reason,
                "running": wake.state == seshat_host::WakeState::Running,
                "attempts": wake.attempts,
                "not_before": wake.not_before,
                "last_error": wake.last_error,
            })
        })
        .collect();
    Json(json!({"count": list.len(), "wakeups": list})).into_response()
}

/// Every live entry of the team's memory, private ones too, each with who wrote it: the person sees it all.
async fn memory(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    match app.host.team_memory_audit(&team) {
        Ok(entries) => Json(json!({"count": entries.len(), "entries": entries})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct Share {
    #[serde(default)]
    key: Option<String>,
    text: String,
}

/// The person writes to the team's shared memory.
async fn share(State(app): State<Shared>, Path(team): Path<String>, Json(body): Json<Share>) -> Response {
    match app.host.team_memory_share(&team, body.key.as_deref(), &body.text) {
        Ok(entry) => Json(json!({"id": entry.id})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// What woken roles were refused until the person allows it (29.4), oldest first: waiting, approved, refused or used.
async fn asks(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    let asks = app.host.team_asks(&team);
    Json(json!({"count": asks.len(), "asks": asks})).into_response()
}

#[derive(Deserialize)]
struct AnswerAsk {
    approve: bool,
}

/// The person approves or refuses a waiting ask: approved, the role may run that very call once, and is woken either way.
async fn answer_ask(
    State(app): State<Shared>,
    Path((team, id)): Path<(String, String)>,
    Json(body): Json<AnswerAsk>,
) -> Response {
    match app.host.answer_team_ask(&team, &id, body.approve) {
        Ok(ask) => Json(ask).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// The person forgets any entry.
async fn forget(State(app): State<Shared>, Path((team, id)): Path<(String, String)>) -> Response {
    match app.host.team_memory_forget(&team, &id) {
        Ok(()) => Json(json!({"forgotten": id})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// The meetings of the team with their minutes: what the person reads.
async fn meetings(State(app): State<Shared>, Path(team): Path<String>) -> Response {
    match app.host.meetings_list(&team) {
        Ok(all) => Json(json!({"count": all.len(), "meetings": all})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn meeting(State(app): State<Shared>, Path((team, id)): Path<(String, String)>) -> Response {
    match app.host.meeting_get(&team, &id) {
        Ok(found) => Json(found).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct Call {
    /// The conversation the person is working in: the roles' sessions hang from it.
    origin: String,
    title: String,
    agenda: String,
    moderator: String,
    participants: Vec<String>,
    #[serde(default)]
    turn_limit: Option<u32>,
}

/// The person calls a meeting; the roles invited are woken.
async fn call(State(app): State<Shared>, Path(team): Path<String>, Json(body): Json<Call>) -> Response {
    let origin = SessionId::new(body.origin);
    match app.host.sessions().meta(&origin).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    let new = NewMeeting {
        title: body.title,
        agenda: body.agenda,
        moderator: body.moderator,
        participants: body.participants,
        turn_limit: body.turn_limit,
    };
    match app.host.meeting_call(&origin, &team, &new) {
        Ok(called) => Json(json!({"id": called.id})).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Deserialize)]
struct End {
    origin: String,
    minutes: String,
    #[serde(default)]
    decision: Option<String>,
}

/// The person closes a meeting; a decision goes to the invited and to the project's board.
async fn end(State(app): State<Shared>, Path((team, id)): Path<(String, String)>, Json(body): Json<End>) -> Response {
    let origin = SessionId::new(body.origin);
    match app.host.sessions().meta(&origin).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app
        .host
        .meeting_end(&origin, &team, &id, &body.minutes, body.decision.as_deref())
    {
        Ok(closed) => Json(closed).into_response(),
        Err(failure) => core_error(&failure),
    }
}
