//! The browser routes on a real port (14.10b1, 14.10b2): the choice of where the agent's browser runs, the browsers
//! found on the machine, the network preset and the downloads folder, and the refusals. Choosing starts no browser.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "browser-token";

struct Server {
    base: String,
    client: EgressClient,
    dir: tempfile::TempDir,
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
        dir,
    }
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

    async fn get(&self, path: &str) -> Value {
        let response = self.send(Method::GET, path, None).await;
        assert_eq!(response.status(), StatusCode::OK, "GET {path}");
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
    }

    async fn choose(&self, choice: &str) -> (StatusCode, Value) {
        self.put(&json!({"choice": choice})).await
    }

    async fn put(&self, body: &Value) -> (StatusCode, Value) {
        let response = self.send(Method::PUT, "/settings/browser", Some(body)).await;
        let status = response.status();
        (
            status,
            serde_json::from_slice(&response.bytes().await.unwrap()).unwrap(),
        )
    }
}

#[tokio::test]
async fn the_choice_is_internal_by_default_and_only_a_drivable_installed_browser_can_be_chosen() {
    let server = start().await;
    let browser = server.get("/settings/browser").await;
    assert_eq!(browser["choice"], "internal", "the default: {browser}");
    assert_eq!(browser["internal_available"], false, "this host was given no browser");
    let installed = browser["installed"].as_array().unwrap().clone();
    for found in &installed {
        for field in ["id", "name", "path", "supported"] {
            assert!(found.get(field).is_some(), "{field} in {found}");
        }
        assert_eq!(
            found["supported"], true,
            "every known browser is driven, Firefox too: {found}"
        );
    }
    assert_eq!(
        server.get("/settings/browser/installed").await["browsers"],
        json!(installed)
    );

    let (status, refused) = server.choose("netscape").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        refused.to_string().contains("not a browser installed here"),
        "{refused}"
    );

    if installed.iter().any(|found| found["id"] == "firefox") {
        let (status, chosen) = server.choose("firefox").await;
        assert_eq!((status, chosen["choice"].clone()), (StatusCode::OK, json!("firefox")));
    }
    if let Some(drivable) = installed.iter().find(|found| found["supported"] == true) {
        let id = drivable["id"].as_str().unwrap();
        let (status, chosen) = server.choose(id).await;
        assert_eq!((status, chosen["choice"].clone()), (StatusCode::OK, json!(id)));
        assert_eq!(server.get("/settings/browser").await["choice"], id, "kept");
    }
    let (status, back) = server.choose("internal").await;
    assert_eq!((status, back["choice"].clone()), (StatusCode::OK, json!("internal")));
}

