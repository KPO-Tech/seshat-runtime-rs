//! The workflow routes (14.20d): the shipped workflows, starting a run, its record, the person's decision at its plan,
//! and stopping it. A run goes on in the host after the request answers; its steps are turns of its conversation, kept
//! like any other (Studio follows the run itself in 14.20e).

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::session::SessionId;
use seshat_host::{RunDecision, RunRequest, Selection, TurnRequest};

use std::convert::Infallible;

use axum::response::sse::Event;
use futures_util::stream;
use seshat_host::{RunEvent, RunHandle};
use tokio::sync::mpsc;

use crate::app::{Shared, core_error, error, note, permission_mode, sse_event, sse_response};
use crate::messages::messages_json;
use crate::wire::{Frame, Mapper};

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/workflows", get(list))
        .route("/runs", post(start))
        .route("/runs/stream", post(start_stream))
        .route("/runs/{id}/continue/stream", post(go_on_stream))
        .route("/runs/{id}", get(one))
        .route("/runs/{id}/continue", post(go_on))
        .route("/runs/{id}/stop", post(stop))
        .route("/sessions/{id}/runs", get(of_session))
}

/// How the steps' turns run: the model and the mode, as a message of the chat says them.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TurnBody {
    permission_mode: String,
    provider_setting_id: String,
    model_id: String,
    agent_slug: String,
}

