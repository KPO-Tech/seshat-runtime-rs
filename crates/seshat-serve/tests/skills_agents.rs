//! The Skills page's and the agents' routes on a real port (14.8c4b): a skill's content, tree and files (nothing
//! outside its folder), turned off, deleted from the host's own folder only; skill sources as the Go backend had them
//! (nothing used until reviewed, validated by source, a folder kept until removed, tool-specific skills flagged,
//! Claude Code's folder from its variable); agent presets added, changed and deleted; and the refusals.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "skills-token";

struct Server {
    base: String,
    client: EgressClient,
    dir: tempfile::TempDir,
}

async fn start() -> Server {
    start_with(tempfile::tempdir().unwrap(), Arc::new(|_: &str| None)).await
}

/// A server whose host reads its variables from `env` (where Claude Code's and Codex's skills are).
async fn start_with(dir: tempfile::TempDir, env: Arc<seshat_host::EnvLookup>) -> Server {
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap().with_env(env));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(host, listener, ServeConfig::new(TOKEN), std::future::pending()));
    Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
        dir,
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

    /// A download read as bytes, with the kind it announces: what the chat's viewers take.
    async fn send_raw(&self, path: &str) -> (StatusCode, Option<String>, Vec<u8>) {
        let response = self
            .client
            .request(Method::GET, &format!("{}/api/v1{path}", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let kind = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        (status, kind, response.bytes().await.unwrap().to_vec())
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.send(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
        body
    }

    /// The skills listed, by name, with whether each is on.
    async fn skills(&self) -> Vec<(String, bool)> {
        self.get("/skills").await["skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|skill| (skill["name"].as_str().unwrap().to_owned(), skill["enabled"] == true))
            .collect()
    }
}

fn write_skill(root: &Path, name: &str, description: &str) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nDo the thing.\n"),
    )
    .unwrap();
}

#[tokio::test]
async fn a_skill_is_read_its_files_kept_inside_it_turned_off_and_deleted_from_the_hosts_folder() {
    let server = start().await;
    let own = server.dir.path().join("data").join("skills");
    write_skill(&own, "alpha", "Writes alpha reports.");
    std::fs::create_dir_all(own.join("alpha").join("refs").join("deep")).unwrap();
    std::fs::write(own.join("alpha").join("refs").join("notes.md"), "# Notes\n").unwrap();
    std::fs::write(own.join("alpha").join("refs").join("deep").join("x.txt"), "x").unwrap();
    std::fs::write(server.dir.path().join("secret.txt"), "not the skill's").unwrap();
    assert_eq!(server.skills().await, [("alpha".to_owned(), true)]);

    let content = server.get("/skills/alpha/content").await;
    assert!(
        content["content"].as_str().unwrap().contains("Do the thing."),
        "{content}"
    );
    assert_eq!(
        server.get("/skills/alpha/tree").await["tree"],
        json!([
            {"name": "refs", "path": "refs", "is_dir": true, "children": [
                {"name": "deep", "path": "refs/deep", "is_dir": true, "children": [
                    {"name": "x.txt", "path": "refs/deep/x.txt", "is_dir": false}
                ]},
                {"name": "notes.md", "path": "refs/notes.md", "is_dir": false}
            ]},
            {"name": "SKILL.md", "path": "SKILL.md", "is_dir": false}
        ])
    );
    assert_eq!(
        server.get("/skills/alpha/file?path=refs/notes.md").await,
        json!({"content": "# Notes\n"})
    );
    for outside in ["../../../secret.txt", "..%2F..%2F..%2Fsecret.txt", "refs"] {
        let (status, body) = server
            .send(Method::GET, &format!("/skills/alpha/file?path={outside}"), None)
            .await;
        assert!(status.is_client_error(), "{outside}: {status} {body}");
        assert!(!body.to_string().contains("not the skill's"), "{body}");
    }

    // A PDF is not text: its bytes are served as they are, with the kind that makes the browser's viewer draw it,
    // and nothing outside the skill's folder is served.
    let pdf = b"%PDF-1.4\n% not utf-8 \xff\n";
    std::fs::write(own.join("alpha").join("brief.pdf"), pdf).unwrap();
    let (status, kind, bytes) = server.send_raw("/skills/alpha/raw?path=brief.pdf").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kind.as_deref(), Some("application/pdf"), "{kind:?}");
    assert_eq!(bytes, pdf);
    let (status, _, body) = server.send_raw("/skills/alpha/raw?path=../../../secret.txt").await;
    assert!(status.is_client_error(), "{status}");
    assert!(!String::from_utf8_lossy(&body).contains("not the skill's"));

    let (status, _) = server
        .send(Method::PUT, "/skills/alpha", Some(&json!({"enabled": false})))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(server.skills().await, [("alpha".to_owned(), false)]);
    let (status, _) = server
        .send(Method::PUT, "/skills/nobody", Some(&json!({"enabled": false})))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = server.send(Method::DELETE, "/skills/alpha", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!own.join("alpha").exists(), "its folder went with it");
    assert!(server.skills().await.is_empty());
    let (status, _) = server.send(Method::DELETE, "/skills/alpha", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A full path that names nothing, in the form this platform reads as full (`C:/...` is a relative name on Unix).
fn missing_folder() -> &'static str {
    if cfg!(windows) {
        "C:/no/such/skills"
    } else {
        "/no/such/skills"
    }
}

#[tokio::test]
async fn a_source_gives_nothing_until_its_skills_are_reviewed_and_validated_and_is_kept_until_removed() {
    let server = start().await;
    let added = server.dir.path().join("my skills");
    write_skill(&added, "beta", "Beta work.");
    write_skill(&added, "gamma", "Gamma work.");
    write_skill(&added, "deck", "Calls mcp__slides__create to make a deck.");
    let path = added.display().to_string();
    assert_eq!(server.get("/skills/sources").await["folders"], json!([]));

    for (folder, why) in [("relative/skills", "full path"), (missing_folder(), "exists")] {
        let (status, refused) = server
            .send(Method::PUT, "/skills/sources", Some(&json!({"folders": [folder]})))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(refused.to_string().contains(why), "{refused}");
    }
    let (status, sources) = server
        .send(Method::PUT, "/skills/sources", Some(&json!({"folders": [path]})))
        .await;
    assert_eq!(status, StatusCode::OK, "{sources}");
    assert_eq!(
        sources["folders"],
        json!([{"path": path, "exists": true, "skill_count": 3, "selected": 0}])
    );
    assert!(
        server.skills().await.is_empty(),
        "nothing reaches the agent before it is validated"
    );

    // A first look: all checked but the skill made for another tool's apps, which says why.
    let (status, scanned) = server
        .send(Method::POST, "/skills/sources/scan", Some(&json!({"source": path})))
        .await;
    assert_eq!(status, StatusCode::OK, "{scanned}");
    let checked: Vec<(String, bool)> = scanned["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|skill| (skill["name"].as_str().unwrap().to_owned(), skill["selected"] == true))
        .collect();
    assert_eq!(
        checked,
        [
            ("beta".to_owned(), true),
            ("deck".to_owned(), false),
            ("gamma".to_owned(), true)
        ]
    );
    assert!(
        scanned["skills"][1]["flag"].as_str().unwrap().contains("mcp__"),
        "{scanned}"
    );

    // Only beta validated: it alone is used, and says where it comes from.
    let (_, sources) = server
        .send(
            Method::PUT,
            "/skills/sources",
            Some(&json!({"selection": {path.clone(): ["beta"]}})),
        )
        .await;
    assert_eq!(sources["folders"][0]["selected"], 1);
    assert_eq!(server.skills().await, [("beta".to_owned(), true)]);
    assert_eq!(server.get("/skills").await["skills"][0]["source"], "localFolder");
    let (_, again) = server
        .send(Method::POST, "/skills/sources/scan", Some(&json!({"source": path})))
        .await;
    assert_eq!(
        again["skills"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|skill| skill["selected"] == true)
            .count(),
        1,
        "a second look shows what was validated: {again}"
    );

    let (status, refused) = server.send(Method::DELETE, "/skills/beta", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        added.join("beta").join("SKILL.md").exists(),
        "never deleted from the person's folder"
    );

    // Nothing checked: nothing used, the folder still listed; removing it is what takes it away.
    let (_, sources) = server
        .send(
            Method::PUT,
            "/skills/sources",
            Some(&json!({"selection": {path.clone(): []}})),
        )
        .await;
    assert_eq!(
        sources["folders"],
        json!([{"path": path, "exists": true, "skill_count": 3, "selected": 0}])
    );
    assert!(server.skills().await.is_empty());
    let (_, sources) = server
        .send(Method::PUT, "/skills/sources", Some(&json!({"folders": []})))
        .await;
    assert_eq!(sources["folders"], json!([]));
    let (status, _) = server
        .send(Method::POST, "/skills/sources/scan", Some(&json!({"source": path})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a folder no longer added is no source");
}

#[tokio::test]
async fn claude_codes_folder_comes_from_its_own_variable_and_its_validated_skills_are_used() {
    let dir = tempfile::tempdir().unwrap();
    let claude = dir.path().join("claude config");
    write_skill(&claude.join("skills"), "review", "Reviews a change.");
    let config = claude.display().to_string();
    let env = move |name: &str| (name == "CLAUDE_CONFIG_DIR").then(|| config.clone());
    let server = start_with(dir, Arc::new(env)).await;

    let tools = server.get("/skills/sources").await["tools"].clone();
    let claude_code = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "claude_code")
        .unwrap();
    assert_eq!(
        (
            claude_code["detected"].clone(),
            claude_code["skill_count"].clone(),
            claude_code["selected"].clone()
        ),
        (json!(true), json!(1), json!(0)),
        "{claude_code}"
    );
    let codex = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "codex")
        .unwrap();
    assert_eq!(codex["detected"], false, "no CODEX_HOME and no home here: {codex}");

    let (status, _) = server
        .send(
            Method::PUT,
            "/skills/sources",
            Some(&json!({"selection": {"claude_code": ["review"]}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(server.skills().await, [("review".to_owned(), true)]);
    assert_eq!(server.get("/skills").await["skills"][0]["source"], "claudeCode");
}

#[tokio::test]
async fn agent_presets_are_added_changed_and_deleted() {
    let server = start().await;
    assert_eq!(server.get("/agents").await, json!({"count": 0, "agents": []}));
    let writer = json!({
        "slug": "writer", "name": "Writer", "when_to_use": "For long texts.",
        "system_prompt": "Write clearly.", "tools": [], "max_turns": 5, "icon": "pen",
    });
    let (status, made) = server.send(Method::POST, "/agents", Some(&writer)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(
        (
            made["tools"].clone(),
            made["max_turns"].clone(),
            made["source"].clone(),
            made["enabled"].clone()
        ),
        (json!([]), json!(5), json!("user"), json!(true)),
        "no tool listed means every tool: {made}"
    );
    let (status, _) = server.send(Method::POST, "/agents", Some(&writer)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let mut changed = writer.clone();
    changed["tools"] = json!(["read_file", "web_*"]);
    changed["enabled"] = json!(false);
    let (status, saved) = server.send(Method::PUT, "/agents/writer", Some(&changed)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        (saved["tools"].clone(), saved["enabled"].clone()),
        (json!(["read_file", "web_*"]), json!(false))
    );
    assert_eq!(server.get("/agents").await["count"], 1);

    let (status, _) = server.send(Method::PUT, "/agents/nobody", Some(&writer)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, refused) = server
        .send(Method::POST, "/agents", Some(&json!({"slug": "Bad Slug", "name": "x"})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let (status, _) = server.send(Method::DELETE, "/agents/writer", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server.send(Method::DELETE, "/agents/writer", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_skill_that_cannot_be_read_is_named_with_why_beside_the_list() {
    let server = start().await;
    let own = server.dir.path().join("data").join("skills");
    write_skill(&own, "notes", "Keeps notes.");
    std::fs::create_dir_all(own.join("broken")).unwrap();
    std::fs::write(own.join("broken").join("SKILL.md"), "no header at all").unwrap();

    let listed = server.get("/skills").await;
    assert_eq!(listed["skills"].as_array().unwrap().len(), 1, "{listed}");
    let problems = listed["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{listed}");
    assert!(problems[0]["path"].as_str().unwrap().ends_with("SKILL.md"), "{listed}");
    assert!(problems[0]["message"].as_str().unwrap().contains("header"), "{listed}");
}