#[tokio::test]
async fn the_search_engine_of_the_address_bar_is_kept_and_checked() {
    let server = start().await;
    let browser = server.get("/settings/browser").await;
    assert_eq!(browser["search"], "bing", "{browser}");
    let engines = browser["search_engines"].as_array().unwrap();
    assert!(
        engines
            .iter()
            .any(|engine| engine["id"] == "brave" && engine["url"].as_str().unwrap().contains("q=")),
        "{browser}"
    );

    let (status, set) = server.put(&json!({"search": " Brave "})).await;
    assert_eq!((status, set["search"].clone()), (StatusCode::OK, json!("brave")));
    let (status, refused) = server.put(&json!({"search": "ask"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused.to_string().contains("not a search engine"), "{refused}");
    assert_eq!(
        server.get("/settings/browser").await["search"],
        "brave",
        "a refusal changes nothing"
    );
}

#[tokio::test]
async fn the_network_preset_and_the_downloads_folder_are_kept_and_checked() {
    let server = start().await;
    let browser = server.get("/settings/browser").await;
    assert_eq!(browser["network"], "default", "{browser}");
    assert_eq!(
        browser["network_presets"],
        json!(["default", "text_only", "aggressive"])
    );
    assert_eq!(browser["downloads"]["custom"], false, "{browser}");
    let default_folder = browser["downloads"]["folder"].as_str().unwrap().to_owned();
    assert!(
        default_folder.ends_with("downloads") && std::path::Path::new(&default_folder).is_absolute(),
        "{default_folder}"
    );

    let (status, set) = server.put(&json!({"network": "Text_Only"})).await;
    assert_eq!((status, set["network"].clone()), (StatusCode::OK, json!("text_only")));
    let (status, refused) = server.put(&json!({"network": "everything"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused.to_string().contains("not a network preset"), "{refused}");
    let (status, _) = server.put(&json!({"network": 3})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let chosen = server.dir.path().join("my downloads");
    let (status, set) = server.put(&json!({"downloads": chosen.display().to_string()})).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(
        set["downloads"],
        json!({"folder": chosen.display().to_string(), "custom": true})
    );
    let (status, refused) = server.put(&json!({"downloads": "relative/folder"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused.to_string().contains("full path"), "{refused}");

    let kept = server.get("/settings/browser").await;
    assert_eq!(kept["network"], "text_only", "a refusal changes nothing: {kept}");
    assert_eq!(kept["downloads"]["custom"], true, "{kept}");
    assert_eq!(kept["choice"], "internal", "the choice is left as it was");

    let (status, back) = server.put(&json!({"downloads": null, "network": "default"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(back["downloads"], json!({"folder": default_folder, "custom": false}));
    assert_eq!(back["network"], "default");
}

#[tokio::test]
async fn the_live_panel_streams_an_empty_view_and_refuses_input_without_a_page() {
    let server = start().await;
    let mut live = server.send(Method::GET, "/sessions/chat-1/browser/live", None).await;
    assert_eq!(live.status(), StatusCode::OK);
    let mut text = String::new();
    while !text.contains("\n\n") {
        let chunk = tokio::time::timeout(Duration::from_secs(10), live.chunk())
            .await
            .expect("an event in time")
            .unwrap()
            .expect("the stream goes on");
        text.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(text.starts_with("event: view\n"), "{text}");
    let data = text.lines().find_map(|line| line.strip_prefix("data: ")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(data).unwrap(),
        json!({"pages": [], "active": null, "person": false})
    );

    let server = &server;
    let input = |body: Value| async move {
        let response = server
            .send(Method::POST, "/sessions/chat-1/browser/input", Some(&body))
            .await;
        let status = response.status();
        (status, response.text().await.unwrap())
    };
    let (status, body) = input(json!({"type": "click", "x": 10, "y": 20})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.contains("no browser page"), "{body}");
    let (status, body) = input(json!({"type": "click", "x": "left"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("`x` must be a number"), "{body}");
    let (status, body) = input(json!({"type": "drag"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("unknown input `drag`"), "{body}");
    let (status, body) = input(json!({"type": "viewport", "width": 1280, "height": -5})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("`height` must be a whole number"), "{body}");
    let (status, body) = input(json!({"type": "open"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("`url` must be text"), "{body}");
}

#[tokio::test]
async fn the_browser_the_agent_is_given_is_one_choice_checked_and_kept() {
    let server = start().await;
    let browser = server.get("/settings/browser").await;
    assert_eq!(browser["agent"], "auto", "{browser}");
    assert_eq!(browser["agent_choices"], json!(["auto", "seshat", "playwright"]));
    // Nothing of Playwright runs in this host: whatever the choice, the agent is given Seshat's own browser.
    assert_eq!(browser["agent_now"], "seshat", "{browser}");

    let (status, set) = server.put(&json!({"agent": " Playwright "})).await;
    assert_eq!((status, set["agent"].clone()), (StatusCode::OK, json!("playwright")));
    assert_eq!(
        set["agent_now"], "seshat",
        "Playwright not running: not left with none: {set}"
    );
    let (status, refused) = server.put(&json!({"agent": "both"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused.to_string().contains("auto, seshat or playwright"), "{refused}");
    assert_eq!(server.get("/settings/browser").await["agent"], "playwright", "kept");
    let (status, set) = server.put(&json!({"agent": "seshat"})).await;
    assert_eq!((status, set["agent"].clone()), (StatusCode::OK, json!("seshat")));
}
