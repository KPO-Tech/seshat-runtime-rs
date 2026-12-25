//! The routes: the chat core of the Go backend's API, over a local [`Host`].

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Query, Request, State};
use axum::http::header::{AUTHORIZATION, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, extract::DefaultBodyLimit};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_core_human::{Answer, Decision, Question, Reply};
use seshat_core_types::Error as CoreError;
use seshat_core_types::ErrorKind;
use seshat_host::{CallChanges, Host, PermissionMode, Selection, TurnEvent, TurnRequest};
use seshat_model_api::Model;
use tokio::sync::mpsc;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::messages::{messages_json, with_changes};
use crate::wire::{Frame, Mapper};

/// The protocol version of the stream, as the frontend checks it.
pub const SSE_VERSION: &str = "1";
/// The longest prompt a request may carry.
pub const MAX_PROMPT_BYTES: usize = 131_072;

/// How the server is set up.
#[derive(Clone)]
#[non_exhaustive]
pub struct ServeConfig {
    /// The bearer token every route but `/health` needs.
    pub token: String,
    /// The version to report.
    pub version: String,
    /// Origins allowed to call the server besides the loopback ones and the desktop shell's.
    pub extra_origins: Vec<String>,
    /// A model client every turn runs on, in place of the provider the request names (tests, embedders).
    pub model: Option<Arc<dyn Model>>,
}

impl std::fmt::Debug for ServeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServeConfig")
            .field("version", &self.version)
            .field("extra_origins", &self.extra_origins)
            .finish_non_exhaustive()
    }
}

impl ServeConfig {
    /// A configuration with this token.
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            extra_origins: Vec::new(),
            model: None,
        }
    }

    /// Runs every turn on `model`.
    #[must_use]
    pub fn with_model(mut self, model: Arc<dyn Model>) -> Self {
        self.model = Some(model);
        self
    }

    /// Allows one more origin.
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.extra_origins.push(origin.into());
        self
    }
}

/// The questions of one request of the host, answered one prompt at a time.
struct Group {
    questions: Vec<Question>,
    answers: Vec<Option<Reply>>,
}

#[derive(Default)]
struct Pending {
    /// Tool use id to the host's request id.
    approvals: HashMap<String, String>,
    /// Host request id to its questions.
    groups: HashMap<String, Group>,
}

pub(crate) struct App {
    pub(crate) host: Arc<Host>,
    pub(crate) config: ServeConfig,
    pending: Mutex<Pending>,
    pub(crate) oauth: crate::settings::OAuth,
    /// The GitHub sign-in under way.
    pub(crate) github: crate::github::SignIn,
    /// Plan id to the session it was submitted in (the page asks for a plan by id alone).
    plans: Mutex<HashMap<String, String>>,
    /// The HTML pages previewed by the chat's panel.
    pub(crate) previews: crate::panels::Previews,
}

pub(crate) type Shared = Arc<App>;

impl App {
    /// The session a plan was submitted in: the one seen with it, else the one its id names (`plan-<n>-<session>`,
    /// 14.20a), so a plan kept across a restart is found too.
    pub(crate) fn plan_session(&self, plan_id: &str) -> Option<String> {
        let seen = self
            .plans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(plan_id)
            .cloned();
        seen.or_else(|| {
            let (number, session) = plan_id.strip_prefix("plan-")?.split_once('-')?;
            (number.chars().all(|c| c.is_ascii_digit()) && !session.is_empty()).then(|| session.to_owned())
        })
    }
}

fn pending(app: &App) -> MutexGuard<'_, Pending> {
    // Each update is one insert or remove: a poisoned lock holds consistent data.
    app.pending.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The router: every route under `/api/v1`, plus `/health`.
