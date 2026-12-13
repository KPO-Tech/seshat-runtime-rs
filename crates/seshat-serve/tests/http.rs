//! The server on a real port, read the way the frontend reads it (`streamTransport.ts`): a chat, an approval, a question,
//! an interrupt, the sessions, the token and the origins.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::{ForgeFuture, Host, NewPullRequest, PullRequest, PullRequestState, PullRequests};
use seshat_model_api::{Model, ScriptedModel, Turn};
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "test-token-123";

struct Server {
    base: String,
    client: EgressClient,
    host: Arc<Host>,
    dir: tempfile::TempDir,
}

/// A forge that accepts everything, for the runs that open a pull request.
struct Forge;

impl PullRequests for Forge {
    fn create<'a>(&'a self, _dir: &'a std::path::Path, _request: &'a NewPullRequest) -> ForgeFuture<'a, PullRequest> {
        Box::pin(async { Ok(PullRequest::new(3, "https://example.test/o/r/pull/3")) })
    }
    fn merge<'a>(&'a self, _dir: &'a std::path::Path, _number: u64) -> ForgeFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn state<'a>(&'a self, _dir: &'a std::path::Path, _number: u64) -> ForgeFuture<'a, PullRequestState> {
        Box::pin(async { Ok(PullRequestState::Open) })
    }
}

/// A repository in `folder` with one commit and a bare remote beside it: what a run that opens a pull request needs.
fn init_repo(folder: &std::path::Path) {
    let git = |dir: &std::path::Path, args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "")
            .env("GIT_CONFIG_SYSTEM", "")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(folder, &["init", "-q", "-b", "main"]);
    git(folder, &["config", "user.name", "Test"]);
    git(folder, &["config", "user.email", "test@example.test"]);
    git(folder, &["config", "commit.gpgsign", "false"]);
    std::fs::write(folder.join("README.md"), "demo\n").unwrap();
    git(folder, &["add", "-A"]);
    git(folder, &["commit", "-q", "-m", "first"]);
    let remote = folder.parent().unwrap().join("remote.git");
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "-q", "--bare", "-b", "main"]);
    git(folder, &["remote", "add", "origin", &remote.display().to_string()]);
}

async fn start(model: Option<Arc<dyn Model>>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        Host::open(dir.path().join("data"))
            .unwrap()
            .with_pull_requests(Arc::new(Forge)),
    );
    let mut config = ServeConfig::new(TOKEN);
    if let Some(model) = model {
        config = config.with_model(model);
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(Arc::clone(&host), listener, config, std::future::pending()));
    Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
        host,
        dir,
    }
}

fn scripted(turns: Vec<Turn>) -> Arc<dyn Model> {
    Arc::new(ScriptedModel::new(turns))
}

impl Server {
    async fn send(&self, method: Method, path: &str, token: Option<&str>, body: Option<&Value>) -> Response {
        let mut request = self.client.request(method, &format!("{}{path}", self.base));
        if let Some(token) = token {
            request = request.header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
            );
        }
        if let Some(body) = body {
            request = request
                .header(
                    reqwest::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )
                .body(body.to_string());
        }
        request.timeout(Duration::from_secs(20)).send().await.unwrap()
    }

    async fn get(&self, path: &str) -> Response {
        self.send(Method::GET, path, Some(TOKEN), None).await
    }

    async fn post(&self, path: &str, body: &Value) -> Response {
        self.send(Method::POST, path, Some(TOKEN), Some(body)).await
    }

    async fn json(&self, response: Response) -> Value {
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
    }
}

/// One frame as the page's parser sees it: the event name ("" for none) and the data.
#[derive(Debug, Clone)]
struct Frame {
    event: String,
    data: Value,
}

/// Reads a stream the way `consumeBrowserStream` does, a frame at a time.
struct Reader {
    response: Response,
    buffer: String,
    event: String,
}

impl Reader {
    fn new(response: Response) -> Self {
        Self {
            response,
            buffer: String::new(),
            event: String::new(),
        }
    }

    async fn next(&mut self) -> Option<Frame> {
        loop {
            while let Some(at) = self.buffer.find('\n') {
                let line: String = self.buffer.drain(..=at).collect();
                let line = line.trim_end_matches('\n');
                if let Some(name) = line.strip_prefix("event: ") {
                    name.trim().clone_into(&mut self.event);
                } else if line.is_empty() {
                    self.event.clear();
                } else if let Some(raw) = line.strip_prefix("data: ")
                    && let Ok(data) = serde_json::from_str::<Value>(raw.trim())
                {
                    return Some(Frame {
                        event: self.event.clone(),
                        data,
                    });
                }
            }
            let chunk = tokio::time::timeout(Duration::from_secs(20), self.response.chunk())
                .await
                .expect("the stream went quiet")
                .unwrap()?;
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }

    /// Frames until `stop` takes one (included).
    async fn until(&mut self, mut stop: impl FnMut(&Frame) -> bool) -> Vec<Frame> {
        let mut seen = Vec::new();
        while let Some(frame) = self.next().await {
            let last = stop(&frame);
            seen.push(frame);
            if last {
                return seen;
            }
        }
        panic!("the stream ended before the frame came: {seen:#?}");
    }

    async fn all(&mut self) -> Vec<Frame> {
        let mut seen = Vec::new();
        while let Some(frame) = self.next().await {
            seen.push(frame);
        }
        seen
    }
}

fn runtime<'a>(frames: &'a [Frame], kind: &str) -> Vec<&'a Value> {
    frames
        .iter()
        .filter(|f| f.event == "runtime" && f.data["type"] == kind)
        .map(|f| &f.data)
        .collect()
}

