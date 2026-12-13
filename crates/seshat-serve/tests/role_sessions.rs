//! A role's session over HTTP (29.2): started, found again, listed as a card, and refused with the reason.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::HeaderValue;
use reqwest::{Method, StatusCode};
use serde_json::Value;
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::{Host, NewSession, Role, Team};
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "test-token-123";

#[tokio::test]
async fn a_role_is_given_its_session_once_and_listed_as_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("cto", "Chief Tech")).unwrap();
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project.id.clone()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap();
    let call = async |method: Method, path: &str| {
        let response = client
            .request(method, &format!("{base}/api/v1/sessions/{path}"))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str::<Value>(&text).unwrap_or(Value::Null))
    };
    let id = conversation.as_str();

    let (status, empty) = call(Method::GET, &format!("{id}/roles")).await;
    assert_eq!((status, empty["count"].clone()), (StatusCode::OK, 0.into()));

    let (status, first) = call(Method::POST, &format!("{id}/roles/crew/cto")).await;
    assert_eq!(status, StatusCode::OK);
    let (_, again) = call(Method::POST, &format!("{id}/roles/crew/cto")).await;
    assert_eq!(first["session_id"], again["session_id"], "the role keeps its session");

    let (_, listed) = call(Method::GET, &format!("{id}/roles")).await;
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["roles"][0]["session_id"], first["session_id"]);
    assert_eq!(listed["roles"][0]["name"], "Chief Tech");
    assert_eq!(listed["roles"][0]["team"], "crew");

    assert_eq!(
        call(Method::POST, &format!("{id}/roles/crew/ghost")).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(call(Method::GET, "nope/roles").await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Method::POST, "nope/roles/crew/cto").await.0, StatusCode::NOT_FOUND);
}

/// The server serves the wake-up queue: a message to a role is picked up by the loop that `serve` runs. This host has no model,
/// so the turn cannot start and the wake-up is tried and kept for a later try, with why.
#[tokio::test]
async fn the_server_runs_the_wake_up_loop() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("dev", "Developer")).unwrap();
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project.id.clone()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    host.mailbox_send(
        &conversation,
        "crew",
        Some(vec!["dev".into()]),
        seshat_host::MailKind::Message,
        "Please start.",
    )
    .unwrap();
    for _ in 0..100 {
        if host.wakeups().iter().any(|wake| wake.last_error.is_some()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the loop did not pick the wake-up up: {:?}", host.wakeups());
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one flat story of the person at the mailbox and the memory, read best in one place
async fn the_person_writes_to_a_role_reads_the_log_and_sees_the_wake_up() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("dev", "Developer")).unwrap();
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project.id.clone()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap();
    let call = async |method: Method, path: &str, body: Option<Value>| {
        let mut request = client
            .request(method, &format!("{base}/api/v1/{path}"))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20));
        if let Some(body) = body {
            request = request
                .header(
                    reqwest::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )
                .body(body.to_string());
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str::<Value>(&text).unwrap_or(Value::Null))
    };

    let (status, sent) = call(
        Method::POST,
        "teams/crew/mailbox",
        Some(serde_json::json!({"origin": conversation.as_str(), "to": ["dev"], "kind": "decision", "body": "Ship on Friday."})),
    )
    .await;
    assert_eq!((status, sent["id"].clone()), (StatusCode::OK, "m1".into()));
    let (_, log) = call(Method::GET, "teams/crew/mailbox", None).await;
    assert_eq!(log["count"], 1);
    assert_eq!(log["messages"][0]["from"], "person");
    assert_eq!(log["messages"][0]["kind"], "decision");
    let (_, queue) = call(Method::GET, "wakeups", None).await;
    assert_eq!(queue["count"], 1);
    assert_eq!(queue["wakeups"][0]["role"], "dev");

    let bad = call(
        Method::POST,
        "teams/crew/mailbox",
        Some(serde_json::json!({"origin": conversation.as_str(), "to": ["ghost"], "body": "hi"})),
    )
    .await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);
    let kind = call(
        Method::POST,
        "teams/crew/mailbox",
        Some(serde_json::json!({"origin": conversation.as_str(), "kind": "shout", "body": "hi"})),
    )
    .await;
    assert_eq!(kind.0, StatusCode::BAD_REQUEST);
    let nobody = call(
        Method::POST,
        "teams/crew/mailbox",
        Some(serde_json::json!({"origin": "nope", "body": "hi"})),
    )
    .await;
    assert_eq!(nobody.0, StatusCode::NOT_FOUND);

    // What woken roles were refused (29.4): none yet, and an ask that does not exist cannot be answered.
    let (status, asks) = call(Method::GET, "teams/crew/asks", None).await;
    assert_eq!((status, asks["count"].clone()), (StatusCode::OK, 0.into()));
    let unknown = call(
        Method::POST,
        "teams/crew/asks/ask-none",
        Some(serde_json::json!({"approve": true})),
    )
    .await;
    assert_eq!(unknown.0, StatusCode::BAD_REQUEST);

    // The team's memory: the person shares, reads everything, forgets.
    let (status, shared) = call(
        Method::POST,
        "teams/crew/memory",
        Some(serde_json::json!({"key": "rule", "text": "Tabs, not spaces."})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, all) = call(Method::GET, "teams/crew/memory", None).await;
    assert_eq!(all["count"], 1);
    assert_eq!(all["entries"][0]["author"], "person");
    let empty = call(
        Method::POST,
        "teams/crew/memory",
        Some(serde_json::json!({"text": " "})),
    )
    .await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST);
    let path = format!("teams/crew/memory/{}", shared["id"].as_str().unwrap());
    assert_eq!(call(Method::DELETE, &path, None).await.0, StatusCode::OK);
    assert_eq!(call(Method::DELETE, &path, None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(Method::GET, "teams/crew/memory", None).await.1["count"], 0);
}