impl TurnBody {
    fn template(&self, app: &Shared) -> TurnRequest {
        let mut request = TurnRequest::new("").with_mode(permission_mode(&self.permission_mode));
        if !self.provider_setting_id.is_empty() && !self.model_id.is_empty() {
            request = request.with_selection(Selection::new(&self.provider_setting_id, &self.model_id));
        }
        if !self.agent_slug.trim().is_empty() {
            request = request.with_agent(self.agent_slug.trim());
        }
        if let Some(model) = &app.config.model {
            request = request.with_model(Arc::clone(model));
        }
        request
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct StartBody {
    workflow: String,
    text: String,
    project_id: String,
    session_id: String,
    token_budget: Option<u64>,
    #[serde(flatten)]
    turn: TurnBody,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ContinueBody {
    /// `approve` or `changes`.
    decision: String,
    /// What to change, for `changes`.
    note: String,
    #[serde(flatten)]
    turn: TurnBody,
}

async fn list(State(app): State<Shared>) -> Response {
    let workflows = app.host.workflows();
    Json(json!({"workflows": workflows, "count": workflows.len()})).into_response()
}

async fn start(State(app): State<Shared>, Json(body): Json<StartBody>) -> Response {
    let request = start_request(&app, body);
    match Arc::clone(&app.host).start_run(request).await {
        Ok(handle) => (
            StatusCode::ACCEPTED,
            Json(json!({"run_id": handle.run, "session_id": handle.session.as_str()})),
        )
            .into_response(),
        Err(failure) => core_error(&failure),
    }
}

/// Starts a run and answers with its stream (14.20e1).
async fn start_stream(State(app): State<Shared>, Json(body): Json<StartBody>) -> Response {
    let request = start_request(&app, body);
    match Arc::clone(&app.host).start_run(request).await {
        Ok(handle) => stream_run(app, handle),
        Err(failure) => core_error(&failure),
    }
}

/// Goes on with a run waiting at its plan, and answers with its stream.
async fn go_on_stream(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<ContinueBody>) -> Response {
    let decision = match decision(&body) {
        Ok(decision) => decision,
        Err(problem) => return error(StatusCode::BAD_REQUEST, problem),
    };
    let template = body.turn.template(&app);
    match Arc::clone(&app.host).continue_run(&id, decision, template) {
        Ok(handle) => stream_run(app, handle),
        Err(failure) => core_error(&failure),
    }
}

/// The frames of a run until it pauses: the plan step's turn as the chat's own; a step in a session of its own as a
/// child's, under the step's key; each step's start and end, and the run's pause, as `runtime` frames
/// (`workflow.step`, `workflow.run`); then `done` with the conversation's messages. The page going away does not stop
/// the run: it goes on in the host, and the page reads it again.
fn stream_run(app: Shared, mut handle: RunHandle) -> Response {
    let (frames, out) = mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let session = handle.session.clone();
    let run_id = handle.run.clone();
    tokio::spawn(async move {
        let mut mapper = Mapper::new(session.as_str());
        let mut current: Option<String> = None;
        while let Some(event) = handle.events.recv().await {
            let (queue, last) = run_frames(&app, &mut mapper, &mut current, session.as_str(), &run_id, &event).await;
            for frame in queue {
                if frames.send(Ok(sse_event(&frame))).is_err() {
                    return;
                }
            }
            if last {
                return;
            }
        }
    });
    sse_response(stream::unfold(out, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    }))
}

/// The frames of one event of a run, and whether it is the run's last for this stream.
async fn run_frames(
    app: &Shared,
    mapper: &mut Mapper,
    current: &mut Option<String>,
    session: &str,
    run_id: &str,
    event: &RunEvent,
) -> (Vec<Frame>, bool) {
    let mut queue: Vec<Frame> = Vec::new();
    match event {
        RunEvent::StepStarted {
            index,
            kind,
            round,
            preset,
            call,
        } => {
            queue.push(Frame::Runtime(json!({
                "type": "workflow.step", "run_id": run_id, "session_id": session, "index": index,
                "kind": kind, "round": round, "preset": preset, "call": call, "state": "running",
            })));
            if let Some(call) = call {
                let kind_word = serde_json::to_value(kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned));
                let agent = preset.clone().or(kind_word).unwrap_or_default();
                let task = format!("{agent}, round {round}");
                queue.extend(mapper.step_started(call, &agent, &task));
            }
            current.clone_from(call);
        }
        RunEvent::Turn { event, .. } => {
            note(app, session, event);
            queue.extend(match current.as_deref() {
                Some(call) => mapper.step(call, event),
                None => mapper.map(event),
            });
        }
        RunEvent::StepEnded { index, state, note } => {
            queue.push(Frame::Runtime(json!({
                "type": "workflow.step", "run_id": run_id, "session_id": session, "index": index,
                "call": current, "state": state, "note": note,
            })));
            *current = None;
        }
        RunEvent::Paused { run } => {
            queue.push(Frame::Runtime(
                json!({"type": "workflow.run", "session_id": session, "run": run}),
            ));
            let messages = match app.host.sessions().get(&SessionId::new(session)).await {
                Ok(Some(stored)) => messages_json(&stored.messages),
                _ => Vec::new(),
            };
            queue.push(Frame::Done(json!({
                "session_id": session, "messages": messages, "stop_reason": "end_turn", "turn_number": 0,
                "usage": {"input_tokens": 0, "output_tokens": 0}, "workflow_run": run,
            })));
            return (queue, true);
        }
        _ => {}
    }
    (queue, false)
}

/// The run a start asks for.
fn start_request(app: &Shared, body: StartBody) -> RunRequest {
    let mut template = body.turn.template(app);
    if !body.session_id.trim().is_empty() {
        template = template.in_session(SessionId::new(body.session_id.trim()));
    } else if !body.project_id.trim().is_empty() {
        template = template.in_project(body.project_id.trim());
    }
    let mut request = RunRequest::new(body.workflow.trim(), body.text, template);
    if let Some(tokens) = body.token_budget {
        request = request.with_token_budget(tokens);
    }
    request
}

/// The person's decision, or why it is refused.
fn decision(body: &ContinueBody) -> Result<RunDecision, &'static str> {
    match body.decision.trim() {
        "approve" => Ok(RunDecision::Approve),
        "changes" if !body.note.trim().is_empty() => Ok(RunDecision::Changes(body.note.trim().to_owned())),
        "changes" => Err("say what to change in `note`"),
        "push" => Ok(RunDecision::Push),
        "merge" => Ok(RunDecision::Merge),
        _ => Err("`decision` is `approve`, `changes`, `push` or `merge`"),
    }
}

async fn one(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.run(&id) {
        Ok(Some(run)) => {
            // A run waiting for its merge is looked at again on the forge: the person may have merged it there. A forge
            // that does not answer leaves the run as it is.
            let run = app.host.refresh_run(&id).await.unwrap_or(run);
            Json(run).into_response()
        }
        Ok(None) => error(StatusCode::NOT_FOUND, "run not found"),
        Err(failure) => core_error(&failure),
    }
}

async fn go_on(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<ContinueBody>) -> Response {
    let decision = match decision(&body) {
        Ok(decision) => decision,
        Err(problem) => return error(StatusCode::BAD_REQUEST, problem),
    };
    match app.host.run(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "run not found"),
        Err(failure) => return core_error(&failure),
    }
    let template = body.turn.template(&app);
    match Arc::clone(&app.host).continue_run(&id, decision, template) {
        Ok(handle) => (StatusCode::ACCEPTED, Json(json!({"run_id": handle.run}))).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn stop(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.run(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "run not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.stop_run(&id) {
        Ok(run) => Json(run).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn of_session(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let session = SessionId::new(id);
    match app.host.sessions().meta(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.runs(&session) {
        Ok(runs) => Json(json!({"runs": runs, "count": runs.len()})).into_response(),
        Err(failure) => core_error(&failure),
    }
}
