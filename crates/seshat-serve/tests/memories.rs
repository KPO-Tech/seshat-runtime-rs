//! The Memories page's routes on a real port (14.8c4c, records since 14.18b2), over the host's own store (its `SQLite`
//! database): memories written by hand, stated and in the person's scope, listed newest first, deleted by id; and the
//! refusals.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use seshat_agent_memory::{Category, Memories, MemoryRecords, NewMemory, Origin, Scope};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::{Host, NewSession};
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "memories-token";

struct Server {
    base: String,
    client: EgressClient,
    _dir: tempfile::TempDir,
}

async fn start() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(host, listener, ServeConfig::new(TOKEN), std::future::pending()));
    Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
        _dir: dir,
    }
}

impl Server {
    async fn send(&self, method: Method, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
        let mut request = self
            .client
            .request(method, &format!("{}/api/v1{path}", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            );
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string());
        }
        let response = request.timeout(Duration::from_secs(20)).send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// The body of a GET as text.
    async fn text(&self, path: &str) -> String {
        self.client
            .request(Method::GET, &format!("{}/api/v1{path}", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
    }

    /// The memories listed: id, kind, text.
    async fn memories(&self) -> Vec<(String, String, String)> {
        let (status, body) = self.send(Method::GET, "/memories", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["count"], body["memories"].as_array().unwrap().len());
        body["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|memory| {
                (
                    memory["id"].as_str().unwrap().to_owned(),
                    memory["type"].as_str().unwrap().to_owned(),
                    memory["value"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }
}

/// The page's form: a type, a name, a text (and a source and an importance the host does not keep).
fn written(kind: &str, key: &str, value: &str) -> Value {
    json!({"type": kind, "key": key, "value": value, "source": "manual", "importance": 0.5})
}

#[tokio::test]
async fn memories_written_by_hand_are_stated_listed_newest_first_and_deleted_by_id() {
    let server = start().await;
    assert!(server.memories().await.is_empty());

    let (status, kept) = server
        .send(
            Method::POST,
            "/memories",
            Some(&written("preference", "Editor", "Uses VS Code.")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    let editor = kept["id"].as_str().unwrap().to_owned();
    assert_eq!(
        (
            kept["type"].clone(),
            kept["key"].clone(),
            kept["value"].clone(),
            kept["category"].clone(),
            kept["origin"].clone(),
            kept["status"].clone(),
            kept["scope"]["kind"].clone(),
        ),
        (
            json!("preference"),
            json!(""),
            json!("Editor: Uses VS Code."),
            json!("semantic"),
            json!("stated"),
            json!("active"),
            json!("user"),
        )
    );
    assert!(
        kept["created_at"].as_u64().unwrap() > 1_700_000_000,
        "in seconds: {kept}"
    );

    let (_, answers) = server
        .send(Method::POST, "/memories", Some(&written("procedure", "Answers", "")))
        .await;
    let answers = answers["id"].as_str().unwrap().to_owned();
    let (_, cotonou) = server
        .send(Method::POST, "/memories", Some(&written("", "", "Lives in Cotonou.")))
        .await;
    let cotonou = cotonou["id"].as_str().unwrap().to_owned();
    assert_eq!(
        server.memories().await,
        [
            (cotonou.clone(), "fact".to_owned(), "Lives in Cotonou.".to_owned()),
            (answers.clone(), "procedure".to_owned(), "Answers".to_owned()),
            (
                editor.clone(),
                "preference".to_owned(),
                "Editor: Uses VS Code.".to_owned()
            ),
        ],
        "the newest first; a name alone or a text alone is the memory"
    );

    let (status, refused) = server
        .send(Method::POST, "/memories", Some(&written("fact", " ", "  ")))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let (status, _) = server.send(Method::DELETE, &format!("/memories/{editor}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server.send(Method::DELETE, &format!("/memories/{editor}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "gone already");
    let (status, _) = server.send(Method::DELETE, "/memories/Editor", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an id is a number");
    assert_eq!(
        server.memories().await.iter().map(|m| m.0.clone()).collect::<Vec<_>>(),
        [cotonou, answers]
    );
}

/// A server whose host keeps its memory in `store`, so a test can put a memory to confirm in it.
async fn start_with(store: Arc<MemoryRecords>) -> (Server, Arc<Host>) {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        Host::open(dir.path().join("data"))
            .unwrap()
            .with_memory_store(store as Arc<dyn Memories>),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let server = Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
        _dir: dir,
    };
    (server, host)
}

#[tokio::test]
async fn memories_to_confirm_are_listed_with_the_old_one_and_settled() {
    let store = Arc::new(MemoryRecords::new());
    let (server, host) = start_with(Arc::clone(&store)).await;
    let local = Scope::User("local".into());
    let old = store
        .add(NewMemory::new(
            local.clone(),
            Category::Semantic,
            "preference",
            "Long answers.",
            Origin::Stated,
        ))
        .await
        .unwrap();
    let new = store
        .propose(
            old.id,
            NewMemory::new(
                local,
                Category::Semantic,
                "preference",
                "Short answers.",
                Origin::Inferred,
            ),
        )
        .await
        .unwrap();

    let (status, body) = server.send(Method::GET, "/memories/pending", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["count"], 1);
    let change = &body["changes"][0];
    assert_eq!(
        (
            change["new"]["value"].clone(),
            change["new"]["status"].clone(),
            change["old"]["value"].clone()
        ),
        (json!("Short answers."), json!("pending"), json!("Long answers."))
    );

    let path = format!("/memories/{}/resolve", new.id.0);
    let (status, _) = server.send(Method::POST, &path, Some(&json!({"keep": "maybe"}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = server.send(Method::POST, &path, Some(&json!({"keep": "new"}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server.send(Method::POST, &path, Some(&json!({"keep": "new"}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "settled already");
    let (_, body) = server.send(Method::GET, "/memories/pending", None).await;
    assert_eq!(body["count"], 0);

    // A session's requests: none without an extraction, and an unknown session is not found.
    let session = host.sessions().create(NewSession::default()).await.unwrap().id;
    let (status, body) = server
        .send(
            Method::GET,
            &format!("/sessions/{}/memory-requests?wait_ms=0", session.as_str()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"to_confirm": [], "replaced": []}));
    let (status, _) = server.send(Method::GET, "/sessions/nope/memory-requests", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn learning_is_the_extraction_and_the_conflicts_mode_is_kept() {
    let (server, host) = start_with(Arc::new(MemoryRecords::new())).await;
    let (_, prefs) = server.send(Method::GET, "/users/me/preferences", None).await;
    assert_eq!(
        (prefs["memory_enabled"].clone(), prefs["memory_conflicts"].clone()),
        (json!(false), json!("ask"))
    );
    let mut changed = prefs.clone();
    changed["memory_enabled"] = json!(true);
    changed["memory_conflicts"] = json!("auto");
    let (status, saved) = server.send(Method::PUT, "/users/me/preferences", Some(&changed)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        (saved["memory_enabled"].clone(), saved["memory_conflicts"].clone()),
        (json!(true), json!("auto"))
    );
    changed["memory_conflicts"] = json!("whenever");
    let (_, saved) = server.send(Method::PUT, "/users/me/preferences", Some(&changed)).await;
    assert_eq!(saved["memory_conflicts"], "auto", "an unknown mode changes nothing");

    // Learning off stops the extraction only: what is kept is still recalled (14.18d2c).
    changed["memory_enabled"] = json!(false);
    let (_, saved) = server.send(Method::PUT, "/users/me/preferences", Some(&changed)).await;
    assert_eq!(saved["memory_enabled"], false);
    let settings = host.memory_settings().unwrap();
    assert!(settings.enabled && !settings.auto_extract, "{settings:?}");
}

#[tokio::test]
async fn the_memory_manager_edits_retires_shows_history_exports_and_clears() {
    let server = start().await;
    let (_, kept) = server
        .send(
            Method::POST,
            "/memories",
            Some(&written("preference", "", "Answer in French.")),
        )
        .await;
    let first = kept["id"].as_str().unwrap().to_owned();

    // An edit is a new version, stated, the old one kept in its history.
    let (status, edited) = server
        .send(
            Method::PUT,
            &format!("/memories/{first}"),
            Some(&json!({"value": "Answer in English."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    let second = edited["id"].as_str().unwrap().to_owned();
    assert_ne!(second, first);
    assert_eq!(
        (
            edited["value"].clone(),
            edited["origin"].clone(),
            edited["type"].clone()
        ),
        (json!("Answer in English."), json!("stated"), json!("preference"))
    );
    let (status, versions) = server
        .send(Method::GET, &format!("/memories/{second}/history"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{versions}");
    let said: Vec<&str> = versions["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| memory["value"].as_str().unwrap())
        .collect();
    assert_eq!(said, ["Answer in French.", "Answer in English."]);
    let (status, _) = server
        .send(
            Method::PUT,
            &format!("/memories/{first}"),
            Some(&json!({"value": "Again."})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a replaced version is not edited");
    let (status, _) = server
        .send(
            Method::PUT,
            &format!("/memories/{second}"),
            Some(&json!({"value": "  "})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = server.send(Method::GET, "/memories/9999/history", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Set aside once.
    let (_, other) = server
        .send(
            Method::POST,
            "/memories",
            Some(&written("fact", "", "Lives in Cotonou.")),
        )
        .await;
    let other = other["id"].as_str().unwrap().to_owned();
    let (status, _) = server
        .send(Method::POST, &format!("/memories/{other}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server
        .send(Method::POST, &format!("/memories/{other}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "set aside already");

    // The export holds every memory, whatever its status.
    let (status, exported) = server.send(Method::GET, "/memories/export", None).await;
    assert_eq!((status, exported["count"].clone()), (StatusCode::OK, json!(3)));
    let markdown = server.text("/memories/export?format=md").await;
    assert!(markdown.starts_with("# Memories\n\nExported "), "{markdown}");
    for part in [
        "## Active",
        "## Replaced",
        "## Set aside",
        "### preference",
        &format!("- Answer in English. _(#{second}, stated, "),
        &format!(", replaces #{first})_"),
        "- Lives in Cotonou.",
    ] {
        assert!(markdown.contains(part), "{part:?} in {markdown}");
    }

    // Deleting everything needs its confirmation.
    let (status, _) = server.send(Method::DELETE, "/memories", Some(&json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, deleted) = server
        .send(Method::DELETE, "/memories", Some(&json!({"confirm": "delete all"})))
        .await;
    assert_eq!((status, deleted["deleted"].clone()), (StatusCode::OK, json!(3)));
    assert!(server.memories().await.is_empty());
}

#[tokio::test]
async fn a_memory_written_by_hand_can_go_to_a_project() {
    let (server, host) = start_with(Arc::new(MemoryRecords::new())).await;
    let folder = tempfile::tempdir().unwrap();
    let project = host.projects().add("Shop", folder.path()).unwrap();
    let mut body = written("decision", "", "The shop ships within Benin.");
    body["project"] = json!(project.id);
    let (status, kept) = server.send(Method::POST, "/memories", Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(
        (
            kept["scope"]["kind"].clone(),
            kept["scope"]["id"].clone(),
            kept["origin"].clone()
        ),
        (json!("project"), json!(project.id), json!("stated"))
    );
    body["project"] = json!("no-such-project");
    let (status, _) = server.send(Method::POST, "/memories", Some(&body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an unknown project is refused");
    let (_, mine) = server
        .send(
            Method::POST,
            "/memories",
            Some(&written("fact", "", "Lives in Cotonou.")),
        )
        .await;
    assert_eq!(mine["scope"]["kind"], "user");
    let (_, all) = server.send(Method::GET, "/memories", None).await;
    assert_eq!(all["count"], 2, "the person's and the project's listed together: {all}");
}
