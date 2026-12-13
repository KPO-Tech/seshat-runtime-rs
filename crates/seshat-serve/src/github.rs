//! GitHub's routes (22.1a, 22.1c, 22.2): connecting an account (the device flow, or a pasted token), disconnecting it,
//! where the app is installed, the repository of a project and what the panel reads of it. No answer holds a GitHub token, and none is a 401: the page would take it for the end of
//! its own session.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_host::{CancellationToken, GitHubAgentAccess, GitHubCode, GitHubError, GitHubPullCandidate, GitHubRead};

use crate::app::Shared;

/// The routes of this module.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/github/account", get(account).delete(disconnect))
        .route("/github/sign-in", post(start).delete(stop))
        .route("/github/token", put(token))
        .route("/github/agent", put(agent))
        .route("/github/installations", get(installations))
        .route("/github/projects/{id}/repository", get(repository))
        .route("/github/projects/{id}/branches", get(branches))
        .route("/github/projects/{id}/read", post(read))
        .route("/pulls/track", post(track))
}

/// The sign-in under way: one at a time.
#[derive(Default)]
pub(crate) struct SignIn {
    waiting: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// Tells one sign-in's end from a later one.
    number: u64,
    progress: Progress,
}

#[derive(Default)]
enum Progress {
    #[default]
    Idle,
    Pending {
        code: GitHubCode,
        cancel: CancellationToken,
    },
    Failed(GitHubError),
}

impl SignIn {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        // Each update is one assignment: a poisoned lock holds consistent data.
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes `state`, stopping the wait it replaces; the number of the new state.
    fn replace(&self, state: Progress) -> u64 {
        let mut waiting = self.lock();
        if let Progress::Pending { cancel, .. } = std::mem::replace(&mut waiting.progress, state) {
            cancel.cancel();
        }
        waiting.number += 1;
        waiting.number
    }

    /// Ends the sign-in `number`, unless another took its place.
    fn ended(&self, number: u64, state: Progress) {
        let mut waiting = self.lock();
        if waiting.number == number {
            waiting.progress = state;
        }
    }

    fn json(&self) -> Value {
        match &self.lock().progress {
            Progress::Idle => Value::Null,
            Progress::Pending { code, .. } => pending_json(code),
            Progress::Failed(failure) => json!({
                "status": "failed", "kind": failure.kind(), "error": failure.to_string(),
            }),
        }
    }
}

fn pending_json(code: &GitHubCode) -> Value {
    json!({
        "status": "pending",
        "user_code": code.user_code,
        "verification_url": code.verification_url,
        "expires_at": code.expires_at,
    })
}

/// A failure as the page reads it: a status that is never 401, the words and the kind.
fn failed(failure: &GitHubError) -> Response {
    let status = match failure {
        GitHubError::Invalid(_) => StatusCode::BAD_REQUEST,
        GitHubError::Forbidden(_) | GitHubError::Blocked(_) => StatusCode::FORBIDDEN,
        GitHubError::NotFound(_) | GitHubError::NoRepository(_) => StatusCode::NOT_FOUND,
        GitHubError::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
        GitHubError::SignIn(_) | GitHubError::Network(_) | GitHubError::Unexpected { .. } => StatusCode::BAD_GATEWAY,
        GitHubError::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
        // Signed out, the connection ended, the token refused, no app, cancelled: the state does not allow it.
        _ => StatusCode::CONFLICT,
    };
    let mut body = json!({"error": failure.to_string(), "kind": failure.kind()});
    if let GitHubError::RateLimited { until } = failure {
        body["retry_at"] = json!(until);
    }
    (status, Json(body)).into_response()
}

async fn account(State(app): State<Shared>) -> Response {
    let github = app.host.github();
    match github
        .account()
        .and_then(|account| Ok((account, github.agent_access()?)))
    {
        Ok((account, agent)) => Json(json!({
            "configured": github.app().is_some(),
            "account": account,
            "agent": agent,
            "sign_in": app.github.json(),
        }))
        .into_response(),
        Err(failure) => failed(&failure),
    }
}

#[derive(Deserialize)]
struct Agent {
    access: GitHubAgentAccess,
}

