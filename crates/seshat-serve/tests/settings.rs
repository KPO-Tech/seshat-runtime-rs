//! The settings routes and the chat's side panels, on a real port: providers and their models, preferences, the system
//! status, attached files, plans and the `ChatGPT` sign-in.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_model_api::{Model, ScriptedModel, Turn};
use seshat_model_catalog::{Catalog, Model as CatalogModel, Protocol, Provider};
use seshat_serve::{ServeConfig, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TOKEN: &str = "settings-token";

struct Server {
    base: String,
    client: EgressClient,
    host: Arc<Host>,
    dir: tempfile::TempDir,
}

fn catalog() -> Catalog {
    let mut catalog = Catalog::new("test");
    let mut openai = Provider::new("openai", "OpenAI");
    openai.protocol = Some(Protocol::OpenAiCompatible);
    openai.base_url = Some("https://api.openai.com/v1".into());
    openai.env = vec!["SESHAT_TEST_NO_SUCH_KEY".into()];
    for (id, window) in [("gpt-big", 400_000), ("gpt-small", 128_000)] {
        let mut model = CatalogModel::new(id, id.to_uppercase());
        model.context_window = window;
        openai.models.insert(id.into(), model);
    }
    catalog.insert(openai);
    let mut stranger = Provider::new("stranger", "Stranger");
    stranger.protocol = Some(Protocol::OpenAiCompatible);
    stranger.base_url = Some("https://stranger.example/v1".into());
    stranger.verified = false;
    catalog.insert(stranger);
    catalog
}

async fn start_with(model: Option<Arc<dyn Model>>, issuer: Option<&str>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let mut host = Host::open(dir.path().join("data"))
        .unwrap()
        .with_catalog(Arc::new(catalog()));
    if let Some(issuer) = issuer {
        host = host.with_chatgpt_issuer(issuer);
    }
    let host = Arc::new(host);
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

async fn start() -> Server {
    start_with(None, None).await
}

impl Server {
    async fn send(&self, method: Method, path: &str, body: Option<&Value>) -> Response {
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
        request.timeout(Duration::from_secs(20)).send().await.unwrap()
    }

    async fn get(&self, path: &str) -> Response {
        self.send(Method::GET, path, None).await
    }

    async fn post(&self, path: &str, body: &Value) -> Response {
        self.send(Method::POST, path, Some(body)).await
    }

    async fn put(&self, path: &str, body: &Value) -> Response {
        self.send(Method::PUT, path, Some(body)).await
    }

    async fn delete(&self, path: &str) -> Response {
        self.send(Method::DELETE, path, None).await
    }
}

async fn json(response: Response) -> Value {
    serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
}

/// A tiny server that answers every request with a status and a body.
async fn answering(status: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 8192];
                let _ = socket.read(&mut buffer).await;
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    url
}

#[tokio::test]
async fn the_status_and_the_job_list_are_answered_for_the_pages_that_ask_at_start() {
    let server = start().await;
    let status = json(server.get("/system/status").await).await;
    assert_eq!(status["mode"], "standalone");
    assert_eq!(status["sandbox_confined"], false);
    let tasks = json(server.get("/tasks").await).await;
    assert_eq!(
        (tasks["tasks"].as_array().unwrap().len(), tasks["active"].as_u64()),
        (0, Some(0))
    );
}

#[tokio::test]
async fn preferences_are_kept_and_memory_follows_the_host() {
    let server = start().await;
    let defaults = json(server.get("/users/me/preferences").await).await;
    assert_eq!(defaults["preferred_name"], "");
    assert_eq!(defaults["memory_enabled"].as_bool(), Some(false));
    assert!(
        defaults["rich_answers_enabled"].is_null(),
        "never chosen: Automatic (14.17b)"
    );
    assert_eq!(defaults["natural_writing_enabled"], false);

    let saved = json(
        server
            .put(
                "/users/me/preferences",
                &json!({
                    "preferred_name": "Ana", "profession": "pilot", "memory_enabled": true,
                    "natural_writing_enabled": true, "rich_families": {"tables": "off"},
                    "rich_family_words": {"x": 1}, "updated_at": 5, "user_id": "someone-else"
                }),
            )
            .await,
    )
    .await;
    assert_eq!(saved["preferred_name"], "Ana");
    assert_eq!(
        (
            saved["memory_enabled"].as_bool(),
            saved["natural_writing_enabled"].as_bool()
        ),
        (Some(true), Some(true))
    );
    assert_eq!(saved["rich_families"], json!({"tables": "off"}));
    // The limits of a long task (17.10): null until chosen, then what was saved, and null puts a choice back.
    assert!(
        defaults["max_turns"].is_null() && defaults["fallback_model"].is_null() && defaults["summary_model"].is_null()
    );
    let long_tasks = json(
        server
            .put(
                "/users/me/preferences",
                &json!({
                    "max_turns": 150,
                    "fallback_model": {"provider": "setting-2", "model": "backup"},
                    "summary_model": {"provider": "setting-1", "model": "small"}
                }),
            )
            .await,
    )
    .await;
    assert_eq!(long_tasks["max_turns"], 150);
    assert_eq!(
        long_tasks["fallback_model"],
        json!({"provider": "setting-2", "model": "backup"})
    );
    assert_eq!(
        long_tasks["summary_model"],
        json!({"provider": "setting-1", "model": "small"})
    );
    let cleared = json(
        server
            .put(
                "/users/me/preferences",
                &json!({"max_turns": null, "fallback_model": null}),
            )
            .await,
    )
    .await;
    assert!(cleared["max_turns"].is_null() && cleared["fallback_model"].is_null());
    assert_eq!(cleared["summary_model"]["model"], "small", "what was not sent is kept");
    // Read only: the words each family of rich answer components adds to the prompt (14.16b), whatever the page sends.
    assert_eq!(saved["rich_family_words"], json!(seshat_host::rich_family_words()));
    assert_eq!(
        saved["rich_family_words"].as_object().map(serde_json::Map::len),
        Some(5)
    );
    assert_eq!(saved["user_id"], "local", "read only");
    assert!(
        server.host.memory_settings().unwrap().enabled,
        "the memory switch is the host's"
    );

    // Rich answers turned off, then set back to Automatic with null.
    let off = json(
        server
            .put("/users/me/preferences", &json!({"rich_answers_enabled": false}))
            .await,
    )
    .await;
    assert_eq!(off["rich_answers_enabled"], false);
    let automatic = json(
        server
            .put("/users/me/preferences", &json!({"rich_answers_enabled": null}))
            .await,
    )
    .await;
    assert!(automatic["rich_answers_enabled"].is_null(), "{automatic}");

    // A page that sends back only what it changed keeps the rest.
    let patched = json(server.put("/users/me/preferences", &json!({"about": "I fly"})).await).await;
    assert_eq!(
        (patched["about"].as_str(), patched["preferred_name"].as_str()),
        (Some("I fly"), Some("Ana"))
    );
}

#[tokio::test]
async fn a_provider_is_set_up_made_the_default_given_a_key_and_removed() {
    let server = start().await;
    let created = server
        .post(
            "/settings/providers",
            &json!({"provider": "openai", "name": "My OpenAI", "auth_kind": "api_key", "api_key": "sk-secret-123"}),
        )
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let setting = json(created).await;
    assert_eq!(
        (
            setting["id"].as_str(),
            setting["provider"].as_str(),
            setting["name"].as_str(),
            setting["auth_kind"].as_str()
        ),
        (Some("openai"), Some("openai"), Some("My OpenAI"), Some("api_key"))
    );
    assert_eq!(
        (setting["has_api_key"].as_bool(), setting["is_default"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(setting["connection_status"], "connected");
    assert_eq!(setting["base_url"], "https://api.openai.com/v1");
    let settings_file = std::fs::read_to_string(server.dir.path().join("data").join("settings.json")).unwrap();
    assert!(
        !settings_file.contains("sk-secret-123"),
        "the key is in the secrets, not the settings"
    );

    let list = json(server.get("/settings/providers").await).await;
    assert_eq!(list["count"], 1);

    let made = json(server.post("/settings/providers/openai/set-default", &json!({})).await).await;
    assert_eq!(made["is_default"], true);
    assert_eq!(made["model_id"], "gpt-big", "the catalogue's default model");
    assert_eq!(server.host.providers().selection().unwrap().unwrap().model, "gpt-big");

    let models = json(server.get("/settings/providers/openai/models").await).await;
    assert_eq!(models["count"], 2);
    let big = models["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model_id"] == "gpt-big")
        .unwrap();
    assert_eq!(
        (
            big["context_window"].as_u64(),
            big["is_default"].as_bool(),
            big["source"].as_str()
        ),
        (Some(400_000), Some(true), Some("catalog"))
    );
    assert_eq!(big["provider_setting_id"], "openai");

    let renamed = json(
        server
            .put(
                "/settings/providers/openai",
                &json!({"name": "Work", "model_id": "gpt-small"}),
            )
            .await,
    )
    .await;
    assert_eq!(
        (renamed["name"].as_str(), renamed["model_id"].as_str()),
        (Some("Work"), Some("gpt-small"))
    );

    assert_eq!(
        server.delete("/settings/providers/openai").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        server.get("/settings/providers/openai").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        server.delete("/settings/providers/openai").await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(
        server.host.providers().selection().unwrap().is_none(),
        "the default went with it"
    );
}

#[tokio::test]
async fn the_other_ways_to_set_a_provider_up_and_what_is_refused() {
    let server = start().await;
    let refused = server
        .post("/settings/providers", &json!({"provider": "stranger"}))
        .await;
    assert_eq!(
        refused.status(),
        StatusCode::BAD_REQUEST,
        "a provider the catalogue does not vouch for needs its address"
    );
    assert_eq!(
        server
            .post("/settings/providers", &json!({"provider": ""}))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let confirmed = json(
        server
            .post("/settings/providers", &json!({"provider": "stranger", "name": "Stranger", "base_url": "https://stranger.example/v1/", "api_key": "k"}))
            .await,
    )
    .await;
    assert_eq!(confirmed["base_url"], "https://stranger.example/v1");

    let ollama = json(server.post("/settings/providers", &json!({"provider": "ollama"})).await).await;
    assert_eq!(
        (ollama["auth_kind"].as_str(), ollama["base_url"].as_str()),
        (Some("none"), Some("http://localhost:11434"))
    );
    let chatgpt = json(
        server
            .post("/settings/providers", &json!({"provider": "chatgpt"}))
            .await,
    )
    .await;
    assert_eq!(chatgpt["auth_kind"], "oauth");
    assert_eq!(chatgpt["has_api_key"], false);
    assert_eq!(
        server
            .post("/settings/providers/ghost/set-default", &json!({}))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        server
            .post("/settings/providers/stranger/set-default", &json!({}))
            .await
            .status(),
        StatusCode::BAD_REQUEST,
        "no model is known for it yet"
    );
}

#[tokio::test]
async fn the_catalogue_is_offered_as_main_providers_and_the_rest() {
    let server = start().await;
    let choices = json(server.get("/settings/providers/catalog").await).await;
    let main: Vec<&str> = choices["main"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        main,
        ["openai", "chatgpt", "ollama", "llamacpp", "vllm"],
        "anthropic is not in this test catalogue"
    );
    let openai = &choices["main"][0];
    assert_eq!(
        (openai["auth_type"].as_str(), openai["model_count"].as_u64()),
        (Some("api_key"), Some(2))
    );
    assert_eq!(choices["main"][1]["auth_type"], "oauth");
    let more = choices["more"].as_array().unwrap();
    assert_eq!(more.len(), 1);
    assert_eq!(
        (more[0]["id"].as_str(), more[0]["unverified"].as_bool()),
        (Some("stranger"), Some(true)),
        "offered, marked as untried"
    );

    let catalog = json(server.get("/models").await).await;
    assert_eq!(catalog["count"], 1);
    assert_eq!(catalog["providers"][0]["name"], "openai");
    assert_eq!(catalog["providers"][0]["models"][0]["id"], "gpt-big");
}

#[tokio::test]
async fn a_key_is_checked_and_the_models_are_synced_against_the_provider_itself() {
    let server = start().await;
    let ok = answering(
        "200 OK",
        r#"{"data":[{"id":"live-a"},{"id":"text-embedding-x"},{"id":"live-b"}]}"#,
    )
    .await;
    let check = |url: &str, key: &str| json!({"provider": "stranger", "base_url": url, "api_key": key});
    assert_eq!(
        json(server.post("/settings/providers/check-key", &check(&ok, "good")).await).await["status"],
        "ok"
    );
    let rejected = answering("401 Unauthorized", "{}").await;
    assert_eq!(
        json(
            server
                .post("/settings/providers/check-key", &check(&rejected, "bad"))
                .await
        )
        .await["status"],
        "rejected"
    );
    let dead = json(
        server
            .post("/settings/providers/check-key", &check("http://127.0.0.1:1", "k"))
            .await,
    )
    .await;
    assert_eq!(dead["status"], "unreachable");
    let none = json(
        server
            .post("/settings/providers/check-key", &json!({"provider": "openai"}))
            .await,
    )
    .await;
    assert_eq!(
        none["status"], "unchecked",
        "a hosted provider without a key is not called"
    );

    server
        .post(
            "/settings/providers",
            &json!({"provider": "stranger", "name": "Local", "base_url": ok, "api_key": "good"}),
        )
        .await;
    let synced = json(
        server
            .post("/settings/providers/stranger/models/sync", &json!({}))
            .await,
    )
    .await;
    assert_eq!(synced["synced"], true);
    let ids: Vec<&str> = synced["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["model_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["live-a", "live-b"], "the embedding model is left out");
    assert_eq!(synced["models"][0]["source"], "user");

    let model = json(
        server
            .post(
                "/settings/providers/stranger/models",
                &json!({"model_id": "my-own", "display_name": "Mine", "context_window": 8192, "is_default": true}),
            )
            .await,
    )
    .await;
    assert_eq!(
        (
            model["model_id"].as_str(),
            model["display_name"].as_str(),
            model["is_default"].as_bool()
        ),
        (Some("my-own"), Some("Mine"), Some(true))
    );
    let after = json(server.get("/settings/providers/stranger/models").await).await;
    let listed: Vec<&str> = after["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["model_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        ["live-a", "live-b", "my-own"],
        "what the provider's own list gave is kept, with the custom model"
    );
    assert_eq!(
        server
            .post("/settings/providers/stranger/models", &json!({}))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn files_are_uploaded_by_multipart_listed_read_back_and_deleted() {
    let server = start().await;
    let session = server
        .host
        .sessions()
        .create(seshat_host::NewSession::default())
        .await
        .unwrap()
        .id;
    let upload = |name: &str, kind: &str, bytes: &[u8]| {
        let mut body = format!("--XBOUND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n").into_bytes();
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n--XBOUND--\r\n");
        let path = format!("{}/api/v1/sessions/{session}/files", server.base);
        server
            .client
            .post(&path)
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .header(
                CONTENT_TYPE,
                HeaderValue::from_static("multipart/form-data; boundary=XBOUND"),
            )
            .body(body)
    };
    let response = upload("report.pdf", "application/pdf", b"%PDF-1 data")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let file = json(response).await;
    assert_eq!(
        (
            file["filename"].as_str(),
            file["content_type"].as_str(),
            file["size"].as_u64()
        ),
        (Some("report.pdf"), Some("application/pdf"), Some(11))
    );
    assert_eq!(file["category"], "documents");
    let local = file["local_path"].as_str().unwrap();
    assert_eq!(
        std::fs::read(local).unwrap(),
        b"%PDF-1 data",
        "the agent is given this path"
    );
    let id = file["id"].as_str().unwrap().to_owned();

    let picture = json(upload("photo.PNG", "image/png", b"png").send().await.unwrap()).await;
    assert_eq!(picture["category"], "images");
    let other = json(
        upload("data.bin", "application/octet-stream", b"x")
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(other["category"], "other");

    let list = json(server.get(&format!("/sessions/{session}/files")).await).await;
    assert_eq!(list["count"], 3);
    let meta = json(server.get(&format!("/files/{id}")).await).await;
    assert_eq!(meta["filename"], "report.pdf");
    let content = server.get(&format!("/files/{id}/content")).await;
    assert_eq!(content.headers()["content-type"], "application/pdf");
    assert_eq!(content.bytes().await.unwrap().as_ref(), b"%PDF-1 data");

    assert_eq!(
        server.delete(&format!("/files/{id}")).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        server.get(&format!("/files/{id}")).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        server.delete(&format!("/files/{id}")).await.status(),
        StatusCode::NOT_FOUND
    );

    let ghost = format!("{}/api/v1/sessions/session-404/files", server.base);
    let missing = server
        .client
        .post(&ghost)
        .header(
            reqwest::header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
        )
        .header(
            CONTENT_TYPE,
            HeaderValue::from_static("multipart/form-data; boundary=XBOUND"),
        )
        .body(
            "--XBOUND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\r\nx\r\n--XBOUND--\r\n",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

async fn patch_plan(server: &Server, id: &str, body: Value) -> Response {
    server.send(Method::PATCH, &format!("/plans/{id}"), Some(&body)).await
}

#[tokio::test]
async fn a_plan_is_read_edited_and_decided_by_its_id() {
    let model: Arc<dyn Model> = Arc::new(ScriptedModel::new([
        Turn::tool_call(
            "c1",
            "submit_plan",
            json!({"slug": "essay", "content": "# Plan\n1. Intro"}),
        ),
        Turn::text("The plan is ready."),
    ]));
    let server = start_with(Some(model), None).await;
    let response = server
        .post(
            "/query/stream",
            &json!({"prompt": "plan the essay", "permission_mode": "smart"}),
        )
        .await;
    // Not in the autonomous mode (`bypass`), where the host approves a plan itself: the person decides here.
    let text = String::from_utf8_lossy(&response.bytes().await.unwrap()).into_owned();
    assert!(text.contains("plan.submitted"), "{text}");

    // 14.20a: a plan id names its session (`plan-1` was every session's first plan).
    let sessions = json(server.get("/sessions").await).await;
    let session = sessions["sessions"][0]["session_id"].as_str().unwrap().to_owned();
    let id = format!("plan-1-{session}");
    assert!(text.contains(&id), "{text}");
    let plan = json(server.get(&format!("/plans/{id}")).await).await;
    assert_eq!(
        (plan["slug"].as_str(), plan["status"].as_str(), plan["version"].as_u64()),
        (Some("essay"), Some("pending"), Some(1))
    );
    assert_eq!(plan["content"], "# Plan\n1. Intro");
    assert_eq!(plan["session_id"], session.as_str());

    let edited = json(patch_plan(&server, &id, json!({"content": "# Better plan"})).await).await;
    assert_eq!(
        (edited["content"].as_str(), edited["version"].as_u64()),
        (Some("# Better plan"), Some(2))
    );
    let rejected = json(patch_plan(&server, &id, json!({"status": "rejected"})).await).await;
    assert_eq!(rejected["status"], "rejected");
    let validated = json(patch_plan(&server, &id, json!({"status": "validated"})).await).await;
    assert_eq!(validated["status"], "validated");
    // Each version with how it ended (14.20a): the first as submitted, the edit rejected then approved.
    let versions: Vec<(u64, String, String)> = validated["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["version"].as_u64().unwrap(),
                v["status"].as_str().unwrap().to_owned(),
                v["content"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        versions,
        [
            (1, "pending".to_owned(), "# Plan\n1. Intro".to_owned()),
            (2, "validated".to_owned(), "# Better plan".to_owned())
        ]
    );
    assert!(
        !server
            .host
            .is_planning(&seshat_agent_loop::session::SessionId::new(&session))
            .unwrap(),
        "approving ends plan mode"
    );
    assert_eq!(
        patch_plan(&server, &id, json!({"status": "nonsense"})).await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(server.get("/plans/plan-99").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        server.get(&format!("/plans/plan-9-{session}")).await.status(),
        StatusCode::NOT_FOUND,
        "the session's, but not its plan"
    );
}

/// The sign-in service: a code, then the tokens.
async fn issuer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 16384];
                let n = socket.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let body = match path.as_str() {
                    "/api/accounts/deviceauth/usercode" => {
                        r#"{"device_auth_id":"d1","user_code":"WXYZ-9999","interval":"1"}"#
                    }
                    "/api/accounts/deviceauth/token" => r#"{"authorization_code":"a","code_verifier":"v"}"#,
                    "/oauth/token" => r#"{"access_token":"at","refresh_token":"rt","expires_in":3600}"#,
                    _ => "{}",
                };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    url
}

#[tokio::test]
async fn the_chatgpt_sign_in_is_started_followed_and_undone_from_the_page() {
    let server = start_with(None, Some(&issuer().await)).await;
    server
        .post("/settings/providers", &json!({"provider": "chatgpt"}))
        .await;
    let wrong = server.post("/settings/providers", &json!({"provider": "openai"})).await;
    assert_eq!(wrong.status(), StatusCode::CREATED);
    assert_eq!(
        server
            .post("/settings/providers/openai/oauth/start", &json!({}))
            .await
            .status(),
        StatusCode::BAD_REQUEST,
        "not a sign-in provider"
    );

    let challenge = json(server.post("/settings/providers/chatgpt/oauth/start", &json!({})).await).await;
    assert_eq!(
        (challenge["status"].as_str(), challenge["user_code"].as_str()),
        (Some("pending"), Some("WXYZ-9999"))
    );
    assert!(
        challenge["verification_url"]
            .as_str()
            .unwrap()
            .ends_with("/codex/device")
    );
    assert_eq!(challenge["poll_interval_seconds"], 1);

    let mut connected = false;
    for _ in 0..40 {
        let setting = json(server.post("/settings/providers/chatgpt/oauth/poll", &json!({})).await).await;
        if setting["connection_status"] == "connected" {
            assert_eq!(setting["has_api_key"], true);
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(connected, "the poll reports the sign-in once the code was accepted");

    let undone = json(server.delete("/settings/providers/chatgpt/oauth").await).await;
    assert_eq!(
        (undone["has_api_key"].as_bool(), undone["connection_status"].as_str()),
        (Some(false), Some("unconfigured"))
    );
}

#[tokio::test]
async fn the_local_engines_are_offered_set_up_without_a_key_and_asked_whether_they_answer() {
    let server = start().await;
    let choices = json(server.get("/settings/providers/catalog").await).await;
    let llama = choices["main"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "llamacpp")
        .unwrap();
    assert_eq!(
        (llama["auth_type"].as_str(), llama["base_url"].as_str()),
        (Some("none"), Some("http://localhost:8080/v1"))
    );

    // A llama-server at another address: set up with that address, no key, and it answers.
    let url = answering(
        "200 OK",
        r#"{"status":"ok","data":[{"id":"gemma.gguf","meta":{"n_ctx_train":4096,"size":1000}}]}"#,
    )
    .await;
    let made = server
        .post(
            "/settings/providers",
            &json!({"provider": "llamacpp", "base_url": format!("{url}/v1")}),
        )
        .await;
    assert!(made.status().is_success(), "{}", made.status());
    let made = json(made).await;
    assert_eq!(
        (made["auth_kind"].as_str(), made["connection_status"].as_str()),
        (Some("none"), Some("ready"))
    );

    let engines = json(server.get("/local/engines").await).await;
    let llama = engines["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "llamacpp")
        .unwrap();
    assert_eq!(llama["running"], true);
    assert_eq!(llama["url"], url);
    assert_eq!(llama["models"][0]["name"], "gemma.gguf");
    assert_eq!(llama["models"][0]["context_max"], 4096);
    assert_eq!(engines["engines"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn chatgpt_is_its_own_provider_and_a_provider_can_leave_the_chat() {
    let server = start().await;
    let created = server
        .post(
            "/settings/providers",
            &json!({"provider": "chatgpt", "name": "ChatGPT", "auth_kind": "oauth"}),
        )
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let chatgpt = json(created).await;
    assert_eq!(
        (
            chatgpt["provider"].clone(),
            chatgpt["auth_kind"].clone(),
            chatgpt["in_chat"].clone()
        ),
        (json!("chatgpt"), json!("oauth"), json!(true)),
        "the account is not the `openai` provider whose catalogue it reads: {chatgpt}"
    );

    let id = chatgpt["id"].as_str().unwrap().to_owned();
    let hidden = json(
        server
            .put(&format!("/settings/providers/{id}"), &json!({"in_chat": false}))
            .await,
    )
    .await;
    assert_eq!(hidden["in_chat"], json!(false));
    assert_ne!(
        hidden["connection_status"],
        json!("disabled"),
        "the status is the connection alone: {hidden}"
    );
    let listed = json(server.get("/settings/providers").await).await;
    let again = listed["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id.as_str())
        .unwrap();
    assert_eq!(again["in_chat"], json!(false), "kept");
    let shown = json(
        server
            .put(&format!("/settings/providers/{id}"), &json!({"in_chat": true}))
            .await,
    )
    .await;
    assert_eq!(shown["in_chat"], json!(true));
    let renamed = json(
        server
            .put(&format!("/settings/providers/{id}"), &json!({"name": "My ChatGPT"}))
            .await,
    )
    .await;
    assert_eq!(
        renamed["in_chat"],
        json!(true),
        "a change without `in_chat` leaves it as it is"
    );
}

#[tokio::test]
async fn an_embedding_choice_is_checked_before_the_search_relies_on_it() {
    let server = start().await;
    // Nothing named, nothing known, a kind with no embeddings: each says why.
    let missing = server
        .post("/settings/embedding/check", &json!({"provider": "ollama"}))
        .await;
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let ghost = server
        .post(
            "/settings/embedding/check",
            &json!({"provider": "ghost", "model_id": "bge-m3"}),
        )
        .await;
    assert_eq!(ghost.status(), StatusCode::BAD_REQUEST);
    assert!(json(ghost).await.to_string().contains("no provider"));

    // A provider that speaks OpenAI's embeddings, here a local server answering one vector of three numbers.
    let base = answering("200 OK", r#"{"data":[{"index":0,"embedding":[0.1,0.2,0.3]}]}"#).await;
    let created = server
        .post(
            "/settings/providers",
            &json!({"provider": "stranger", "name": "Mine", "base_url": base, "api_key": "k"}),
        )
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let found = json(
        server
            .post(
                "/settings/embedding/check",
                &json!({"provider": "stranger", "model_id": "some-embedder"}),
            )
            .await,
    )
    .await;
    assert_eq!(
        (found["ok"].as_bool(), found["dims"].as_u64()),
        (Some(true), Some(3)),
        "{found}"
    );
    assert!(found["millis"].is_u64());

    // The choice is a preference like the other models, and null puts it back.
    let saved = json(
        server
            .put(
                "/users/me/preferences",
                &json!({"embedding_model": {"provider": "stranger", "model": "some-embedder"}}),
            )
            .await,
    )
    .await;
    assert_eq!(saved["embedding_model"]["model"], "some-embedder");
    let cleared = json(
        server
            .put("/users/me/preferences", &json!({"embedding_model": null}))
            .await,
    )
    .await;
    assert!(cleared["embedding_model"].is_null());
}
