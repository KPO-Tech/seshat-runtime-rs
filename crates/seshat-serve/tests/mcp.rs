//! The MCP and sandbox routes on a real port (14.8c4a): servers kept, their secret values masked and kept, an import,
//! a reload that starts a real stdio server (this test binary, as `seshat-agent-mcp`'s tests do), its tools; the sandbox's
//! mode and folders, and the refusals.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead as _, Write as _};
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "mcp-token";
/// Set in the server's environment (one of its secret values): this binary then runs as an MCP server.
const FAKE: &str = "SESHAT_FAKE_MCP";

/// The MCP server, when this binary runs as one; a no-op test otherwise. Only the exact value `1` makes it one: a
/// secret lost and replaced by its mask would leave it silent, and the reload would say so.
#[test]
fn fake_server() {
    if std::env::var(FAKE).as_deref() != Ok("1") {
        if std::env::var_os(FAKE).is_some() {
            // Started by the host with a wrong value: an answer that is not a server's.
            std::process::exit(3);
        }
        return;
    }
    let mut out = std::io::stdout();
    // The test harness has written `test fake_server ... ` with no line end: a line of our own ends it, so the first
    // answer stands on a line of its own.
    writeln!(out).unwrap();
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = message.get("id") else { continue };
        let result = match message["method"].as_str() {
            Some("initialize") => json!({
                "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "child", "version": "1"}
            }),
            Some("tools/list") => json!({"tools": [
                {"name": "pid", "description": "The process id.", "inputSchema": {"type": "object"}},
                {"name": "echo", "description": "Says it back.", "inputSchema": {"type": "object"}}
            ]}),
            _ => continue,
        };
        writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result})).unwrap();
        out.flush().unwrap();
    }
    std::process::exit(0);
}

struct Server {
    base: String,
    client: EgressClient,
    dir: tempfile::TempDir,
    host: Arc<Host>,
}