/// What the agent may do with the account; what serves it is started or stopped before the answer.
async fn agent(State(app): State<Shared>, Json(body): Json<Agent>) -> Response {
    match app.host.github().set_agent_access(body.access).await {
        Ok(()) => Json(json!({"agent": body.access})).into_response(),
        Err(failure) => failed(&failure),
    }
}

/// Starts the device flow, answers the code, and waits for GitHub in the background.
async fn start(State(app): State<Shared>) -> Response {
    let code = match app.host.github().start_sign_in().await {
        Ok(code) => code,
        Err(failure) => return failed(&failure),
    };
    let answer = pending_json(&code);
    let cancel = CancellationToken::new();
    let number = app.github.replace(Progress::Pending {
        code: code.clone(),
        cancel: cancel.clone(),
    });
    let app = Arc::clone(&app);
    tokio::spawn(async move {
        let state = match app.host.github().finish_sign_in(&code, &cancel).await {
            Ok(_) | Err(GitHubError::Cancelled) => Progress::Idle,
            Err(failure) => Progress::Failed(failure),
        };
        app.github.ended(number, state);
    });
    Json(answer).into_response()
}

async fn stop(State(app): State<Shared>) -> StatusCode {
    app.github.replace(Progress::Idle);
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct Pasted {
    #[serde(default)]
    token: String,
}

async fn token(State(app): State<Shared>, Json(body): Json<Pasted>) -> Response {
    match app.host.github().sign_in_with_token(&body.token).await {
        Ok(account) => {
            app.github.replace(Progress::Idle);
            Json(account).into_response()
        }
        Err(failure) => failed(&failure),
    }
}

async fn disconnect(State(app): State<Shared>) -> Response {
    app.github.replace(Progress::Idle);
    match app.host.github().sign_out().await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(failure) => failed(&failure),
    }
}

/// Where the app is installed and which projects that covers; for an account connected with a token, only that it
/// has no installation.
async fn installations(State(app): State<Shared>) -> Response {
    // A page that goes away drops this future, and with it the requests.
    let found = match app.host.github().installations(&CancellationToken::new()).await {
        Ok(Some(found)) => found,
        Ok(None) => {
            return Json(json!({"app": false, "installations": [], "truncated": false, "projects": []}))
                .into_response();
        }
        Err(failure) => return failed(&failure),
    };
    match app.host.github().project_access(&found).await {
        Ok(projects) => Json(json!({
            "app": true,
            "install_url": found.install_url,
            "installations": found.items,
            "truncated": found.truncated,
            "projects": projects,
        }))
        .into_response(),
        Err(failure) => failed(&failure),
    }
}

async fn repository(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    // A page that goes away drops this future, and with it the requests.
    match app
        .host
        .github()
        .project_repository(&id, &CancellationToken::new())
        .await
    {
        Ok(repository) => Json(repository).into_response(),
        Err(failure) => failed(&failure),
    }
}

#[derive(Deserialize)]
struct Followed {
    #[serde(default)]
    candidates: Vec<GitHubPullCandidate>,
}

/// The pull requests a conversation's agent opened, for its Changes card.
async fn track(State(app): State<Shared>, Json(body): Json<Followed>) -> Response {
    match app
        .host
        .github()
        .track_pulls(&body.candidates, &CancellationToken::new())
        .await
    {
        Ok(answer) => Json(answer).into_response(),
        Err(failure) => failed(&failure),
    }
}

/// One question of the panel about a project's repository.
async fn read(State(app): State<Shared>, Path(id): Path<String>, Json(what): Json<GitHubRead>) -> Response {
    // A page that goes away drops this future, and with it the requests.
    match app.host.github().read(&id, &what, &CancellationToken::new()).await {
        Ok(answer) => Json(answer).into_response(),
        Err(failure) => failed(&failure),
    }
}

async fn branches(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    match app.host.github().branches(&id, &CancellationToken::new()).await {
        Ok(page) => Json(json!({"branches": page.items, "truncated": page.truncated})).into_response(),
        Err(failure) => failed(&failure),
    }
}
