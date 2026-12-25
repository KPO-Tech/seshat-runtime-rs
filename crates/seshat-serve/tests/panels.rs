//! The chat's side panels on a real port (14.9d1): a file the agent showed, served from the session's folders only and
//! in parts; an HTML page previewed without the token, under its own policy and with its reporter; a sub-agent stopped
//! from the panel while its parent goes on; the git state of a folder; an attachment read as Markdown; and the long jobs
//! the host does not have.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::{Event, Message, StopReason, Usage};
use seshat_host::Host;
use seshat_model_api::{Model, ScriptedModel, Turn};
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "panels-token";

struct Server {
    base: String,
    client: EgressClient,
    host: Arc<Host>,
    dir: tempfile::TempDir,
}

async fn start(model: Option<Arc<dyn Model>>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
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

impl Server {
    async fn send(
        &self,
        method: Method,
        path: &str,
        token: bool,
        body: Option<&Value>,
        range: Option<&str>,
    ) -> Response {
        let mut request = self.client.request(method, &format!("{}/api/v1{path}", self.base));
        if token {
            request = request.header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            );
        }
        if let Some(range) = range {
            request = request.header(reqwest::header::RANGE, HeaderValue::from_str(range).unwrap());
        }
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string());
        }
        request.timeout(Duration::from_secs(20)).send().await.unwrap()
    }

    async fn json(&self, method: Method, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
        let response = self.send(method, path, true, body, None).await;
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// A new session and its own folder.
    async fn session(&self) -> (String, std::path::PathBuf) {
        let (status, created) = self.json(Method::POST, "/sessions", Some(&json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["session_id"].as_str().unwrap().to_owned();
        let (_, detail) = self.json(Method::GET, &format!("/sessions/{id}"), None).await;
        let folder = std::path::PathBuf::from(detail["workspace_path"].as_str().expect("the detail names the folder"));
        assert!(folder.is_dir(), "{detail}");
        (id, folder)
    }

    async fn git(&self, folder: &Path) -> Value {
        let body = json!({"workspace_path": folder.display().to_string()});
        let (status, state) = self.json(Method::POST, "/git/state", Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{state}");
        state
    }
}

fn artifact_path(session: &str, path: &str) -> String {
    let mut query = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            query.push(char::from(byte));
        } else {
            let _ = write!(query, "%{byte:02X}");
        }
    }
    format!("/sessions/{session}/artifact?path={query}")
}

#[tokio::test]
async fn a_file_the_agent_showed_is_served_from_the_session_s_folders_only_and_in_parts() {
    let server = start(None).await;
    let (session, folder) = server.session().await;
    std::fs::create_dir_all(folder.join("out")).unwrap();
    std::fs::write(folder.join("out").join("page.html"), "<p>made</p>").unwrap();
    std::fs::write(folder.join("clip.mp4"), b"0123456789").unwrap();
    let outside = server.dir.path().join("secret.txt");
    std::fs::write(&outside, "not yours").unwrap();

    let response = server
        .send(Method::GET, &artifact_path(&session, "out/page.html"), true, None, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers().clone();
    assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(
        headers["content-security-policy"], "default-src 'none'; sandbox",
        "opened by itself, it runs nothing"
    );
    assert_eq!(response.text().await.unwrap(), "<p>made</p>");
    // Absolute inside the folder is the same file.
    let absolute = folder.join("out").join("page.html").display().to_string();
    let response = server
        .send(Method::GET, &artifact_path(&session, &absolute), true, None, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    // A part of a clip, as a player asks for it.
    let part = server
        .send(
            Method::GET,
            &artifact_path(&session, "clip.mp4"),
            true,
            None,
            Some("bytes=2-5"),
        )
        .await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()["content-range"], "bytes 2-5/10");
    assert_eq!(part.headers()[CONTENT_TYPE], "video/mp4");
    assert_eq!(part.bytes().await.unwrap().as_ref(), b"2345");
    let beyond = server
        .send(
            Method::GET,
            &artifact_path(&session, "clip.mp4"),
            true,
            None,
            Some("bytes=50-"),
        )
        .await;
    assert_eq!(beyond.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    let head = server
        .send(Method::HEAD, &artifact_path(&session, "clip.mp4"), true, None, None)
        .await;
    assert_eq!(
        (head.status(), head.headers()["content-length"].clone()),
        (StatusCode::OK, HeaderValue::from_static("10"))
    );

    for refused in [
        "../../secret.txt".to_owned(),
        outside.display().to_string(),
        "out".to_owned(),
        "missing.txt".to_owned(),
        String::new(),
    ] {
        let response = server
            .send(Method::GET, &artifact_path(&session, &refused), true, None, None)
            .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{refused}");
    }
    let response = server
        .send(
            Method::GET,
            &artifact_path(&session, "out/page.html"),
            false,
            None,
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (status, _) = server
        .json(Method::GET, &artifact_path("no-such-session", "out/page.html"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_previewed_page_loads_without_the_token_under_its_own_policy_with_its_reporter() {
    let server = start(None).await;
    let page = "<!doctype html><html><head><title>Chart</title></head><body><script>draw()</script></body></html>";
    let (status, refused) = server
        .json(Method::POST, "/artifacts/preview", Some(&json!({"html": "  "})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let made = server
        .send(
            Method::POST,
            "/artifacts/preview",
            false,
            Some(&json!({"html": page})),
            None,
        )
        .await;
    assert_eq!(made.status(), StatusCode::UNAUTHORIZED, "only the app makes previews");
    let big = "x".repeat(2 * 1024 * 1024 + 1);
    let (status, _) = server
        .json(Method::POST, "/artifacts/preview", Some(&json!({"html": big})))
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, made) = server
        .json(Method::POST, "/artifacts/preview", Some(&json!({"html": page})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = made["id"].as_str().unwrap();
    assert!(
        id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()),
        "an unguessable id the panel reads as hex: {id}"
    );

    let page_response = server
        .send(Method::GET, &format!("/artifacts/preview/{id}"), false, None, None)
        .await;
    assert_eq!(page_response.status(), StatusCode::OK);
    let policy = page_response.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned();
    let lib = format!("{}/api/v1/artifacts/lib/", server.base);
    for part in [
        "default-src 'none'",
        "connect-src 'none'",
        "frame-src 'none'",
        "form-action 'none'",
        "base-uri 'none'",
        "sandbox allow-scripts",
        &format!("script-src 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' {lib}"),
    ] {
        assert!(policy.contains(part), "{part} in {policy}");
    }
    assert!(
        page_response.headers().get("x-frame-options").is_none(),
        "the app frames it"
    );
    let html = page_response.text().await.unwrap();
    let at = html.find("seshat:page-problem").expect("the reporter is in");
    assert!(
        at > html.find("<head>").unwrap() && at < html.find("<title>").unwrap(),
        "right after <head>, before anything of the page"
    );
    assert!(html.ends_with("<script>draw()</script></body></html>"));

    let (status, _) = server
        .json(Method::GET, "/artifacts/preview/0123456789abcdef0123456789abcdef", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A scripted turn that calls `name` under the call `id`.
fn call(id: &str, name: &str, input: Value) -> Turn {
    Turn::tool_call(id, name, input)
}

#[tokio::test]
async fn the_panel_stops_a_sub_agent_by_the_id_the_stream_gave_and_the_parent_goes_on() {
    // The parent asks for a child; the child (the same scripted model) works for a long time; the parent then answers.
    let model: Arc<dyn Model> = Arc::new(ScriptedModel::new([
        call(
            "call-agent",
            "agent",
            json!({"type": "general-purpose", "task": "dig for ever"}),
        ),
        Turn::new()
            .delay(Duration::from_mins(10))
            .event(Event::MessageFinished {
                message: Message::assistant("never"),
                stop_reason: StopReason::EndTurn,
                usage: Usage::default(),
            }),
        Turn::text("I stopped it."),
    ]));
    let server = start(Some(model)).await;
    let response = server
        .send(
            Method::POST,
            "/query/stream",
            true,
            Some(&json!({"prompt": "go", "permission_mode": "bypass"})),
            None,
        )
        .await;
    let mut stream = response;
    let mut buffer = String::new();
    let mut session = None;
    let mut agent = None;
    while agent.is_none() {
        let chunk = tokio::time::timeout(Duration::from_secs(20), stream.chunk())
            .await
            .expect("the stream went quiet")
            .unwrap()
            .expect("the stream ended");
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        for line in buffer.lines().filter_map(|l| l.strip_prefix("data: ")) {
            let Ok(data) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if session.is_none() {
                session = data["session_id"].as_str().map(str::to_owned);
            }
            if data["type"] == "agent.spawn.end" {
                assert_eq!(data["agent_tool_use_id"], "call-agent");
                agent = data["agent_event"]["agent_id"].as_str().map(str::to_owned);
            }
        }
    }
    let (session, agent) = (session.unwrap(), agent.unwrap());
    assert_eq!(agent, "call-agent");

    let (status, _) = server
        .json(
            Method::POST,
            "/subagents/call-agent/cancel",
            Some(&json!({"session_id": "someone-else"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only the session that started it");
    let (status, _) = server
        .json(Method::POST, "/subagents/call-agent/cancel", Some(&json!({})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = server
        .json(
            Method::POST,
            "/subagents/call-agent/cancel",
            Some(&json!({"session_id": session})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let mut rest = String::new();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(20), stream.chunk())
        .await
        .expect("the turn ends once the child is stopped")
        .unwrap()
    {
        rest.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(rest.contains("I stopped it."), "the parent carried on: {rest}");
    assert!(
        rest.contains("cancelled"),
        "the parent read that the child was cancelled: {rest}"
    );
    let (status, _) = server
        .json(
            Method::POST,
            "/subagents/call-agent/cancel",
            Some(&json!({"session_id": session})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "it no longer runs");
    assert!(server.host.running_turn(&SessionId::new(&session)).is_none());
}

fn git(folder: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(folder)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[tokio::test]
async fn the_git_card_reads_the_branch_and_whether_the_checkout_is_dirty() {
    let server = start(None).await;
    let repo = server.dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    assert_eq!(server.git(&repo).await, json!({"repo": false}));
    git(&repo, &["init", "-q", "-b", "trunk"]);
    assert_eq!(
        server.git(&repo).await,
        json!({"repo": true, "branch": "trunk", "detached": false, "dirty": false}),
        "no commit yet: the branch is still named"
    );
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    assert_eq!(server.git(&repo).await["dirty"], true, "an untracked file");
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    assert_eq!(server.git(&repo).await["dirty"], false);
    // A folder inside the checkout is the checkout's.
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    assert_eq!(server.git(&repo.join("sub")).await["branch"], "trunk");
    git(&repo, &["checkout", "-q", "--detach"]);
    let detached = server.git(&repo).await;
    assert_eq!(detached["detached"], true, "{detached}");
    assert_eq!(
        detached["branch"].as_str().unwrap().len(),
        7,
        "the short commit: {detached}"
    );

    for folder in ["", "relative/folder"] {
        let (_, state) = server
            .json(Method::POST, "/git/state", Some(&json!({"workspace_path": folder})))
            .await;
        assert_eq!(state, json!({"repo": false}), "{folder:?}");
    }
    assert_eq!(
        server.git(&server.dir.path().join("missing")).await,
        json!({"repo": false})
    );
}

#[tokio::test]
async fn a_folders_changes_are_asked_by_route_and_only_with_the_token() {
    let server = start(None).await;
    let repo = server.dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let folder = json!({"workspace_path": repo.display().to_string()});
    let (status, changes) = server.json(Method::POST, "/files/changes", Some(&folder)).await;
    assert_eq!(status, StatusCode::OK, "{changes}");
    assert_eq!(
        changes,
        json!({"state": "no_repository", "files": [], "truncated": false})
    );

    git(&repo, &["init", "-q", "-b", "trunk"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(
        repo.join("a.txt"),
        "one
",
    )
    .unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["mv", "a.txt", "b.txt"]);
    std::fs::write(
        repo.join("c.txt"),
        "new
",
    )
    .unwrap();
    let (status, changes) = server.json(Method::POST, "/files/changes", Some(&folder)).await;
    assert_eq!(status, StatusCode::OK, "{changes}");
    assert_eq!(
        changes,
        json!({"state": "repository", "truncated": false, "files": [
            {"path": "b.txt", "kind": "renamed", "from": "a.txt"},
            {"path": "c.txt", "kind": "new"},
        ]})
    );

    let renamed = json!({"workspace_path": repo.display().to_string(), "path": "b.txt", "from": "a.txt"});
    let (status, diff) = server.json(Method::POST, "/files/diff", Some(&renamed)).await;
    assert_eq!(status, StatusCode::OK, "{diff}");
    assert_eq!(
        diff,
        json!({"kind": "renamed", "before": "one
", "marks": [], "binary": false, "too_big": false})
    );

    let outside = json!({"workspace_path": repo.display().to_string(), "path": "../secret"});
    let (status, refused) = server.json(Method::POST, "/files/diff", Some(&outside)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    for (route, body) in [("/files/changes", &folder), ("/files/diff", &renamed)] {
        let response = server.send(Method::POST, route, false, Some(body), None).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{route}");
    }
}

#[tokio::test]
async fn what_a_command_changed_is_said_with_its_result_live_and_afterwards() {
    let model = ScriptedModel::new([
        Turn::tool_call("run", "bash", json!({"command": "echo new > made.txt"})),
        Turn::text("done"),
    ]);
    let server = start(Some(Arc::new(model))).await;
    let repo = server.dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "trunk"]);
    let (session, _) = server.session().await;
    let project = json!({"project_path": repo.display().to_string()});
    let (status, moved) = server
        .json(Method::PATCH, &format!("/sessions/{session}"), Some(&project))
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let body = json!({"prompt": "make a file", "session_id": session, "permission_mode": "bypass"});
    let response = server
        .send(Method::POST, "/query/stream", true, Some(&body), None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let stream = String::from_utf8(response.bytes().await.unwrap().to_vec()).unwrap();
    let said = r#""changed_files":[{"kind":"new","path":"made.txt"}]"#;
    // Once with the result as it comes, and once with the conversation the turn ends on.
    assert_eq!(stream.matches(said).count(), 2, "{stream}");

    let (_, detail) = server.json(Method::GET, &format!("/sessions/{session}"), None).await;
    let result = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|message| message["content"].as_array().unwrap())
        .find(|block| block["type"] == "tool_result")
        .expect("the result");
    assert_eq!(
        result["metadata"],
        json!({"changed_files": [{"path": "made.txt", "kind": "new"}]})
    );
}

#[tokio::test]
async fn a_project_is_followed_at_once_when_empty_and_left_to_the_person_when_not() {
    let server = start(None).await;
    let add = async |name: &str| {
        let folder = server.dir.path().join(name);
        let body = json!({"path": folder.display().to_string(), "name": name});
        let (status, project) = server.json(Method::POST, "/projects", Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        (folder, format!("/projects/{}/follow", project["id"].as_str().unwrap()))
    };
    std::fs::create_dir_all(server.dir.path().join("empty")).unwrap();
    let (empty, route) = add("empty").await;
    assert!(empty.join(".git").is_dir(), "followed when added");
    let (_, found) = server.json(Method::GET, &route, None).await;
    assert_eq!(found, json!({"state": "followed"}));

    let work = server.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("a.txt"), "a").unwrap();
    let (work, route) = add("work").await;
    for method in [Method::GET, Method::POST] {
        let (status, found) = server.json(method, &route, None).await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert_eq!(found, json!({"state": "unfollowed"}));
    }
    assert!(!work.join(".git").exists(), "nothing is made for a folder with files");

    // A conversation given an empty folder follows it too.
    let (session, _) = server.session().await;
    let given = server.dir.path().join("given");
    std::fs::create_dir_all(&given).unwrap();
    let body = json!({"project_path": given.display().to_string()});
    let (status, moved) = server
        .json(Method::PATCH, &format!("/sessions/{session}"), Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert!(given.join(".git").is_dir());

    let (status, _) = server.json(Method::GET, "/projects/unknown/follow", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for method in [Method::GET, Method::POST] {
        let response = server.send(method, &route, false, None, None).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn an_attachment_is_read_as_markdown_and_an_unknown_task_is_not_found() {
    let server = start(None).await;
    let (session, _) = server.session().await;
    let session = SessionId::new(session);
    let files = server.host.files();
    let page = files
        .add(
            &session,
            "notes.html",
            b"<html><head><script>x()</script></head><body><h1>Plan</h1><p>Ship <b>it</b>.</p></body></html>",
        )
        .unwrap();
    let tex = files.add(&session, "paper.tex", b"\\section{Intro}").unwrap();
    let sound = files.add(&session, "memo.mp3", b"ID3").unwrap();

    let response = server
        .send(Method::GET, &format!("/files/{}/markdown", page.id), true, None, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/markdown; charset=utf-8");
    assert_eq!(response.text().await.unwrap(), "# Plan\n\nShip **it**.");
    let response = server
        .send(Method::GET, &format!("/files/{}/markdown", tex.id), true, None, None)
        .await;
    assert_eq!(response.text().await.unwrap(), "\\section{Intro}");
    let (status, refused) = server
        .json(Method::GET, &format!("/files/{}/markdown", sound.id), None)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("speech-to-text"),
        "{refused}"
    );
    let (status, _) = server.json(Method::GET, "/files/no-such-file/markdown", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for (method, path) in [
        (Method::GET, "/tasks/task-1"),
        (Method::POST, "/tasks/task-1/cancel"),
        (Method::DELETE, "/tasks/task-1"),
    ] {
        let (status, said) = server.json(method, path, Some(&json!({}))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(said["error"].as_str().unwrap().contains("there is no task"), "{said}");
    }
}

#[tokio::test]
async fn a_long_job_is_listed_followed_cancelled_and_forgotten_over_http() {
    let server = start(None).await;
    let job: seshat_host::TaskJob = Box::new(|report: seshat_host::TaskReporter| {
        Box::pin(async move {
            report.step(1, 1, "download");
            report.cancelled().cancelled().await;
            Ok(())
        })
    });
    let (task, _) = server
        .host
        .background_tasks()
        .start("skill.clone", "superpowers", "Download superpowers", job);

    let (status, list) = server.json(Method::GET, "/tasks", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["active"], 1, "{list}");
    assert_eq!(list["tasks"][0]["id"], task.id.as_str());
    assert_eq!(list["tasks"][0]["kind"], "skill.clone");
    assert!(
        list["tasks"][0]["started_at"].as_u64().unwrap() > 1_700_000_000,
        "seconds since 1970"
    );

    let (status, refused) = server.json(Method::DELETE, &format!("/tasks/{}", task.id), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (status, _) = server
        .json(Method::POST, &format!("/tasks/{}/cancel", task.id), Some(&json!({})))
        .await;
    assert_eq!(status, StatusCode::OK);
    let mut seen = Value::Null;
    for _ in 0..200 {
        seen = server.json(Method::GET, &format!("/tasks/{}", task.id), None).await.1;
        if seen["status"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(seen["status"], "cancelled", "{seen}");
    let (status, _) = server.json(Method::DELETE, &format!("/tasks/{}", task.id), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server.json(Method::GET, &format!("/tasks/{}", task.id), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_token_activity_answers_today_and_the_days() {
    let server = start(None).await;
    let (status, empty) = server.json(Method::GET, "/account/token-activity", None).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["days"], json!([]), "{empty}");
    let (session, _) = server.session().await;
    let mut usage = Usage::default();
    (usage.input_tokens, usage.output_tokens, usage.cache_read_tokens) = (5, 6, 7);
    assert!(
        server
            .host
            .sessions()
            .record_usage(&SessionId::new(session), &usage, (1, 2, 3))
            .await
            .unwrap()
    );
    let (_, activity) = server.json(Method::GET, "/account/token-activity", None).await;
    let today = activity["today"].as_str().unwrap();
    assert_eq!(
        activity["days"],
        json!([{"date": today, "input_tokens": 5, "output_tokens": 6, "cache_tokens": 7}]),
        "{activity}"
    );
    let refused = server
        .send(Method::GET, "/account/token-activity", false, None, None)
        .await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_stored_analysis_result_is_served_to_a_page_with_the_token_and_nothing_else() {
    let server = start(None).await;
    let results = server.host.analytics_dir().join("abc123").join("results");
    std::fs::create_dir_all(&results).unwrap();
    std::fs::write(results.join("r_1.json"), r#"{"id":"r_1","rows":[["Cotonou",3]]}"#).unwrap();
    std::fs::write(server.dir.path().join("data").join("secrets.json"), "{}").unwrap();

    let response = server
        .send(Method::GET, "/analytics/results/abc123/r_1", true, None, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
    assert_eq!(
        response.headers()["cache-control"],
        "no-store",
        "no copy of the person's data is kept"
    );
    assert_eq!(response.text().await.unwrap(), r#"{"id":"r_1","rows":[["Cotonou",3]]}"#);

    let without = server
        .send(Method::GET, "/analytics/results/abc123/r_1", false, None, None)
        .await;
    assert_eq!(without.status(), StatusCode::UNAUTHORIZED, "behind the token");

    let (missing, _) = server.json(Method::GET, "/analytics/results/abc123/r_9", None).await;
    assert_eq!(missing, StatusCode::NOT_FOUND);
    for path in [
        "/analytics/results/abc123/..%2F..%2Fsecrets",
        "/analytics/results/..%2F..%2F/r_1",
        "/analytics/results/abc123/r_1.json",
        "/analytics/results/abc123/secrets",
    ] {
        let (status, body) = server.json(Method::GET, path, None).await;
        assert!(
            status == StatusCode::BAD_REQUEST || status == StatusCode::NOT_FOUND,
            "{path}: {status} {body}"
        );
    }
}

#[tokio::test]
async fn the_agent_s_file_route_does_not_reach_the_analysis_results() {
    let server = start(None).await;
    let (session, _) = server.session().await;
    let results = server.host.analytics_dir().join("abc123").join("results");
    std::fs::create_dir_all(&results).unwrap();
    std::fs::write(results.join("r_1.json"), "cells").unwrap();
    let absolute = results.join("r_1.json").display().to_string();
    let response = server
        .send(Method::GET, &artifact_path(&session, &absolute), true, None, None)
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