async fn start() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
        dir,
        host,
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
        let response = request.timeout(Duration::from_secs(30)).send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.send(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
        body
    }

    /// A `POST` as the page sends a call with no argument: a JSON content type, and nothing in the body.
    async fn post_empty(&self, path: &str) -> (StatusCode, Value) {
        let response = self
            .client
            .request(Method::POST, &format!("{}/api/v1{path}", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

/// This test binary as a stdio MCP server, its switch in the environment values (a secret).
fn child() -> Value {
    json!({
        "name": "child",
        "display_name": "The child",
        "server_type": "stdio",
        "command": std::env::current_exe().unwrap().display().to_string(),
        "args": ["fake_server", "--exact", "--nocapture", "--test-threads=1"],
        "env": {FAKE: "1"},
        "timeout_secs": 20,
    })
}

#[tokio::test]
async fn servers_are_kept_their_secrets_masked_and_kept_reloaded_and_their_tools_listed() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let server = start().await;
    assert_eq!(server.get("/mcp/config").await, json!({"count": 0, "servers": []}));
    assert_eq!(server.get("/mcp/tools").await, json!({"tools": {}}));
    assert_eq!(
        server.get("/mcp/org-catalog").await,
        json!({"mcp_org_catalog": [], "count": 0})
    );

    let (status, made) = server.send(Method::POST, "/mcp/config", Some(&child())).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["id"], "child");
    assert_eq!(made["server_type"], "stdio");
    assert_eq!(
        made["env"],
        json!({FAKE: "••••••••"}),
        "a secret value is never read back"
    );
    assert_eq!(made["timeout_secs"], 20);
    let (status, _) = server.send(Method::POST, "/mcp/config", Some(&child())).await;
    assert_eq!(status, StatusCode::CONFLICT, "the same name twice");

    // The page's switch sends the whole server back, its masked values with it: the kept value stays.
    let mut off = made.clone();
    off["enabled"] = json!(false);
    let (status, saved) = server.send(Method::PUT, "/mcp/config/child", Some(&off)).await;
    assert_eq!((status, saved["enabled"].clone()), (StatusCode::OK, json!(false)));
    let (_, reloaded) = server.send(Method::POST, "/mcp/reload", Some(&json!({}))).await;
    assert_eq!(
        reloaded,
        json!({"reloaded": 0, "servers": []}),
        "a server off is not started"
    );
    let mut on = saved.clone();
    on["enabled"] = json!(true);
    server.send(Method::PUT, "/mcp/config/child", Some(&on)).await;

    let (status, reloaded) = server.send(Method::POST, "/mcp/reload", Some(&json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{reloaded}");
    assert_eq!(
        reloaded["servers"][0],
        json!({"name": "child", "ok": true, "error": null, "tools": 2, "source": "local"}),
        "it started, so its secret switch reached it: {reloaded}"
    );
    assert_eq!(reloaded["reloaded"], 1);
    assert_eq!(
        server.get("/mcp/tools").await,
        json!({"tools": {"child": [
            {"name": "pid", "description": "The process id."},
            {"name": "echo", "description": "Says it back."}
        ]}})
    );

    let (status, _) = server.send(Method::PUT, "/mcp/config/nobody", Some(&child())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, refused) = server
        .send(
            Method::POST,
            "/mcp/config",
            Some(&json!({"server_type": "stdio", "command": "x"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, refused) = server
        .send(
            Method::POST,
            "/mcp/config",
            Some(&json!({"name": "web", "server_type": "http", "url": "ftp://example.test/"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
}

#[tokio::test]
async fn servers_are_imported_from_the_body_or_the_hosts_mcp_json_and_deleted() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let server = start().await;
    let (status, refused) = server.send(Method::POST, "/mcp/config/import-json", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no body and no mcp.json: {refused}");
    assert!(refused.to_string().contains("no mcp.json"), "{refused}");

    let document = json!({"mcpServers": {"web search": {
        "url": "https://example.test/mcp", "headers": {"Authorization": "Bearer secret"}
    }}});
    let (status, imported) = server
        .send(Method::POST, "/mcp/config/import-json", Some(&document))
        .await;
    assert_eq!(
        (status, imported["imported"].clone()),
        (StatusCode::OK, json!(1)),
        "{imported}"
    );
    let listed = server.get("/mcp/config").await;
    let web = &listed["servers"][0];
    assert_eq!(
        (
            web["id"].clone(),
            web["display_name"].clone(),
            web["server_type"].clone()
        ),
        (json!("web_search"), json!("web search"), json!("http"))
    );
    assert_eq!(web["headers"], json!({"Authorization": "••••••••"}));
    assert!(!listed.to_string().contains("Bearer secret"), "{listed}");

    std::fs::write(
        server.dir.path().join("data").join("mcp.json"),
        json!({"mcpServers": {"files": {"command": "files-mcp", "args": ["--root", "."]}}}).to_string(),
    )
    .unwrap();
    // The page's button: a JSON content type and an empty body.
    let (status, imported) = server.post_empty("/mcp/config/import-json").await;
    assert_eq!(
        (status, imported["imported"].clone()),
        (StatusCode::OK, json!(1)),
        "{imported}"
    );
    assert_eq!(server.get("/mcp/config").await["count"], 2);

    // Visual Studio Code's shape: `servers`.
    let (status, imported) = server
        .send(
            Method::POST,
            "/mcp/config/import-json",
            Some(&json!({"servers": {"notes": {"command": "notes-mcp"}}})),
        )
        .await;
    assert_eq!(
        (status, imported["imported"].clone()),
        (StatusCode::OK, json!(1)),
        "{imported}"
    );
    assert_eq!(server.get("/mcp/config").await["count"], 3);
    let (status, _) = server.send(Method::DELETE, "/mcp/config/web_search", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = server.send(Method::DELETE, "/mcp/config/web_search", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(server.get("/mcp/config").await["count"], 2);
}

#[tokio::test]
async fn the_sandbox_mode_and_folders_are_kept_and_a_sandbox_that_cannot_start_is_refused() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let server = start().await;
    let sandbox = server.get("/settings/sandbox").await;
    assert_eq!(sandbox["mode"], "local");
    assert_eq!(sandbox["project_available"], false);
    assert_eq!(sandbox["direct_confined"], false);
    let reason = if seshat_host::sandbox_supported() {
        "no sandbox program"
    } else {
        "not available on this platform"
    };
    assert!(
        sandbox["project_unavailable_reason"].as_str().unwrap().contains(reason),
        "{sandbox}"
    );

    let (status, saved) = server
        .send(
            Method::PUT,
            "/settings/sandbox",
            Some(&json!({"deny_read": ["C:/secrets", " ", "D:/keys"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["deny_read"], json!(["C:/secrets", "D:/keys"]));

    let (status, refused) = server
        .send(Method::PUT, "/settings/sandbox", Some(&json!({"mode": "project"})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no sandbox program: {refused}");
    let (status, _) = server
        .send(Method::PUT, "/settings/sandbox", Some(&json!({"mode": "docker"})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let kept = server.get("/settings/sandbox").await;
    assert_eq!(
        (kept["mode"].clone(), kept["deny_read"].clone()),
        (json!("local"), json!(["C:/secrets", "D:/keys"])),
        "a refusal changes nothing"
    );
}

#[tokio::test]
async fn an_unsupported_platform_does_not_offer_the_project_sandbox() {
    if seshat_host::sandbox_supported() {
        return;
    }
    let server = start().await;
    let program = server.dir.path().join("data").join("seshat-sandboxd");
    std::fs::write(&program, b"not a program").unwrap();
    let mut settings = server.host.sandbox_settings().unwrap();
    settings.program = Some(program);
    server.host.set_sandbox_settings(&settings).unwrap();

    let sandbox = server.get("/settings/sandbox").await;
    assert_eq!(sandbox["project_available"], false);
    assert_eq!(sandbox["mode"], "local");
    assert!(
        sandbox["project_unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("not available on this platform"),
        "{sandbox}"
    );

    let (status, refused) = server
        .send(Method::PUT, "/settings/sandbox", Some(&json!({"mode": "project"})))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("not available on this platform"),
        "{refused}"
    );
    let kept = server.get("/settings/sandbox").await;
    assert_eq!(
        (kept["mode"].clone(), kept["project_available"].clone()),
        (json!("local"), json!(false))
    );
}

#[tokio::test]
async fn the_places_allowed_for_good_are_listed_and_taken_back() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let server = start().await;
    assert_eq!(server.get("/settings/allowed-places").await["places"], json!([]));
    let (status, missing) = server
        .send(Method::DELETE, "/settings/allowed-places?path=nowhere", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    let (status, _) = server.send(Method::DELETE, "/settings/allowed-places", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