pub fn router(host: Arc<Host>, config: ServeConfig) -> Router {
    let origins = config.extra_origins.clone();
    let app: Shared = Arc::new(App {
        host,
        config,
        pending: Mutex::new(Pending::default()),
        oauth: crate::settings::OAuth::default(),
        github: crate::github::SignIn::default(),
        plans: Mutex::new(HashMap::new()),
        previews: crate::panels::Previews::default(),
    });
    let api = Router::new()
        .route("/auth/local-session", post(local_session))
        .route("/auth/me", get(me))
        .route("/query/stream", post(query_stream))
        .route("/sessions", get(list_sessions).post(create_session))
        .route("/sessions/search", get(search_sessions))
        .route("/account/token-activity", get(token_activity))
        .route(
            "/sessions/{id}",
            get(get_session)
                .patch(patch_session)
                .put(patch_session)
                .delete(delete_session),
        )
        .route("/sessions/{id}/subagents", get(list_subagents))
        .route("/sessions/{id}/interrupt", post(interrupt))
        .route("/sessions/{id}/compact", post(compact))
        .route("/permissions/{id}", post(permission))
        .route("/prompts/{id}", post(prompt_answer))
        .merge(crate::analytics::routes())
        .merge(crate::settings::routes())
        .merge(crate::files::routes())
        .merge(crate::skills::routes())
        .merge(crate::local::routes())
        .merge(crate::web_search::routes())
        .merge(crate::projects::routes())
        .merge(crate::boards::routes())
        .merge(crate::teams::routes())
        .merge(crate::browser::routes())
        .merge(crate::playwright::routes())
        .merge(crate::mcp::routes())
        .merge(crate::sandbox::routes())
        .merge(crate::agents::routes())
        .merge(crate::environments::routes())
        .merge(crate::role_sessions::routes())
        .merge(crate::mailbox::routes())
        .merge(crate::playbooks::routes())
        .merge(crate::memories::routes())
        .merge(crate::panels::routes())
        .merge(crate::tasks::routes())
        .merge(crate::automation::routes())
        .merge(crate::connectors::routes())
        .merge(crate::workflows::routes())
        .merge(crate::github::routes())
        .layer(middleware::from_fn_with_state(Arc::clone(&app), require_token))
        // After the token's layer: what a page loads by itself, which cannot send the token.
        .merge(crate::panels::open_routes());
    Router::new()
        .route("/health", get(health))
        .nest("/api/v1", api)
        .layer(DefaultBodyLimit::max(MAX_PROMPT_BYTES * 2))
        .layer(cors(origins))
        .with_state(app)
}

/// The origins of the desktop shell and of a local page; a browser on another site cannot call the server.
fn cors(extra: Vec<String>) -> CorsLayer {
    let allowed = AllowOrigin::predicate(move |origin: &HeaderValue, _| {
        let Ok(origin) = origin.to_str() else { return false };
        let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
            .iter()
            .any(|base| origin == *base || origin.strip_prefix(base).is_some_and(|rest| rest.starts_with(':')));
        local
            || ["tauri://localhost", "http://tauri.localhost", "https://tauri.localhost"].contains(&origin)
            || extra.iter().any(|e| e == origin)
    });
    CorsLayer::new()
        .allow_origin(allowed)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers(tower_http::cors::Any)
        .expose_headers([HeaderName::from_static("x-sse-version")])
}

pub(crate) fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({"error": message.into()}))).into_response()
}

pub(crate) fn core_error(error: &CoreError) -> Response {
    let status = match error.kind() {
        ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
        ErrorKind::Auth => StatusCode::UNAUTHORIZED,
        ErrorKind::Denied => StatusCode::FORBIDDEN,
        // The provider's quota is spent, or it is down: the page's request was fine.
        ErrorKind::Limit => StatusCode::TOO_MANY_REQUESTS,
        ErrorKind::Unavailable | ErrorKind::CircuitOpen => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    self::error(status, error.message())
}

/// The kind the frontend names for a failure.
fn error_kind(error: &CoreError) -> &'static str {
    match error.kind() {
        ErrorKind::Auth => "auth",
        ErrorKind::ContextTooLong => "context_length",
        ErrorKind::Unavailable => "network",
        ErrorKind::InvalidInput => "invalid_request",
        ErrorKind::Provider => "provider",
        ErrorKind::Limit => "quota",
        _ => "internal",
    }
}

async fn require_token(State(app): State<Shared>, request: Request, next: Next) -> Response {
    // The local session proves itself with its own header. The path is the nested router's (`/api/v1` taken off), and
    // compared whole (14.21a): a suffix would let through any route that ends so, should one ever be added (a path
    // that matches no route never reaches this layer).
    if request.uri().path() == "/auth/local-session" {
        return next.run(request).await;
    }
    let given = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if same(given, &app.config.token) {
        next.run(request).await
    } else {
        error(StatusCode::UNAUTHORIZED, "authentication required")
    }
}