#[tokio::test]
async fn the_person_calls_reads_and_closes_a_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    host.teams().upsert(Team::new("crew", "Crew")).unwrap();
    for id in ["lead", "dev"] {
        host.roles().upsert("crew", Role::new(id, id)).unwrap();
    }
    let conversation = host.sessions().create(NewSession::default()).await.unwrap().id;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap();
    let call = async |method: Method, path: &str, body: Option<Value>| {
        let mut request = client
            .request(method, &format!("{base}/api/v1/{path}"))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20));
        if let Some(body) = body {
            request = request
                .header(
                    reqwest::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )
                .body(body.to_string());
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str::<Value>(&text).unwrap_or(Value::Null))
    };
    let origin = conversation.as_str();
    let (status, called) = call(
        Method::POST,
        "teams/crew/meetings",
        Some(serde_json::json!({"origin": origin, "title": "Budget", "agenda": "How much?", "moderator": "lead", "participants": ["dev"]})),
    )
    .await;
    assert_eq!((status, called["id"].clone()), (StatusCode::OK, "mt1".into()));
    let (_, all) = call(Method::GET, "teams/crew/meetings", None).await;
    assert_eq!(all["count"], 1);
    assert_eq!(all["meetings"][0]["state"], "open");
    let (_, queue) = call(Method::GET, "wakeups", None).await;
    assert_eq!(queue["wakeups"][0]["role"], "dev");
    let ended = call(
        Method::POST,
        "teams/crew/meetings/mt1/close",
        Some(serde_json::json!({"origin": origin, "minutes": "Settled.", "decision": "Keep it."})),
    )
    .await;
    assert_eq!((ended.0, ended.1["state"].clone()), (StatusCode::OK, "closed".into()));
    let (_, one) = call(Method::GET, "teams/crew/meetings/mt1", None).await;
    assert_eq!(one["minutes"], "Settled.");
    let again = call(
        Method::POST,
        "teams/crew/meetings/mt1/close",
        Some(serde_json::json!({"origin": origin, "minutes": "twice"})),
    )
    .await;
    assert_eq!(again.0, StatusCode::BAD_REQUEST);
    let nobody = call(Method::GET, "teams/crew/meetings/mt9", None).await;
    assert_eq!(nobody.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one flat story of the person and a playbook, read best in one place
async fn the_person_keeps_a_playbook_starts_it_and_answers_its_gate() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("dev", "Dev")).unwrap();
    let conversation = host
        .sessions()
        .create(NewSession {
            project: Some(project.id.clone()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap();
    let call = async |method: Method, path: &str, body: Option<Value>| {
        let mut request = client
            .request(method, &format!("{base}/api/v1/{path}"))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20));
        if let Some(body) = body {
            request = request
                .header(
                    reqwest::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )
                .body(body.to_string());
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str::<Value>(&text).unwrap_or(Value::Null))
    };
    let book = serde_json::json!({
        "id": "ship", "name": "Ship", "steps": [
            {"id": "ok", "kind": "gate", "question": "Go?"}
        ]
    });
    let (status, _) = call(Method::PUT, "teams/crew/playbooks", Some(book)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, all) = call(Method::GET, "teams/crew/playbooks", None).await;
    assert_eq!(all["count"], 1);
    let ghost = serde_json::json!({"id": "bad", "name": "Bad", "steps": [
        {"id": "a", "kind": "role", "role": "ghost", "instruction": "x"}
    ]});
    assert_eq!(
        call(Method::PUT, "teams/crew/playbooks", Some(ghost)).await.0,
        StatusCode::BAD_REQUEST
    );

    let (status, run) = call(
        Method::POST,
        "teams/crew/playbooks/ship/runs",
        Some(serde_json::json!({"origin": conversation.as_str(), "request": "Go."})),
    )
    .await;
    assert_eq!((status, run["id"].clone()), (StatusCode::OK, "pb1".into()));
    // The gate is the only step: the run waits for the person at once.
    let mut waiting = Value::Null;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (_, now) = call(Method::GET, "playbook-runs/pb1", None).await;
        if now["state"] == "waiting" {
            waiting = now;
            break;
        }
    }
    assert_eq!(waiting["waiting"]["step"], "ok");
    let (bad, _) = call(
        Method::POST,
        "playbook-runs/pb1/answer",
        Some(serde_json::json!({"answer": "maybe"})),
    )
    .await;
    assert_eq!(bad, StatusCode::BAD_REQUEST);
    let (ok, _) = call(
        Method::POST,
        "playbook-runs/pb1/answer",
        Some(serde_json::json!({"answer": "approve"})),
    )
    .await;
    assert_eq!(ok, StatusCode::OK);
    let mut state = Value::Null;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (_, now) = call(Method::GET, "playbook-runs/pb1", None).await;
        if now["state"] == "done" {
            state = now["state"].clone();
            break;
        }
    }
    assert_eq!(state, "done");
    let (_, list) = call(Method::GET, "teams/crew/playbook-runs", None).await;
    assert_eq!(list["count"], 1);
    assert_eq!(
        call(Method::GET, "playbook-runs/pb9", None).await.0,
        StatusCode::NOT_FOUND
    );
    // A playbook is deleted; its run stays to be read, and deleting it again finds nothing.
    assert_eq!(
        call(Method::DELETE, "teams/crew/playbooks/ship", None).await.0,
        StatusCode::OK
    );
    assert_eq!(call(Method::GET, "teams/crew/playbooks", None).await.1["count"], 0);
    assert_eq!(call(Method::GET, "playbook-runs/pb1", None).await.0, StatusCode::OK);
    assert_eq!(
        call(Method::DELETE, "teams/crew/playbooks/ship", None).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_hand_off_needs_a_workspace_the_role_has_made() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("app");
    std::fs::create_dir_all(&folder).unwrap();
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    host.roles().upsert("crew", Role::new("dev", "Dev")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap();
    let post = async |path: &str| {
        client
            .request(Method::POST, &format!("{base}/api/v1/{path}"))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .unwrap()
            .status()
    };
    // No turn of the role has made its clone yet; and a name that is no team gets the same refusal.
    assert_eq!(post("teams/crew/roles/dev/handoff").await, StatusCode::BAD_REQUEST);
    assert_eq!(post("teams/ghost/roles/dev/handoff").await, StatusCode::BAD_REQUEST);
    assert_eq!(post("teams/crew/roles/dev/refresh").await, StatusCode::BAD_REQUEST);
    // A job for a role that is not there is refused; one for the role that is there is made.
    let job = async |role: &str| {
        client
            .request(Method::POST, &format!("{base}/api/v1/teams/crew/roles/{role}/jobs"))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .header(
                reqwest::header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )
            .body(r#"{"name":"Check","task":"Look.","trigger_type":"interval","interval":"1h","missed":"skip"}"#)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .unwrap()
            .status()
    };
    assert_eq!(job("ghost").await, StatusCode::BAD_REQUEST);
    assert_eq!(job("dev").await, StatusCode::CREATED);
}