#[tokio::test]
async fn only_health_is_open_and_the_local_session_hands_the_token_to_whoever_shows_the_proof() {
    let server = start(None).await;
    assert_eq!(
        server.send(Method::GET, "/health", None, None).await.status(),
        StatusCode::OK
    );
    for token in [None, Some("wrong")] {
        let refused = server.send(Method::GET, "/api/v1/sessions", token, None).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(server.get("/api/v1/sessions").await.status(), StatusCode::OK);

    let mut request = server
        .client
        .post(&format!("{}/api/v1/auth/local-session", server.base));
    assert_eq!(request.send_status().await, StatusCode::UNAUTHORIZED, "no proof");
    request = server
        .client
        .post(&format!("{}/api/v1/auth/local-session", server.base))
        .header(
            HeaderName::from_static("x-seshat-local-proof"),
            HeaderValue::from_static(TOKEN),
        );
    let session: Value = serde_json::from_slice(&request.send().await.unwrap().bytes().await.unwrap()).unwrap();
    assert_eq!(session["token"], TOKEN);
    assert_eq!(session["user"]["id"], "local");
    let me = server.json(server.get("/api/v1/auth/me").await).await;
    assert_eq!(me["user"]["id"], "local");
}

/// `send().await` for a request whose body is not needed: the status.
trait SendStatus {
    async fn send_status(self) -> StatusCode;
}

impl SendStatus for seshat_core_egress::EgressRequest {
    async fn send_status(self) -> StatusCode {
        self.send().await.unwrap().status()
    }
}

#[tokio::test]
async fn a_chat_streams_blocks_and_events_then_done_with_the_messages_and_the_session_is_there() {
    let server = start(Some(scripted(vec![Turn::text("Hello there.")]))).await;
    let response = server
        .post(
            "/api/v1/query/stream",
            &json!({"prompt": "Please say hello", "session_id": "", "permission_mode": "onRequest"}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-sse-version"], "1");
    assert!(
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let frames = Reader::new(response).all().await;

    let kinds: Vec<String> = frames
        .iter()
        .map(|f| match f.event.as_str() {
            "" => f.data["type"].as_str().unwrap().to_owned(),
            "runtime" => format!("runtime:{}", f.data["type"].as_str().unwrap()),
            other => other.to_owned(),
        })
        .collect();
    assert_eq!(
        kinds.first().map(String::as_str),
        Some("runtime:turn.started"),
        "{kinds:?}"
    );
    assert!(kinds.contains(&"session_titled".to_owned()));
    assert!(kinds.contains(&"content_block_delta".to_owned()) && kinds.contains(&"message_stop".to_owned()));
    assert_eq!(
        kinds.last().map(String::as_str),
        Some("done"),
        "the last frame is done: {kinds:?}"
    );

    let session = frames[0].data["session_id"].as_str().unwrap().to_owned();
    let title = frames.iter().find(|f| f.event == "session_titled").unwrap();
    assert_eq!(title.data["title"], "Say hello");
    let done = &frames.last().unwrap().data;
    assert_eq!(done["stop_reason"], "end_turn");
    let messages = done["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(
        messages[0],
        json!({"role": "user", "content": [{"type": "text", "text": "Please say hello"}]})
    );
    assert_eq!(messages[1]["content"][0]["text"], "Hello there.");

    // The session is listed, read, renamed, found by its title and deleted.
    let list = server.json(server.get("/api/v1/sessions").await).await;
    assert_eq!(list["sessions"][0]["session_id"], session.as_str());
    assert_eq!(list["sessions"][0]["title"], "Say hello");
    assert!(
        list["sessions"][0]["created_at"].as_u64().unwrap() > 1_700_000_000,
        "seconds, not milliseconds"
    );
    let detail = server
        .json(server.get(&format!("/api/v1/sessions/{session}")).await)
        .await;
    assert_eq!(detail["messages"].as_array().unwrap().len(), 2);
    assert_eq!(detail["user_id"], "local");

    let patched = server
        .send(
            Method::PATCH,
            &format!("/api/v1/sessions/{session}"),
            Some(TOKEN),
            Some(&json!({"title": "Greetings"})),
        )
        .await;
    assert_eq!(server.json(patched).await["title"], "Greetings");
    let found = server.json(server.get("/api/v1/sessions/search?q=greet").await).await;
    assert_eq!(
        (found["count"].as_u64(), found["results"][0]["session_id"].as_str()),
        (Some(1), Some(session.as_str()))
    );
    assert_eq!(
        server.get("/api/v1/sessions/search?q=nothing").await.status(),
        StatusCode::OK
    );

    let deleted = server
        .send(
            Method::DELETE,
            &format!("/api/v1/sessions/{session}"),
            Some(TOKEN),
            None,
        )
        .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        server.get(&format!("/api/v1/sessions/{session}")).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_change_is_asked_through_the_stream_and_answered_by_tool_use_id() {
    let server = start(Some(scripted(vec![
        Turn::tool_call("call-1", "write_file", json!({"path": "out.txt", "content": "hi\n"})),
        Turn::text("Written."),
    ])))
    .await;
    let response = server
        .post(
            "/api/v1/query/stream",
            &json!({"prompt": "write it", "permission_mode": "onRequest"}),
        )
        .await;
    let mut reader = Reader::new(response);
    let seen = reader
        .until(|f| f.event == "runtime" && f.data["type"] == "tool.permission_required")
        .await;
    let session = seen[0].data["session_id"].as_str().unwrap().to_owned();
    let request = &seen.last().unwrap().data["permission_request"];
    assert_eq!(request["tool_use_id"], "call-1");
    assert_eq!(request["tool_name"], "write_file");
    let file = server
        .host
        .workspace()
        .session_dir(&seshat_agent_loop::session::SessionId::new(&session))
        .unwrap()
        .join("out.txt");
    assert!(!file.exists(), "nothing is written before the answer");

    let unknown = server
        .post("/api/v1/permissions/call-404", &json!({"approved": true}))
        .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let answered = server
        .post(
            "/api/v1/permissions/call-1",
            &json!({"approved": true, "remember": false, "session_id": session}),
        )
        .await;
    assert_eq!(answered.status(), StatusCode::OK);

    let rest = reader.all().await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hi\n");
    let progress = runtime(&rest, "tool.progress");
    assert!(
        progress.iter().any(|p| p["tool_progress"]["stage"] == "completed"),
        "{progress:?}"
    );
    assert_eq!(rest.last().unwrap().event, "done");
}

#[tokio::test]
async fn a_refusal_reaches_the_model_and_the_turn_goes_on() {
    let server = start(Some(scripted(vec![
        Turn::tool_call("call-1", "write_file", json!({"path": "out.txt", "content": "x"})),
        Turn::text("Understood."),
    ])))
    .await;
    let mut reader = Reader::new(
        server
            .post("/api/v1/query/stream", &json!({"prompt": "write it"}))
            .await,
    );
    reader
        .until(|f| f.event == "runtime" && f.data["type"] == "tool.permission_required")
        .await;
    server
        .post(
            "/api/v1/permissions/call-1",
            &json!({"approved": false, "reason": "not now"}),
        )
        .await;
    let rest = reader.all().await;
    let failed = runtime(&rest, "tool.progress")
        .into_iter()
        .find(|p| p["tool_progress"]["stage"] == "failed")
        .expect("the refused call failed");
    assert!(
        failed["tool_progress"]["metadata"]["content"]
            .as_str()
            .unwrap()
            .contains("not now")
    );
    assert_eq!(rest.last().unwrap().event, "done");
}

#[tokio::test]
async fn questions_are_prompts_answered_one_by_one_and_the_model_gets_them_together() {
    let questions = json!({"questions": [
        {"question": "Which city?", "header": "City", "options": [{"label": "Lyon", "description": "France"}, {"label": "Turin", "description": "Italy"}]},
        {"question": "How long?", "header": "Days", "options": [{"label": "2 days", "description": "a weekend"}, {"label": "5 days", "description": "a week"}]},
    ]});
    let server = start(Some(scripted(vec![
        Turn::tool_call("call-1", "ask_user_question", questions),
        Turn::text("Planned."),
    ])))
    .await;
    let mut reader = Reader::new(
        server
            .post("/api/v1/query/stream", &json!({"prompt": "plan a trip"}))
            .await,
    );
    let mut prompts = Vec::new();
    while prompts.len() < 2 {
        let frames = reader
            .until(|f| f.event == "runtime" && f.data["type"] == "prompt.request")
            .await;
        prompts.push(frames.last().unwrap().data["prompt_request"].clone());
    }
    let first = prompts[0]["metadata"]["prompt_id"].as_str().unwrap().to_owned();
    let second = prompts[1]["metadata"]["prompt_id"].as_str().unwrap().to_owned();
    assert_eq!(prompts[0]["message"], "Which city?");
    assert_ne!(first, second);

    let waiting = server
        .post(&format!("/api/v1/prompts/{first}"), &json!({"value": "Turin"}))
        .await;
    assert_eq!(server.json(waiting).await["waiting"], true, "one answer is not enough");
    server
        .post(&format!("/api/v1/prompts/{second}"), &json!({"value": "5 days"}))
        .await;

    let rest = reader.all().await;
    let result = runtime(&rest, "tool.progress")
        .into_iter()
        .find(|p| p["tool_progress"]["stage"] == "completed")
        .expect("the question tool answered");
    let text = result["tool_progress"]["metadata"]["content"].as_str().unwrap();
    assert!(text.contains("Turin") && text.contains("5 days"), "{text}");
    assert_eq!(rest.last().unwrap().event, "done");
    assert_eq!(
        server
            .post("/api/v1/prompts/nothing.1", &json!({"value": "x"}))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn an_interrupt_ends_the_turn_and_a_dropped_page_stops_a_turn_that_waits_for_it() {
    let server = start(Some(scripted(vec![
        Turn::tool_call("call-1", "write_file", json!({"path": "out.txt", "content": "x"})),
        Turn::tool_call("call-2", "write_file", json!({"path": "out.txt", "content": "x"})),
    ])))
    .await;
    let mut reader = Reader::new(
        server
            .post("/api/v1/query/stream", &json!({"prompt": "write it"}))
            .await,
    );
    let seen = reader
        .until(|f| f.event == "runtime" && f.data["type"] == "tool.permission_required")
        .await;
    let session = seen[0].data["session_id"].as_str().unwrap().to_owned();
    let stopped = server
        .post(&format!("/api/v1/sessions/{session}/interrupt"), &json!({}))
        .await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    let rest = reader.all().await;
    let completed = runtime(&rest, "turn.completed");
    assert_eq!(completed[0]["stop_reason"], "cancelled", "{rest:?}");
    assert!(
        server
            .host
            .running_turn(&seshat_agent_loop::session::SessionId::new(&session))
            .is_none()
    );

    // The page goes away while the turn waits for an answer: the turn is stopped, not left hanging.
    let model = scripted(vec![Turn::tool_call(
        "call-9",
        "write_file",
        json!({"path": "o.txt", "content": "x"}),
    )]);
    let server = start(Some(model)).await;
    let mut reader = Reader::new(
        server
            .post("/api/v1/query/stream", &json!({"prompt": "write it"}))
            .await,
    );
    let seen = reader
        .until(|f| f.event == "runtime" && f.data["type"] == "tool.permission_required")
        .await;
    let session = seshat_agent_loop::session::SessionId::new(seen[0].data["session_id"].as_str().unwrap());
    drop(reader);
    for _ in 0..100 {
        if server.host.running_turn(&session).is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the turn kept running after its page went away");
}

#[tokio::test]
async fn a_turn_goes_on_when_its_page_goes_away_and_its_answer_is_in_the_session() {
    // The model takes a moment; the page leaves meanwhile (a closed window, a reload, a dropped connection).
    let slow = Turn::new()
        .delay(Duration::from_millis(600))
        .event(seshat_core_types::Event::MessageFinished {
            message: seshat_core_types::Message::assistant("The answer after the page left."),
            stop_reason: seshat_core_types::StopReason::EndTurn,
            usage: seshat_core_types::Usage::default(),
        });
    let server = start(Some(scripted(vec![slow]))).await;
    let mut reader = Reader::new(
        server
            .post("/api/v1/query/stream", &json!({"prompt": "take your time"}))
            .await,
    );
    let seen = reader
        .until(|f| f.event == "runtime" && f.data["type"] == "turn.started")
        .await;
    let id = seen[0].data["session_id"].as_str().unwrap().to_owned();
    let session = seshat_agent_loop::session::SessionId::new(&id);
    drop(reader);
    // The turn is not stopped by the page leaving: it ends by itself.
    let mut ended = false;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if server.host.running_turn(&session).is_none() {
            ended = true;
            break;
        }
    }
    assert!(ended, "the turn never ended");
    let detail = server.json(server.get(&format!("/api/v1/sessions/{id}")).await).await;
    let text = detail["messages"].to_string();
    assert!(text.contains("The answer after the page left."), "{text}");
    assert!(
        !text.contains("[The previous turn"),
        "a turn that was not interrupted leaves no note: {text}"
    );
}

#[tokio::test]
async fn why_the_last_turn_ended_is_kept_with_the_session_for_the_page_to_say_after_a_restart() {
    // Calls to a tool that does not exist are answered with an error and the run goes on: only the limit ends the turn.
    let mut turns: Vec<Turn> = (0..5)
        .map(|n| Turn::tool_call(format!("c{n}"), "no_such_tool", json!({"n": n})))
        .collect();
    turns.push(Turn::text("Done."));
    let server = start(Some(scripted(turns))).await;
    let saved = server
        .send(
            Method::PUT,
            "/api/v1/users/me/preferences",
            Some(TOKEN),
            Some(&json!({"max_turns": 2})),
        )
        .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let mut reader = Reader::new(
        server
            .post(
                "/api/v1/query/stream",
                &json!({"prompt": "go", "permission_mode": "bypass"}),
            )
            .await,
    );
    let frames = reader.all().await;
    let session = frames
        .iter()
        .find_map(|f| f.data["session_id"].as_str().map(str::to_owned))
        .unwrap();
    // The turn ended on the limit, and the session says so: the page shows it again when it reloads.
    let detail = server
        .json(server.get(&format!("/api/v1/sessions/{session}")).await)
        .await;
    assert_eq!(detail["last_stop_reason"], "max_turns", "{detail}");
    assert_eq!(detail["running"], false);
}

#[tokio::test]
async fn a_request_that_cannot_start_is_an_error_frame_with_a_kind_and_bad_input_is_refused() {
    let server = start(None).await;
    let frames = Reader::new(server.post("/api/v1/query/stream", &json!({"prompt": "hello"})).await)
        .all()
        .await;
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].event, "error");
    assert!(
        frames[0].data["error"].as_str().unwrap().contains("no model is chosen"),
        "{:?}",
        frames[0]
    );
    assert_eq!(frames[0].data["error_kind"], "invalid_request");
    assert_eq!(frames[0].data["retryable"], false);

    let empty = server.post("/api/v1/query/stream", &json!({"prompt": "  "})).await;
    assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
    assert_eq!(server.json(empty).await["error"], "prompt is required");
    let huge = server
        .post("/api/v1/query/stream", &json!({"prompt": "x".repeat(131_073)}))
        .await;
    assert_eq!(huge.status(), StatusCode::BAD_REQUEST);
    let compact = server.post("/api/v1/sessions/session-1/compact", &json!({})).await;
    // Compaction on demand exists now (17.8): with no model chosen it is refused with a reason, not "not implemented".
    assert_eq!(compact.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn only_the_desktops_and_the_local_origins_may_call_the_server() {
    let server = start(None).await;
    let preflight = |origin: &'static str| {
        server
            .client
            .request(Method::OPTIONS, &format!("{}/api/v1/query/stream", server.base))
            .header(HeaderName::from_static("origin"), HeaderValue::from_static(origin))
            .header(
                HeaderName::from_static("access-control-request-method"),
                HeaderValue::from_static("POST"),
            )
            .header(
                HeaderName::from_static("access-control-request-headers"),
                HeaderValue::from_static("authorization,content-type"),
            )
    };
    for origin in [
        "http://localhost:5173",
        "http://127.0.0.1:8090",
        "tauri://localhost",
        "http://tauri.localhost",
    ] {
        let response = preflight(origin).send().await.unwrap();
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-origin")
                .map(|v| v.to_str().unwrap()),
            Some(origin),
            "{origin}"
        );
    }
    for origin in [
        "https://evil.example",
        "http://localhost.evil.example",
        "http://127.0.0.1.evil.example",
    ] {
        let response = preflight(origin).send().await.unwrap();
        assert!(
            response.headers().get("access-control-allow-origin").is_none(),
            "{origin} must not be allowed"
        );
    }
}

#[tokio::test]
async fn a_model_that_fails_ends_the_stream_with_its_error_and_kind() {
    let server = start(Some(scripted(vec![Turn::new().error(
        seshat_core_types::ErrorKind::Auth,
        "HTTP 403 Forbidden: This model is not available in your subscription tier",
    )])))
    .await;
    let response = server
        .post("/api/v1/query/stream", &json!({"prompt": "hello", "session_id": ""}))
        .await;
    let frames = tokio::time::timeout(Duration::from_secs(10), Reader::new(response).all())
        .await
        .expect("the stream ends after the error, it does not wait for a `done`");
    let last = frames.last().unwrap();
    assert_eq!(
        last.event,
        "error",
        "{:?}",
        frames.iter().map(|f| &f.event).collect::<Vec<_>>()
    );
    assert_eq!(last.data["error_kind"], "access");
    assert!(
        last.data["error"].as_str().unwrap().contains("subscription tier"),
        "{}",
        last.data
    );
}

#[tokio::test]
async fn a_session_put_in_a_project_folder_keeps_it_and_the_same_folder_is_one_project() {
    // What Studio's Projects page reads (14.9g1): a session's `project_path`, set by a `PATCH`, listed, kept.
    let server = start(None).await;
    let folder = server.dir.path().join("My Project");
    std::fs::create_dir(&folder).unwrap();
    let new_session = || async {
        let created = server.post("/api/v1/sessions", &json!({})).await;
        assert_eq!(created.status(), StatusCode::CREATED);
        server.json(created).await["session_id"].as_str().unwrap().to_owned()
    };
    let patch = |id: String, path: String| {
        let server = &server;
        async move {
            server
                .send(
                    Method::PATCH,
                    &format!("/api/v1/sessions/{id}"),
                    Some(TOKEN),
                    Some(&json!({"project_path": path})),
                )
                .await
        }
    };

    let first = new_session().await;
    let written = format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR);
    let patched = patch(first.clone(), written).await;
    assert_eq!(patched.status(), StatusCode::OK);
    let shown = server.json(patched).await["project_path"].as_str().unwrap().to_owned();
    assert!(
        shown.ends_with("My Project") && !shown.starts_with(r"\?\"),
        "the folder as the person knows it: {shown}"
    );

    // The same folder written another way is the same project: another case where the disk ignores it.
    let second = new_session().await;
    let other = if cfg!(windows) {
        folder.display().to_string().to_uppercase()
    } else {
        folder.display().to_string()
    };
    let again = server.json(patch(second.clone(), other).await).await;
    assert_eq!(again["project_path"].as_str(), Some(shown.as_str()));
    assert_eq!(server.host.projects().list().unwrap().len(), 1);

    let list = server.json(server.get("/api/v1/sessions").await).await;
    let paths: Vec<&str> = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["project_path"].as_str())
        .collect();
    assert_eq!(paths, [shown.as_str(), shown.as_str()]);

    // A path that is no folder is refused, not kept.
    let missing = patch(first.clone(), folder.join("nowhere").display().to_string()).await;
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);

    // Taken out of the project: no `project_path` any more.
    let out = server.json(patch(second.clone(), String::new()).await).await;
    assert!(out.get("project_path").is_none(), "{out}");

    // Kept across a restart: another host on the same data reads the first session in the folder.
    let reopened = Host::open(server.dir.path().join("data")).unwrap();
    let sessions = reopened.sessions().list(None).await.unwrap();
    let kept = sessions.iter().find(|s| s.id.as_str() == first).unwrap();
    let project = reopened
        .projects()
        .get(kept.meta.project.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(project.path.display().to_string(), shown);
}

/// The brief: written whole by the person, one step back, taken back once.
async fn a_board_brief(server: &Server, board: &str) {
    let call = |method: Method, path: String, body: Option<Value>| async move {
        server
            .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
            .await
    };
    let brief = format!("{board}/brief");
    let nothing = call(Method::POST, format!("{brief}/restore"), None).await;
    assert_eq!(nothing.status(), StatusCode::NOT_FOUND);
    let wrote = call(Method::PUT, brief.clone(), Some(json!({"text": "For shops."}))).await;
    assert_eq!(wrote.status(), StatusCode::OK);
    let wrote = server.json(wrote).await;
    assert_eq!(
        (wrote["text"].clone(), wrote["written_by"].clone()),
        (json!("For shops."), json!("person"))
    );
    call(Method::PUT, brief.clone(), Some(json!({"text": "For shops and bars."}))).await;
    let shown = server.json(call(Method::GET, board.to_owned(), None).await).await;
    assert_eq!(
        (shown["brief"]["text"].clone(), shown["brief"]["previous"].clone()),
        (json!("For shops and bars."), json!("For shops."))
    );
    let back = call(Method::POST, format!("{brief}/restore"), None).await;
    assert_eq!(server.json(back).await["text"], "For shops.");
    let long = call(Method::PUT, brief.clone(), Some(json!({"text": "x".repeat(20_001)}))).await;
    assert_eq!(long.status(), StatusCode::BAD_REQUEST);
    let unknown = call(
        Method::PUT,
        "/projects/project-none/board/brief".to_owned(),
        Some(json!({"text": "x"})),
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

/// The method of working with the board: on until the person turns it off.
async fn a_board_method(server: &Server, board: &str) {
    let call = |method: Method, path: String, body: Option<Value>| async move {
        server
            .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
            .await
    };
    let shown = server.json(call(Method::GET, board.to_owned(), None).await).await;
    assert_eq!(shown["method"]["on"], true);
    assert!(
        shown["method"]["text"]
            .as_str()
            .unwrap()
            .contains("habits that usually serve")
    );
    let method = format!("{board}/method");
    let off = call(Method::PUT, method.clone(), Some(json!({"on": false}))).await;
    assert_eq!(off.status(), StatusCode::OK);
    let shown = server.json(call(Method::GET, board.to_owned(), None).await).await;
    assert_eq!(shown["method"]["on"], false);
    let unknown = call(
        Method::PUT,
        "/projects/project-none/board/method".to_owned(),
        Some(json!({"on": true})),
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

/// What a board's routes refuse; `first` is a card of it.
async fn a_board_refuses(server: &Server, board: &str, cards: &str, first: &str) {
    let call = |method: Method, path: String, body: Option<Value>| async move {
        server
            .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
            .await
    };
    // What is refused: a card without a title, an unknown column, an unknown card, an unknown project.
    for (method, path, body, status) in [
        (
            Method::POST,
            cards.to_owned(),
            Some(json!({"title": " "})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            format!("{cards}/{first}/move"),
            Some(json!({"column": "later"})),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Method::PATCH,
            format!("{cards}/card-none"),
            Some(json!({})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            format!("{cards}/card-none/move"),
            Some(json!({"column": "done"})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::DELETE,
            format!("{cards}/card-none"),
            None,
            StatusCode::NOT_FOUND,
        ),
        (
            Method::GET,
            "/projects/project-none/board".to_owned(),
            None,
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            "/projects/project-none/board/cards".to_owned(),
            Some(json!({"title": "x"})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::PATCH,
            format!("/projects/project-none/board/cards/{first}"),
            Some(json!({})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            format!("/projects/project-none/board/cards/{first}/move"),
            Some(json!({"column": "done"})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::DELETE,
            format!("/projects/project-none/board/cards/{first}"),
            None,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let refused = call(method.clone(), path.clone(), body).await;
        assert_eq!(refused.status(), status, "{method} {path}");
    }
    // No board was made for a project there is not, and it asks for the token like the rest.
    assert!(!server.dir.path().join("data/boards/project-none.json").exists());
    let unsigned = server.send(Method::GET, &format!("/api/v1{board}"), None, None).await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_projects_board_is_read_and_changed_through_its_routes() {
    let server = start(None).await;
    let folder = server.dir.path().join("planned");
    std::fs::create_dir(&folder).unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let added = server
        .post("/api/v1/projects", &json!({"path": folder.display().to_string()}))
        .await;
    let project = server.json(added).await["id"].as_str().unwrap().to_owned();
    let board = format!("/projects/{project}/board");
    let cards = format!("{board}/cards");

    let empty = call(Method::GET, board.clone(), None).await;
    assert_eq!(empty.status(), StatusCode::OK);
    let empty = server.json(empty).await;
    assert_eq!(
        (
            empty["cards"].clone(),
            empty["milestones"].clone(),
            empty["brief"].clone()
        ),
        (json!([]), json!([]), json!({"text": ""}))
    );

    let first = call(Method::POST, cards.clone(), Some(json!({"title": "The idea"}))).await;
    assert_eq!(first.status(), StatusCode::CREATED);
    let first = server.json(first).await;
    assert_eq!(
        (first["column"].clone(), first["moves"][0]["by"].clone()),
        (json!("todo"), json!("person"))
    );
    let second = call(
        Method::POST,
        cards.clone(),
        Some(json!({"title": "The study", "text": "Is it worth it?", "column": "doing", "link": "https://example.test/1"})),
    )
    .await;
    let second = server.json(second).await;
    let (first_id, second_id) = (first["id"].as_str().unwrap(), second["id"].as_str().unwrap());

    let changed = call(
        Method::PATCH,
        format!("{cards}/{second_id}"),
        Some(json!({"title": "The feasibility study", "link": ""})),
    )
    .await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = server.json(changed).await;
    assert_eq!(
        (
            changed["title"].clone(),
            changed["text"].clone(),
            changed["link"].clone()
        ),
        (json!("The feasibility study"), json!("Is it worth it?"), Value::Null)
    );

    let moved = call(
        Method::POST,
        format!("{cards}/{first_id}/move"),
        Some(json!({"column": "doing", "place": 0})),
    )
    .await;
    assert_eq!(moved.status(), StatusCode::OK);
    assert_eq!(server.json(moved).await["moves"][1]["by"], "person");
    let shown = server.json(call(Method::GET, board.clone(), None).await).await;
    assert_eq!(
        (shown["cards"][0]["title"].clone(), shown["cards"][1]["title"].clone()),
        (json!("The idea"), json!("The feasibility study"))
    );

    a_board_refuses(&server, &board, &cards, first_id).await;

    a_board_brief(&server, &board).await;
    a_board_method(&server, &board).await;

    let removed = call(Method::DELETE, format!("{cards}/{first_id}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let shown = server.json(call(Method::GET, board, None).await).await;
    assert_eq!(shown["cards"].as_array().unwrap().len(), 1);
}

/// What a board's milestone routes refuse; `id` is a milestone of it.
async fn a_board_refuses_milestones(server: &Server, milestones: &str, id: &str) {
    let call = |method: Method, path: String, body: Option<Value>| async move {
        server
            .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
            .await
    };
    // What is refused: no title, an unknown milestone, an unknown project.
    for (method, path, body, status) in [
        (
            Method::POST,
            milestones.to_owned(),
            Some(json!({"title": " "})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::PATCH,
            format!("{milestones}/milestone-none"),
            Some(json!({})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::DELETE,
            format!("{milestones}/milestone-none"),
            None,
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            "/projects/project-none/board/milestones".to_owned(),
            Some(json!({"title": "x"})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::PATCH,
            format!("/projects/project-none/board/milestones/{id}"),
            Some(json!({})),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::DELETE,
            format!("/projects/project-none/board/milestones/{id}"),
            None,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let refused = call(method.clone(), path.clone(), body).await;
        assert_eq!(refused.status(), status, "{method} {path}");
    }
    assert!(!server.dir.path().join("data/boards/project-none.json").exists());
    let unsigned = server
        .send(
            Method::POST,
            &format!("/api/v1{milestones}"),
            None,
            Some(&json!({"title": "x"})),
        )
        .await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_projects_milestones_are_added_changed_and_removed_through_its_routes() {
    let server = start(None).await;
    let folder = server.dir.path().join("staged");
    std::fs::create_dir(&folder).unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let added = server
        .post("/api/v1/projects", &json!({"path": folder.display().to_string()}))
        .await;
    let project = server.json(added).await["id"].as_str().unwrap().to_owned();
    let board = format!("/projects/{project}/board");
    let milestones = format!("{board}/milestones");

    let version = call(
        Method::POST,
        milestones.clone(),
        Some(json!({"title": "A first version", "text": "People can try it."})),
    )
    .await;
    assert_eq!(version.status(), StatusCode::CREATED);
    let version = server.json(version).await;
    let id = version["id"].as_str().unwrap().to_owned();
    assert!(version.get("reached_at").is_none());

    // A card takes it, on the way in and in a change; the board gives both.
    let card = call(
        Method::POST,
        format!("{board}/cards"),
        Some(json!({"title": "The routes", "milestone": id})),
    )
    .await;
    assert_eq!(card.status(), StatusCode::CREATED);
    let card = server.json(card).await;
    assert_eq!(card["milestone"], json!(id));
    let card_id = card["id"].as_str().unwrap().to_owned();
    let unknown = call(
        Method::PATCH,
        format!("{board}/cards/{card_id}"),
        Some(json!({"milestone": "milestone-none"})),
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);

    let reached = call(
        Method::PATCH,
        format!("{milestones}/{id}"),
        Some(json!({"title": "A version", "reached": true})),
    )
    .await;
    assert_eq!(reached.status(), StatusCode::OK);
    let reached = server.json(reached).await;
    assert_eq!(reached["title"], "A version");
    assert!(reached["reached_at"].as_u64().is_some());
    let shown = server.json(call(Method::GET, board.clone(), None).await).await;
    assert_eq!(shown["milestones"][0]["title"], "A version");
    assert_eq!(shown["cards"][0]["milestone"], json!(id));

    a_board_refuses_milestones(&server, &milestones, &id).await;

    // Removed, it leaves its cards without it.
    let removed = call(Method::DELETE, format!("{milestones}/{id}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let shown = server.json(call(Method::GET, board, None).await).await;
    assert_eq!(shown["milestones"], json!([]));
    assert!(shown["cards"][0].get("milestone").is_none());
}

#[tokio::test]
async fn projects_are_listed_with_their_sessions_added_once_changed_and_removed_only_when_empty() {
    // What Studio's Projects page reads and writes (14.9h).
    let server = start(None).await;
    let folder = server.dir.path().join("demo");
    std::fs::create_dir(&folder).unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };

    let added = call(
        Method::POST,
        "/projects".into(),
        Some(json!({"path": folder.display().to_string()})),
    )
    .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let project = server.json(added).await;
    let id = project["id"].as_str().unwrap().to_owned();
    assert_eq!(
        (
            project["name"].as_str(),
            project["session_count"].as_u64(),
            project["pinned"].as_bool()
        ),
        (Some("demo"), Some(0), Some(false))
    );
    let again = call(
        Method::POST,
        "/projects".into(),
        Some(json!({"path": format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR)})),
    )
    .await;
    assert_eq!(again.status(), StatusCode::OK, "the same folder is the same project");
    assert_eq!(server.json(again).await["id"], id.as_str());
    let nowhere = call(
        Method::POST,
        "/projects".into(),
        Some(json!({"path": folder.join("nowhere").display().to_string()})),
    )
    .await;
    assert_eq!(nowhere.status(), StatusCode::BAD_REQUEST);

    let changed = call(
        Method::PATCH,
        format!("/projects/{id}"),
        Some(json!({"name": "Demo App", "description": "Greets.", "tags": ["demo", "ts"], "color": "green", "pinned": true})),
    )
    .await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = server.json(changed).await;
    assert_eq!(
        (
            changed["name"].clone(),
            changed["tags"].clone(),
            changed["color"].clone(),
            changed["pinned"].clone()
        ),
        (json!("Demo App"), json!(["demo", "ts"]), json!("green"), json!(true))
    );
    let bad = call(Method::PATCH, format!("/projects/{id}"), Some(json!({"color": "pink"}))).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // A session in it: counted, named by its id, and the project cannot be removed.
    let session = server.json(server.post("/api/v1/sessions", &json!({})).await).await["session_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let placed = call(
        Method::PATCH,
        format!("/sessions/{session}"),
        Some(json!({"project_path": folder.display().to_string()})),
    )
    .await;
    assert_eq!(server.json(placed).await["project_id"], id.as_str());
    let list = server.json(call(Method::GET, "/projects".into(), None).await).await;
    assert_eq!(
        (list["count"].as_u64(), list["projects"][0]["session_count"].as_u64()),
        (Some(1), Some(1))
    );
    assert!(list["projects"][0]["last_active_at"].as_u64().unwrap() > 1_700_000_000);
    let refused = call(Method::DELETE, format!("/projects/{id}"), None).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert_eq!(server.json(refused).await["sessions"], 1);

    call(
        Method::PATCH,
        format!("/sessions/{session}"),
        Some(json!({"project_path": ""})),
    )
    .await;
    assert_eq!(
        call(Method::DELETE, format!("/projects/{id}"), None).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(Method::GET, format!("/projects/{id}"), None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(folder.is_dir(), "the folder is left alone");
}

#[tokio::test]
async fn a_sub_agent_is_kept_with_its_conversation_and_listed_after_the_turn() {
    // 14.15: the child's whole conversation is a session of its own, linked to the call that started it.
    let server = start(Some(scripted(vec![
        Turn::tool_call(
            "c1",
            "agent",
            json!({"type": "general-purpose", "task": "dig the logs"}),
        ),
        Turn::text("found it"),
        Turn::text("done"),
    ])))
    .await;
    let frames = Reader::new(
        server
            .post(
                "/api/v1/query/stream",
                &json!({"prompt": "ask a helper", "permission_mode": "bypass"}),
            )
            .await,
    )
    .all()
    .await;
    let session = frames[0].data["session_id"].as_str().unwrap().to_owned();
    assert_eq!(frames.last().unwrap().event, "done", "{frames:?}");

    // Kept in the background as the child ends: read until it is there.
    let mut listed = Value::Null;
    for _ in 0..50 {
        listed = server
            .json(server.get(&format!("/api/v1/sessions/{session}/subagents")).await)
            .await;
        if listed["count"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let child = &listed["subagents"][0];
    assert_eq!(
        (
            child["tool_use_id"].as_str(),
            child["agent_type"].as_str(),
            child["task"].as_str(),
            child["status"].as_str()
        ),
        (
            Some("c1"),
            Some("general-purpose"),
            Some("dig the logs"),
            Some("finished")
        ),
        "{listed}"
    );
    let id = child["session_id"].as_str().unwrap();
    let detail = server.json(server.get(&format!("/api/v1/sessions/{id}")).await).await;
    let texts: Vec<&str> = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["content"][0]["text"].as_str())
        .collect();
    assert_eq!(texts, ["dig the logs", "found it"]);

    let list = server.json(server.get("/api/v1/sessions").await).await;
    assert_eq!(
        list["sessions"].as_array().unwrap().len(),
        1,
        "the child is not in the list: {list}"
    );
    assert_eq!(
        server.get("/api/v1/sessions/nowhere/subagents").await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_projects_checks_are_found_confirmed_and_a_sessions_last_run_read() {
    // 14.20b: the person sees what the files suggest, confirms it, and reads what the host ran.
    let server = start(None).await;
    let folder = server.dir.path().join("demo");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("go.mod"), "module demo\n").unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let project = server
        .json(
            call(
                Method::POST,
                "/projects".into(),
                Some(json!({"path": folder.display().to_string()})),
            )
            .await,
        )
        .await;
    let id = project["id"].as_str().unwrap().to_owned();
    assert_eq!(project["checks"], Value::Null);

    let checks = server
        .json(call(Method::GET, format!("/projects/{id}/checks"), None).await)
        .await;
    assert_eq!(checks["confirmed"], Value::Null, "not confirmed yet");
    assert_eq!(checks["found"][1], json!({"name": "test", "command": "go test ./..."}));

    let confirmed = call(
        Method::PATCH,
        format!("/projects/{id}"),
        Some(json!({"checks": [{"name": " test ", "command": "go test ./..."}]})),
    )
    .await;
    assert_eq!(confirmed.status(), StatusCode::OK);
    assert_eq!(
        server.json(confirmed).await["checks"],
        json!([{"name": "test", "command": "go test ./..."}])
    );
    let checks = server
        .json(call(Method::GET, format!("/projects/{id}/checks"), None).await)
        .await;
    assert_eq!(
        checks["confirmed"],
        json!([{"name": "test", "command": "go test ./..."}])
    );
    let refused = call(
        Method::PATCH,
        format!("/projects/{id}"),
        Some(json!({"checks": [{"name": "test", "command": " "}]})),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        call(Method::GET, "/projects/nope/checks".into(), None).await.status(),
        StatusCode::NOT_FOUND
    );

    let session = server.json(server.post("/api/v1/sessions", &json!({})).await).await["session_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let last = server
        .json(call(Method::GET, format!("/sessions/{session}/checks"), None).await)
        .await;
    assert_eq!(last, json!({"run": null, "passed": null}), "never ran");
    let reviews = server
        .json(call(Method::GET, format!("/sessions/{session}/reviews"), None).await)
        .await;
    assert_eq!(reviews, json!({"reviews": [], "count": 0}), "no verdict yet (14.20c)");
    assert_eq!(
        call(Method::GET, "/sessions/nope/reviews".into(), None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(Method::GET, "/sessions/nope/checks".into(), None).await.status(),
        StatusCode::NOT_FOUND
    );
}

/// The run once it reaches `state`, read every 25 ms for at most 5 s.
async fn run_reaching(server: &Server, run_id: &str, state: &str) -> Value {
    for _ in 0..200 {
        let path = format!("/api/v1/runs/{run_id}");
        let run = server
            .json(server.send(Method::GET, &path, Some(TOKEN), None).await)
            .await;
        if run["state"] == state {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the run never reached `{state}`");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One run told end to end: its plan, its push, its merge and how each is read.
async fn a_workflow_run_is_started_waits_at_its_plan_goes_on_and_is_read() {
    // 14.20d: the routes of a run; the steps' turns come from the scripted model.
    let server = start(Some(scripted(vec![
        Turn::tool_call("p", "submit_plan", json!({"slug": "greet", "content": "1. Say hello"})),
        Turn::text("Planned."),
        Turn::text("Built."),
        Turn::tool_call(
            "v",
            "submit_review",
            json!({"decision": "approve", "plan_version": 1, "summary": "Done.", "judged": ["the diff"]}),
        ),
        Turn::text("Reviewed."),
    ])))
    .await;
    let folder = server.dir.path().join("demo");
    std::fs::create_dir(&folder).unwrap();
    init_repo(&folder);
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let project = server
        .json(
            call(
                Method::POST,
                "/projects".into(),
                Some(json!({"path": folder.display().to_string()})),
            )
            .await,
        )
        .await;
    let project_id = project["id"].as_str().unwrap().to_owned();

    let workflows = server.json(call(Method::GET, "/workflows".into(), None).await).await;
    assert_eq!(workflows["workflows"][0]["id"], "idea_to_pr");
    assert_eq!(workflows["workflows"][0]["steps"][3]["preset"], "reviewer");
    // 14.20e3: what the Workflows page draws: the lines, the icon, what each step is told and ends on.
    assert_eq!(workflows["workflows"][0]["icon"], "idea");
    assert_eq!(workflows["workflows"][0]["edges"][5]["kind"], "changes");
    assert_eq!(workflows["workflows"][0]["edges"][0]["gate"], "plan_approval");
    assert_eq!(workflows["workflows"][0]["steps"][3]["ends"], "verdict_submitted");
    assert!(
        workflows["workflows"][0]["steps"][3]["prompt"]
            .as_str()
            .is_some_and(|p| !p.is_empty())
    );

    let refused = call(
        Method::POST,
        "/runs".into(),
        Some(json!({"workflow": "idea_to_pr", "text": "Greet."})),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "a run needs a project");
    let started = call(
        Method::POST,
        "/runs".into(),
        Some(
            json!({"workflow": "idea_to_pr", "text": "Greet.", "project_id": project_id, "permission_mode": "bypass"}),
        ),
    )
    .await;
    assert_eq!(started.status(), StatusCode::ACCEPTED);
    let started = server.json(started).await;
    let run_id = started["run_id"].as_str().unwrap().to_owned();
    let session = started["session_id"].as_str().unwrap().to_owned();

    let waiting = run_reaching(&server, &run_id, "waiting_plan").await;
    assert_eq!(waiting["steps"][0]["kind"], "plan");

    let bad = call(
        Method::POST,
        format!("/runs/{run_id}/continue"),
        Some(json!({"decision": "changes"})),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "changes need a note");
    let approved = call(
        Method::POST,
        format!("/runs/{run_id}/continue"),
        Some(json!({"decision": "approve", "permission_mode": "bypass"})),
    )
    .await;
    assert_eq!(approved.status(), StatusCode::ACCEPTED);
    // The review approved: the change is committed on its branch and the run waits for the person to push (14.20d2).
    let waiting_push = run_reaching(&server, &run_id, "waiting_push").await;
    assert_eq!(waiting_push["decision"], "approve");
    // The project's checks are not confirmed: the step says so instead of running anything.
    assert_eq!(waiting_push["steps"][2]["state"], "skipped");
    assert!(
        waiting_push["git"]["branch"]
            .as_str()
            .unwrap()
            .starts_with("seshat/greet-")
    );
    assert!(waiting_push["git"]["commit"].is_string());
    // A merge is not a push: refused while the run waits for the push.
    let early = call(
        Method::POST,
        format!("/runs/{run_id}/continue"),
        Some(json!({"decision": "merge"})),
    )
    .await;
    assert_eq!(early.status(), StatusCode::BAD_REQUEST);
    let nonsense = call(
        Method::POST,
        format!("/runs/{run_id}/continue"),
        Some(json!({"decision": "ship it"})),
    )
    .await;
    assert_eq!(nonsense.status(), StatusCode::BAD_REQUEST);
    let pushed = call(
        Method::POST,
        format!("/runs/{run_id}/continue"),
        Some(json!({"decision": "push"})),
    )
    .await;
    assert_eq!(pushed.status(), StatusCode::ACCEPTED);
    let waiting_merge = run_reaching(&server, &run_id, "waiting_merge").await;
    assert_eq!(waiting_merge["git"]["pull_request"]["number"], 3);
    let merged = call(
        Method::POST,
        format!("/runs/{run_id}/continue"),
        Some(json!({"decision": "merge"})),
    )
    .await;
    assert_eq!(merged.status(), StatusCode::ACCEPTED);
    let done = run_reaching(&server, &run_id, "done").await;
    assert_eq!(done["steps"].as_array().unwrap().len(), 6);

    let runs = server
        .json(call(Method::GET, format!("/sessions/{session}/runs"), None).await)
        .await;
    assert_eq!(runs["count"], 1);
    let stopped = server
        .json(call(Method::POST, format!("/runs/{run_id}/stop"), None).await)
        .await;
    assert_eq!(stopped["state"], "done", "an ended run stays as it ended");
    assert_eq!(
        call(Method::GET, "/runs/nope".into(), None).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One run's two streams read end to end: the plan's, then the steps'.
async fn a_run_streams_its_plan_as_the_chat_and_its_steps_as_children() {
    // 14.20e1: the plan step's turn is the chat's own; a build or a review is a child under the step's key.
    let server = start(Some(scripted(vec![
        Turn::tool_call("p", "submit_plan", json!({"slug": "greet", "content": "1. Say hello"})),
        Turn::text("Planned."),
        Turn::text("Built it."),
        Turn::tool_call(
            "v",
            "submit_review",
            json!({"decision": "approve", "plan_version": 1, "summary": "Done.", "judged": ["the diff"]}),
        ),
        Turn::text("Reviewed."),
    ])))
    .await;
    let folder = server.dir.path().join("demo");
    std::fs::create_dir(&folder).unwrap();
    init_repo(&folder);
    let project = server
        .json(
            server
                .send(
                    Method::POST,
                    "/api/v1/projects",
                    Some(TOKEN),
                    Some(&json!({"path": folder.display().to_string()})),
                )
                .await,
        )
        .await;
    let body = json!({"workflow": "idea_to_pr", "text": "Greet the visitor.", "project_id": project["id"],
        "permission_mode": "bypass"});
    let response = server.post("/api/v1/runs/stream", &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let frames = Reader::new(response).all().await;
    let steps = runtime(&frames, "workflow.step");
    assert_eq!(
        (steps[0]["kind"].clone(), steps[0]["call"].clone()),
        (json!("plan"), Value::Null)
    );
    assert!(
        frames
            .iter()
            .any(|f| f.event.is_empty() && f.data["delta"] == "Planned."),
        "the plan's text is the chat's own"
    );
    let paused = runtime(&frames, "workflow.run");
    assert_eq!(paused[0]["run"]["state"], "waiting_plan");
    let done = frames.last().unwrap();
    assert_eq!(done.event, "done");
    assert!(
        done.data["messages"][0]["content"]
            .to_string()
            .contains("Greet the visitor."),
        "the conversation shows the request as written: {}",
        done.data["messages"][0]
    );
    let run_id = paused[0]["run"]["id"].as_str().unwrap().to_owned();

    let response = server
        .post(
            &format!("/api/v1/runs/{run_id}/continue/stream"),
            &json!({"decision": "approve", "permission_mode": "bypass"}),
        )
        .await;
    let frames = Reader::new(response).all().await;
    let steps = runtime(&frames, "workflow.step");
    let started: Vec<(Value, bool)> = steps
        .iter()
        .filter(|s| s["state"] == "running")
        .map(|s| (s["kind"].clone(), s["call"].is_string()))
        .collect();
    assert_eq!(
        started,
        [
            (json!("build"), true),
            (json!("checks"), false),
            (json!("review"), true),
            (json!("pull_request"), false)
        ]
    );
    let build_call = steps.iter().find(|s| s["kind"] == "build").unwrap()["call"]
        .as_str()
        .unwrap()
        .to_owned();
    let child: Vec<&Frame> = frames
        .iter()
        .filter(|f| f.event == "runtime" && f.data["agent_tool_use_id"] == build_call.as_str())
        .collect();
    assert!(
        child.iter().any(|f| f.data["type"] == "turn.started"),
        "the build starts as a child"
    );
    assert!(
        child
            .iter()
            .any(|f| f.data["type"] == "response.chunk" && f.data["chunk"]["delta"] == "Built it."),
        "the build's text is the child's"
    );
    assert!(
        !frames
            .iter()
            .any(|f| f.event.is_empty() && f.data["delta"] == "Built it."),
        "and not the chat's"
    );
    let ended = runtime(&frames, "workflow.run");
    assert_eq!(
        ended[0]["run"]["state"], "waiting_push",
        "the review approved: the run waits for the person's push"
    );
    assert_eq!(frames.last().unwrap().event, "done");

    // The push, streamed: the branch goes out, the pull request opens, the run waits for the merge.
    let response = server
        .post(
            &format!("/api/v1/runs/{run_id}/continue/stream"),
            &json!({"decision": "push"}),
        )
        .await;
    let frames = Reader::new(response).all().await;
    let waiting = runtime(&frames, "workflow.run");
    assert_eq!(waiting[0]["run"]["state"], "waiting_merge");
    assert_eq!(
        waiting[0]["run"]["git"]["pull_request"]["url"],
        "https://example.test/o/r/pull/3"
    );
    let response = server
        .post(
            &format!("/api/v1/runs/{run_id}/continue/stream"),
            &json!({"decision": "merge"}),
        )
        .await;
    let frames = Reader::new(response).all().await;
    assert_eq!(runtime(&frames, "workflow.run")[0]["run"]["state"], "done");
}

#[tokio::test]
async fn a_conversation_is_compacted_on_demand_and_the_messages_that_went_are_kept_for_the_page() {
    // Six exchanges, then the summary the compaction asks the same model for.
    let long = "padding ".repeat(200);
    let mut turns: Vec<Turn> = (0..6).map(|n| Turn::text(format!("answer {n} {long}"))).collect();
    turns.push(Turn::text("The summary of the six exchanges."));
    let server = start(Some(scripted(turns))).await;
    let mut session = String::new();
    for n in 0..6 {
        let body = if session.is_empty() {
            json!({"prompt": format!("question {n} {long}")})
        } else {
            json!({"prompt": format!("question {n} {long}"), "session_id": session})
        };
        let mut reader = Reader::new(server.post("/api/v1/query/stream", &body).await);
        let frames = reader.all().await;
        if session.is_empty() {
            session = frames
                .iter()
                .find_map(|f| f.data["session_id"].as_str().map(str::to_owned))
                .unwrap();
        }
    }
    let before = server
        .json(server.get(&format!("/api/v1/sessions/{session}")).await)
        .await;
    assert_eq!(before["messages"].as_array().unwrap().len(), 12);
    assert_eq!(before["archived_messages"].as_array().unwrap().len(), 0);

    let response = server
        .post(&format!("/api/v1/sessions/{session}/compact"), &json!({}))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = server.json(response).await;
    assert!(
        outcome["post_tokens"].as_u64().unwrap() < outcome["pre_tokens"].as_u64().unwrap(),
        "{outcome}"
    );

    let after = server
        .json(server.get(&format!("/api/v1/sessions/{session}")).await)
        .await;
    let messages = after["messages"].as_array().unwrap();
    let archived = after["archived_messages"].as_array().unwrap();
    assert!(
        messages[0].to_string().contains("The summary of the six exchanges."),
        "{}",
        messages[0]
    );
    assert_eq!(
        messages.len() + archived.len(),
        13,
        "the summary, and every message either read or kept"
    );
    assert!(
        archived[0].to_string().contains("question 0"),
        "the archive starts at the first question"
    );

    // A second compaction right away cannot work (the scripted model has no summary left): an error the page can show.
    let again = server
        .post(&format!("/api/v1/sessions/{session}/compact"), &json!({}))
        .await;
    assert!(again.status().is_client_error(), "{}", again.status());
}

#[tokio::test]
async fn a_team_is_made_listed_by_project_and_refused_when_it_cannot_exist() {
    let server = start(None).await;
    let folder = server.dir.path().join("teamed");
    std::fs::create_dir(&folder).unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let added = server
        .post("/api/v1/projects", &json!({"path": folder.display().to_string()}))
        .await;
    let project = server.json(added).await["id"].as_str().unwrap().to_owned();
    let roles = "/teams/release/roles".to_owned();

    // A team works in one project that exists; its name is its own among teams.
    for (path, body, status) in [
        (
            "/teams/lost",
            json!({"name": "Lost", "project": "project-none"}),
            StatusCode::NOT_FOUND,
        ),
        (
            "/teams/bad id",
            json!({"name": "X", "project": project}),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/teams/nameless",
            json!({"name": " ", "project": project}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let answer = call(Method::PUT, path.to_owned(), Some(body)).await;
        assert_eq!(answer.status(), status, "{path}");
    }
    assert_eq!(
        call(Method::GET, roles.clone(), None).await.status(),
        StatusCode::NOT_FOUND,
        "no roles for a team that does not exist"
    );
    let team = call(
        Method::PUT,
        "/teams/release".to_owned(),
        Some(json!({"name": "Release team", "description": "Ships.", "project": project})),
    )
    .await;
    assert_eq!(team.status(), StatusCode::OK);
    assert_eq!(
        call(
            Method::PUT,
            "/teams/other".to_owned(),
            Some(json!({"name": "release TEAM", "project": project}))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST,
        "a name is taken once"
    );
    let teams = server.json(call(Method::GET, "/teams".to_owned(), None).await).await;
    assert_eq!(teams["teams"].as_array().unwrap().len(), 1);
    let of_project = server
        .json(call(Method::GET, format!("/teams?project={project}"), None).await)
        .await;
    assert_eq!(of_project["teams"][0]["name"], "Release team");
    let elsewhere = server
        .json(call(Method::GET, "/teams?project=nothing".to_owned(), None).await)
        .await;
    assert!(elsewhere["teams"].as_array().unwrap().is_empty());
    // A team need not be linked to a project.
    let free = call(
        Method::PUT,
        "/teams/free".to_owned(),
        Some(json!({"name": "Free team"})),
    )
    .await;
    assert_eq!(free.status(), StatusCode::OK);
    let all = server.json(call(Method::GET, "/teams".to_owned(), None).await).await;
    assert_eq!(all["teams"].as_array().unwrap().len(), 2);
    assert!(all["teams"][1]["project"].is_null(), "{all}");
}

#[tokio::test]
async fn the_roles_of_a_team_are_made_edited_and_removed_through_the_routes() {
    let server = start(None).await;
    let folder = server.dir.path().join("teamed");
    std::fs::create_dir(&folder).unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let added = server
        .post("/api/v1/projects", &json!({"path": folder.display().to_string()}))
        .await;
    let project = server.json(added).await["id"].as_str().unwrap().to_owned();
    let roles = "/teams/release/roles".to_owned();
    let team = call(
        Method::PUT,
        "/teams/release".to_owned(),
        Some(json!({"name": "Release team", "project": project})),
    )
    .await;
    assert_eq!(team.status(), StatusCode::OK);

    let templates = call(Method::GET, "/role-templates".to_owned(), None).await;
    assert_eq!(templates.status(), StatusCode::OK);
    let templates = server.json(templates).await;
    assert!(
        templates["templates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "researcher")
    );

    let made = call(
        Method::POST,
        format!("{roles}/from-template"),
        Some(json!({"template": "cto", "id": "ada", "name": "Ada"})),
    )
    .await;
    assert_eq!(made.status(), StatusCode::CREATED);
    let made = server.json(made).await;
    assert_eq!(
        (made["title"].clone(), made["mode"].clone()),
        (json!("CTO"), json!("autonomous"))
    );

    let edited = call(
        Method::PUT,
        format!("{roles}/ada"),
        Some(json!({"name": "Ada", "title": "CTO", "skills": ["pdf"], "mode": "smart"})),
    )
    .await;
    assert_eq!(edited.status(), StatusCode::OK);
    let listed = server.json(call(Method::GET, roles.clone(), None).await).await;
    assert_eq!(listed["roles"].as_array().unwrap().len(), 1);
    assert_eq!(
        (listed["roles"][0]["mode"].clone(), listed["roles"][0]["skills"].clone()),
        (json!("smart"), json!(["pdf"]))
    );

    for (method, path, body, status) in [
        (
            Method::PUT,
            format!("{roles}/bad id"),
            Some(json!({"name": "X"})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::PUT,
            format!("{roles}/two"),
            Some(json!({"name": "ada"})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::PUT,
            format!("{roles}/two"),
            Some(json!({"name": "Two", "mode": "reckless"})),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            format!("{roles}/from-template"),
            Some(json!({"template": "nope", "id": "x", "name": "X"})),
            StatusCode::BAD_REQUEST,
        ),
        (Method::DELETE, format!("{roles}/nobody"), None, StatusCode::NOT_FOUND),
        (
            Method::GET,
            "/teams/nobody/roles".to_owned(),
            None,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let answer = call(method.clone(), path.clone(), body).await;
        assert_eq!(answer.status(), status, "{method} {path}");
    }

    assert_eq!(
        call(Method::DELETE, format!("{roles}/ada"), None).await.status(),
        StatusCode::OK
    );
    let empty = server.json(call(Method::GET, roles.clone(), None).await).await;
    assert!(empty["roles"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_team_goes_with_its_roles() {
    let server = start(None).await;
    let folder = server.dir.path().join("teamed");
    std::fs::create_dir(&folder).unwrap();
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    let added = server
        .post("/api/v1/projects", &json!({"path": folder.display().to_string()}))
        .await;
    let project = server.json(added).await["id"].as_str().unwrap().to_owned();
    let roles = "/teams/release/roles".to_owned();
    let team = json!({"name": "Release team", "project": project});
    call(Method::PUT, "/teams/release".to_owned(), Some(team.clone())).await;
    // Made again under the same id after its removal, a team starts with no role.
    call(Method::PUT, format!("{roles}/ada"), Some(json!({"name": "Ada"}))).await;
    assert_eq!(
        call(Method::DELETE, "/teams/release".to_owned(), None).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        call(Method::DELETE, "/teams/release".to_owned(), None).await.status(),
        StatusCode::NOT_FOUND
    );
    call(Method::PUT, "/teams/release".to_owned(), Some(team)).await;
    let again = server.json(call(Method::GET, roles, None).await).await;
    assert!(again["roles"].as_array().unwrap().is_empty(), "{again}");
}

#[tokio::test]
async fn a_role_reports_to_a_member_of_its_team_and_the_list_of_teams_names_its_members() {
    let server = start(None).await;
    let call = |method: Method, path: String, body: Option<Value>| {
        let server = &server;
        async move {
            server
                .send(method, &format!("/api/v1{path}"), Some(TOKEN), body.as_ref())
                .await
        }
    };
    call(Method::PUT, "/teams/crew".to_owned(), Some(json!({"name": "Crew"}))).await;
    for (role, body, status) in [
        ("ceo", json!({"name": "Cleo", "title": "CEO"}), StatusCode::OK),
        ("cto", json!({"name": "Ada", "reports_to": "ceo"}), StatusCode::OK),
        (
            "lost",
            json!({"name": "Lost", "reports_to": "nobody"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            "ceo",
            json!({"name": "Cleo", "reports_to": "cto"}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let answer = call(Method::PUT, format!("/teams/crew/roles/{role}"), Some(body)).await;
        assert_eq!(answer.status(), status, "{role}");
    }
    let teams = server.json(call(Method::GET, "/teams".to_owned(), None).await).await;
    assert_eq!(
        teams["teams"][0]["members"],
        json!([
            {"id": "ceo", "name": "Cleo", "title": "CEO"},
            {"id": "cto", "name": "Ada", "title": ""}
        ])
    );
}

#[tokio::test]
async fn a_role_may_name_only_a_profile_the_host_has() {
    let server = start(None).await;
    server
        .send(
            Method::PUT,
            "/api/v1/teams/crew",
            Some(TOKEN),
            Some(&json!({"name": "Crew"})),
        )
        .await;
    for (role, profile, status) in [
        ("known", "development", StatusCode::OK),
        ("unknown", "nowhere", StatusCode::BAD_REQUEST),
    ] {
        let body = json!({"name": role, "place": {"isolated": profile}});
        let answer = server
            .send(
                Method::PUT,
                &format!("/api/v1/teams/crew/roles/{role}"),
                Some(TOKEN),
                Some(&body),
            )
            .await;
        assert_eq!(answer.status(), status, "{profile}");
    }
}