/// A comparison that does not stop at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

async fn health(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"status": "ok", "version": app.config.version}))
}

fn user_json(app: &App) -> Value {
    let user = app.host.identity().current();
    json!({"id": user.id, "email": "", "display_name": user.name, "status": "active"})
}

async fn local_session(State(app): State<Shared>, request: Request) -> Response {
    let proof = request
        .headers()
        .get("x-seshat-local-proof")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !same(proof, &app.config.token) {
        return error(
            StatusCode::UNAUTHORIZED,
            "the local session needs the proof the server printed at start",
        );
    }
    Json(json!({
        "token": app.config.token,
        "expires_at": "",
        "user": user_json(&app),
        "roles": ["admin"],
    }))
    .into_response()
}

async fn me(State(app): State<Shared>) -> Json<Value> {
    Json(json!({"user": user_json(&app), "roles": ["admin"]}))
}

// ---- the stream ----

/// The smallest context budget a request may ask for, in tokens.
const MIN_CONTEXT_BUDGET: u64 = 8_000;

#[derive(Debug, Default, Deserialize)]
struct QueryBody {
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    permission_mode: String,
    #[serde(default)]
    provider_setting_id: String,
    #[serde(default)]
    model_id: String,
    #[serde(default)]
    agent_slug: String,
    #[serde(default)]
    regenerate: bool,
    /// A smaller context budget in tokens than the model's window, for a turn: the conversation is compacted sooner. For a person who
    /// wants a cheaper long job, and to see the compaction work on a real model without a conversation of 160,000 tokens.
    #[serde(default)]
    context_budget: Option<u64>,
}

/// The frontend's permission modes: `onRequest` (ask before every change), `auto` (its default, "Smart": rules that let through
/// what a careful developer would, and ask for the rest, see `Policy::smart`) and `bypass` ("No confirmation": everything runs
/// without asking); plus the read-only ones the Go backend knew. The Go "Smart" asked a model about each action; ours does
/// not (yet): a call the rules cannot place is asked.
pub(crate) fn permission_mode(word: &str) -> PermissionMode {
    match word {
        // "No confirmation" was everything allowed; it is now the autonomous mode, which still asks about dangers. Full
        // access is its own word, turned on in the settings first (27.4).
        "bypass" | "bypassPermissions" | "autonomous" => PermissionMode::Autonomous,
        "full" => PermissionMode::Full,
        "read_only" | "readOnly" | "plan" => PermissionMode::ReadOnly,
        // The page's default, "Smart": rules (see `Policy::smart`), not a model.
        "auto" | "smart" => PermissionMode::Smart,
        _ => PermissionMode::Ask,
    }
}

pub(crate) fn sse_event(frame: &Frame) -> Event {
    let event = Event::default();
    let event = match frame.event() {
        Some(name) => event.event(name),
        None => event,
    };
    event
        .json_data(frame.data())
        .unwrap_or_else(|_| Event::default().data("{}"))
}

pub(crate) fn sse_response<S>(frames: S) -> Response
where
    S: futures_util::Stream<Item = Result<Event, Infallible>> + Send + 'static,
{
    let mut response = Sse::new(frames)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(10)).text("keepalive"))
        .into_response();
    response
        .headers_mut()
        .insert("x-sse-version", HeaderValue::from_static(SSE_VERSION));
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

async fn query_stream(State(app): State<Shared>, Json(body): Json<QueryBody>) -> Response {
    if !body.regenerate && body.prompt.trim().is_empty() {
        return error(StatusCode::BAD_REQUEST, "prompt is required");
    }
    if body.prompt.len() > MAX_PROMPT_BYTES {
        return error(StatusCode::BAD_REQUEST, "prompt exceeds maximum length (128 KiB)");
    }
    let session = (!body.session_id.trim().is_empty()).then(|| SessionId::new(body.session_id.trim()));
    let mut request = match (&session, body.regenerate) {
        (Some(id), true) => TurnRequest::regenerate(id.clone()),
        _ => TurnRequest::new(body.prompt.clone()),
    };
    if let (Some(id), false) = (&session, body.regenerate) {
        request = request.in_session(id.clone());
    }
    request = request.with_mode(permission_mode(&body.permission_mode));
    if !body.provider_setting_id.is_empty() && !body.model_id.is_empty() {
        request = request.with_selection(Selection::new(&body.provider_setting_id, &body.model_id));
    }
    if !body.agent_slug.trim().is_empty() {
        request = request.with_agent(body.agent_slug.trim());
    }
    // At least a few thousand tokens: under that the request holds little but the instructions and the tools.
    if let Some(tokens) = body.context_budget.filter(|tokens| *tokens >= MIN_CONTEXT_BUDGET) {
        request = request.with_context_budget(tokens);
    }
    if let Some(model) = &app.config.model {
        request = request.with_model(Arc::clone(model));
    }
    match app.host.start_turn(request).await {
        Ok(handle) => stream_turn(app, handle),
        Err(failure) => {
            let frame = Frame::Error(json!({
                "error": failure.message(),
                "error_kind": error_kind(&failure),
                "retryable": failure.is_retryable(),
            }));
            sse_response(stream::iter([Ok(sse_event(&frame))]))
        }
    }
}

/// Whether an event is the turn asking the person for something and waiting for the answer.
fn asks_the_person(event: &TurnEvent) -> bool {
    matches!(
        event,
        TurnEvent::ApprovalRequested { .. } | TurnEvent::QuestionAsked { .. }
    )
}

/// Reads the turn's events, keeps what the answers need, and sends the frames on.
///
/// The turn is the host's, not the page's: when the page goes away (a closed window, a reload, a dropped connection) the
/// turn goes on and its work is kept in the session, which the page reads again when it comes back. It is stopped only
/// when it needs the person (an approval or a question) and nobody is there to answer: it would wait for nothing, and the
/// note of an interrupted turn tells the model where it stopped (17.3).
fn stream_turn(app: Shared, mut handle: seshat_host::TurnHandle) -> Response {
    let (frames, out) = mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let session = handle.session.clone();
    tokio::spawn(async move {
        let mut mapper = Mapper::new(session.as_str());
        let mut queue: VecDeque<Frame> = VecDeque::new();
        let mut attached = true;
        // The turn asked the person and has not gone on since.
        let mut waiting = false;
        loop {
            let event = if attached {
                // The page can go away while the turn waits for an answer and nothing is sent: watch for that too.
                tokio::select! {
                    event = handle.events.recv() => event,
                    () = frames.closed() => {
                        attached = false;
                        if waiting {
                            app.host.interrupt(&session);
                        }
                        continue;
                    }
                }
            } else {
                handle.events.recv().await
            };
            let Some(event) = event else { return };
            note(&app, session.as_str(), &event);
            let asks = asks_the_person(&event);
            if asks {
                waiting = true;
            } else if matches!(
                event,
                TurnEvent::Text { .. }
                    | TurnEvent::ToolCall { .. }
                    | TurnEvent::ToolResult { .. }
                    | TurnEvent::Denied { .. }
            ) {
                waiting = false;
            }
            let last = matches!(event, TurnEvent::Finished { .. } | TurnEvent::Failed { .. });
            if attached {
                // What the call changed in the folder was noted before its result came.
                if let TurnEvent::ToolResult { id, .. } = &event
                    && let Some(changed) = changes(&app, &session).remove(id.as_str())
                {
                    mapper.changed(changed);
                }
                queue.extend(mapper.map(&event));
                if matches!(event, TurnEvent::Finished { .. }) {
                    let mut messages = match app.host.sessions().get(&session).await {
                        Ok(Some(stored)) => messages_json(&stored.messages),
                        _ => Vec::new(),
                    };
                    with_changes(&mut messages, &changes(&app, &session));
                    queue.extend(mapper.done(&messages));
                }
                while let Some(frame) = queue.pop_front() {
                    if frames.send(Ok(sse_event(&frame))).is_err() {
                        attached = false;
                        queue.clear();
                        break;
                    }
                }
            }
            // Nobody to answer: the turn would wait for nothing.
            if !attached && asks {
                app.host.interrupt(&session);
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

/// Remembers what a later answer needs: the request an approval or a question belongs to.
pub(crate) fn note(app: &App, session: &str, event: &TurnEvent) {
    match event {
        TurnEvent::PlanSubmitted { plan } => {
            app.plans
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(plan.id.clone(), session.to_owned());
        }
        TurnEvent::ApprovalRequested {
            request_id,
            tool_use_id,
            ..
        } => {
            pending(app)
                .approvals
                .insert(tool_use_id.as_str().to_owned(), request_id.clone());
        }
        TurnEvent::QuestionAsked { request_id, questions } => {
            pending(app).groups.insert(
                request_id.clone(),
                Group {
                    questions: questions.clone(),
                    answers: vec![None; questions.len()],
                },
            );
        }
        _ => {}
    }
}

// ---- answers ----

#[derive(Debug, Default, Deserialize)]
struct PermissionBody {
    #[serde(default)]
    approved: bool,
    #[serde(default)]
    remember: bool,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    plan_id: String,
}

async fn permission(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<PermissionBody>) -> Response {
    let request_id = pending(&app).approvals.remove(&id);
    if let Some(request_id) = request_id {
        let decision = if body.approved && body.remember {
            Decision::Always
        } else if body.approved {
            Decision::Once
        } else {
            Decision::deny(if body.reason.trim().is_empty() {
                "the user refused".to_owned()
            } else {
                body.reason.clone()
            })
        };
        app.host.answer(&request_id, Answer::Decision(decision));
        return Json(json!({"status": "ok"})).into_response();
    }
    // The plan editor decides on a plan through the same route.
    if !body.plan_id.is_empty() && !body.session_id.is_empty() {
        let session = SessionId::new(body.session_id.trim());
        let decided = if body.approved {
            app.host.approve_plan(&session, true)
        } else {
            app.host.request_plan_changes(&session)
        };
        return match decided {
            Ok(Some(_)) => Json(json!({"status": "ok"})).into_response(),
            Ok(None) => error(StatusCode::NOT_FOUND, "no plan is waiting in this session"),
            Err(failure) => core_error(&failure),
        };
    }
    error(StatusCode::NOT_FOUND, "no pending permission for this tool_use_id")
}

#[derive(Debug, Default, Deserialize)]
struct PromptBody {
    #[serde(default)]
    value: Value,
    #[serde(default)]
    cancelled: bool,
}

/// What a value from the page means for one question: the labels it picked, or its own words.
fn reply_of(question: &Question, value: &Value) -> Reply {
    let labels: Vec<String> = match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Value::Bool(true) => vec!["Yes".to_owned()],
        Value::Bool(false) => vec!["No".to_owned()],
        _ => Vec::new(),
    };
    let known = |label: &str| question.options.iter().any(|o| o.label == label);
    if !labels.is_empty() && labels.iter().all(|l| known(l)) {
        Reply::selected(labels)
    } else if let Some(Value::String(text)) = (!labels.is_empty()).then(|| value.clone()) {
        Reply::custom(text)
    } else {
        Reply::default()
    }
}

async fn prompt_answer(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<PromptBody>) -> Response {
    let Some((request_id, index)) = id
        .rsplit_once('.')
        .and_then(|(request, n)| Some((request.to_owned(), n.parse::<usize>().ok()?)))
    else {
        return error(StatusCode::NOT_FOUND, "no such prompt");
    };
    let mut state = pending(&app);
    if body.cancelled {
        state.groups.remove(&request_id);
        drop(state);
        app.host.answer(&request_id, Answer::Cancelled);
        return Json(json!({"status": "ok"})).into_response();
    }
    let Some(group) = state.groups.get_mut(&request_id) else {
        return error(StatusCode::NOT_FOUND, "no such prompt");
    };
    let Some(question) = group.questions.get(index) else {
        return error(StatusCode::NOT_FOUND, "no such prompt");
    };
    group.answers[index] = Some(reply_of(question, &body.value));
    if group.answers.iter().any(Option::is_none) {
        return Json(json!({"status": "ok", "waiting": true})).into_response();
    }
    let replies: Vec<Reply> = state
        .groups
        .remove(&request_id)
        .map(|g| g.answers.into_iter().flatten().collect())
        .unwrap_or_default();
    drop(state);
    app.host.answer(&request_id, Answer::Replies(replies));
    Json(json!({"status": "ok"})).into_response()
}

// ---- sessions ----

fn seconds(meta_seconds: u64) -> Value {
    Value::from(meta_seconds)
}

fn project_path(app: &App, project: Option<&str>) -> Option<String> {
    let project = app.host.projects().get(project?).ok().flatten()?;
    Some(project.path.to_string_lossy().into_owned())
}

fn summary(app: &App, id: &SessionId, meta: &seshat_host::SessionMeta, messages: usize) -> Value {
    let mut value = json!({
        "session_id": id.as_str(),
        "title": meta.title.clone().unwrap_or_default(),
        "created_at": seconds(meta.created_at),
        "updated_at": seconds(meta.updated_at),
        "total_turns": messages / 2,
    });
    if let Some(source) = &meta.source {
        value["source"] = source.clone().into();
    }
    if let Some(path) = project_path(app, meta.project.as_deref()) {
        value["project_path"] = path.into();
        // The project itself, which the Projects page reads by its id (14.9h).
        value["project_id"] = meta.project.clone().into();
    }
    value
}

/// The tokens the kept conversations spent, by day (24.9): the card of the account's settings.
async fn token_activity(State(app): State<Shared>) -> Response {
    match app.host.sessions().token_activity().await {
        Ok(activity) => Json(activity).into_response(),
        Err(failure) => core_error(&failure),
    }
}

async fn list_sessions(State(app): State<Shared>) -> Response {
    match app.host.sessions().list(None).await {
        Ok(list) => {
            let sessions: Vec<Value> = list
                .iter()
                .map(|info| summary(&app, &info.id, &info.meta, info.message_count))
                .collect();
            Json(json!({"sessions": sessions})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

/// What each call of a session changed in its folder; nothing when it cannot be read.
fn changes(app: &App, session: &SessionId) -> HashMap<String, CallChanges> {
    app.host.call_changes(session).unwrap_or_default()
}

async fn detail(app: &App, id: &SessionId) -> Response {
    let stored = match app.host.sessions().get(id).await {
        Ok(Some(stored)) => stored,
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    };
    let meta = app.host.sessions().meta(id).await.ok().flatten().unwrap_or_default();
    let mut value = summary(app, id, &meta, stored.messages.len());
    value["user_id"] = app.host.identity().current().id.into();
    let changed = changes(app, id);
    let said = |messages| {
        let mut messages = messages_json(messages);
        with_changes(&mut messages, &changed);
        Value::Array(messages)
    };
    value["messages"] = said(&stored.messages);
    // What compactions took out of the conversation: the page shows it above a divider, dimmed.
    value["archived_messages"] = said(&stored.archived);
    // A turn runs in it now (the page may have gone away and come back: it follows the turn from the session).
    value["running"] = app.host.running_turn(id).is_some().into();
    // Why the last turn ended, for the page to say so after a restart (not while one runs).
    if let Some(stop) = meta.last_stop.as_ref().filter(|_| app.host.running_turn(id).is_none()) {
        value["last_stop_reason"] = stop.clone().into();
    }
    // The figures of the last turn, kept with the session: the composer's gauge and the overview's statistics are drawn
    // from them when the app starts again, before the next turn reports its own (14.9d4k).
    if meta.input_tokens > 0 || meta.output_tokens > 0 || meta.context_used > 0 {
        value["usage"] = json!({
            "input_tokens": meta.input_tokens,
            "output_tokens": meta.output_tokens,
            "context_tokens": meta.context_used,
            "context_window": meta.context_window,
            "context_compact_at": meta.context_compact_at,
        });
    }
    // The session's own folder, which the Environment card and the shell panel read.
    if let Ok(folder) = seshat_host::Workspace::session_dir(app.host.workspace(), id) {
        value["workspace_path"] = folder.to_string_lossy().into_owned().into();
    }
    Json(value).into_response()
}

async fn get_session(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    detail(&app, &SessionId::new(id)).await
}

#[derive(Debug, Default, Deserialize)]
struct CreateBody {
    #[serde(default)]
    source: Option<String>,
}

async fn create_session(State(app): State<Shared>, body: Option<Json<CreateBody>>) -> Response {
    let new = seshat_host::NewSession {
        source: body.and_then(|Json(b)| b.source),
        ..seshat_host::NewSession::default()
    };
    match app.host.sessions().create(new).await {
        Ok(info) => (StatusCode::CREATED, detail(&app, &info.id).await).into_response(),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Debug, Default, Deserialize)]
struct PatchBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    project_path: Option<String>,
}

async fn patch_session(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<PatchBody>) -> Response {
    let id = SessionId::new(id);
    if let Some(title) = &body.title {
        match app.host.sessions().rename(&id, title).await {
            Ok(true) => {}
            Ok(false) => return error(StatusCode::NOT_FOUND, "session not found"),
            Err(failure) => return core_error(&failure),
        }
    }
    if let Some(path) = &body.project_path {
        let moved = if path.trim().is_empty() {
            app.host.sessions().set_project(&id, None).await
        } else {
            let folder = std::path::Path::new(path.trim());
            let name = folder.file_name().and_then(|n| n.to_str()).unwrap_or("project");
            match app.host.projects().add(name, folder) {
                Ok(project) => {
                    // An empty folder is followed at once (25.5).
                    let cancel = seshat_host::CancellationToken::new();
                    app.host.follow_if_empty(&project.path, &cancel).await;
                    app.host.sessions().set_project(&id, Some(&project.id)).await
                }
                Err(failure) => return core_error(&failure),
            }
        };
        match moved {
            Ok(true) => {}
            Ok(false) => return error(StatusCode::NOT_FOUND, "session not found"),
            Err(failure) => return core_error(&failure),
        }
    }
    // The other fields of the Go request (permission mode, model) are choices of the next turn: nothing to keep.
    detail(&app, &id).await
}

/// The sub-agents kept with a conversation (14.15): each a session of its own, read with `GET /sessions/{child}`.
async fn list_subagents(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let parent = SessionId::new(id);
    match app.host.sessions().meta(&parent).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    match app.host.sessions().children(&parent).await {
        Ok(children) => {
            let list: Vec<Value> = children
                .iter()
                .map(|child| {
                    json!({
                        "session_id": child.id.as_str(),
                        "tool_use_id": child.call,
                        "agent_type": child.agent_type,
                        "task": child.task,
                        "status": child.outcome.as_str(),
                        "error": child.error,
                        "turns": child.turns,
                        "started_at": child.started_at,
                        "input_tokens": child.input_tokens,
                        "output_tokens": child.output_tokens,
                        "created_at": child.created_at,
                        "updated_at": child.updated_at,
                        "message_count": child.message_count,
                    })
                })
                .collect();
            Json(json!({"subagents": list, "count": list.len()})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

async fn delete_session(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.delete_session(&SessionId::new(id)).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => core_error(&failure),
    }
}

#[derive(Debug, Default, Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

async fn search_sessions(State(app): State<Shared>, Query(query): Query<SearchQuery>) -> Response {
    match app.host.sessions().search_title(&query.q).await {
        Ok(found) => {
            let results: Vec<Value> = found
                .iter()
                .map(|info| {
                    json!({
                        "session_id": info.id.as_str(),
                        "title": info.meta.title.clone().unwrap_or_default(),
                        "created_at": seconds(info.meta.created_at),
                        "updated_at": seconds(info.meta.updated_at),
                    })
                })
                .collect();
            Json(json!({"count": results.len(), "results": results})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

async fn interrupt(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    app.host.interrupt(&SessionId::new(id));
    StatusCode::NO_CONTENT.into_response()
}

/// Compacts a conversation now: the older part becomes a summary, and is kept for the person to read.
async fn compact(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    let session = SessionId::new(id);
    // A model given to the server (tests, embedders) writes the summary, as it answers the turns.
    let done = match &app.config.model {
        Some(model) => {
            app.host
                .compact_with(&session, model, u64::from(seshat_host::DEFAULT_CONTEXT_WINDOW))
                .await
        }
        None => app.host.compact_session(&session).await,
    };
    match done {
        Ok((pre_tokens, post_tokens)) => {
            Json(json!({"pre_tokens": pre_tokens, "post_tokens": post_tokens})).into_response()
        }
        Err(failure) => core_error(&failure),
    }
}

#[cfg(test)]
mod tests {
    use seshat_host::PermissionMode;

    use super::permission_mode;

    #[test]
    fn the_pages_modes_map_to_the_hosts() {
        assert_eq!(permission_mode("auto"), PermissionMode::Smart, "the page's default");
        assert_eq!(permission_mode("onRequest"), PermissionMode::Ask);
        assert_eq!(permission_mode("bypass"), PermissionMode::Autonomous);
        assert_eq!(permission_mode("full"), PermissionMode::Full);
        assert_eq!(permission_mode("plan"), PermissionMode::ReadOnly);
        assert_eq!(permission_mode(""), PermissionMode::Ask, "an unknown word asks");
    }
}
