//! The web search routes on a real port (14.8c3), read as the page reads them (`webSearchTypes.ts`): the preferences,
//! the providers changed and tested from their cards, the domain catalogue and the log.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TOKEN: &str = "search-token";

struct Server {
    base: String,
    client: EgressClient,
    host: Arc<Host>,
    _dir: tempfile::TempDir,
}

async fn start(env: &[(&str, &str)]) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let env: HashMap<String, String> = env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    let host = Arc::new(
        Host::open(dir.path().join("data"))
            .unwrap()
            .with_env(Arc::new(move |name: &str| env.get(name).cloned())),
    );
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
        host,
        _dir: dir,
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
        json(response).await
    }

    async fn put(&self, path: &str, body: &Value) -> Response {
        self.send(Method::PUT, path, Some(body)).await
    }

    async fn post(&self, path: &str, body: &Value) -> Response {
        self.send(Method::POST, path, Some(body)).await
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

fn provider<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["provider"] == name)
        .unwrap_or_else(|| panic!("no {name} in {list}"))
}

#[tokio::test]
async fn the_preferences_are_read_and_saved_as_the_page_sends_them() {
    let server = start(&[]).await;
    let settings = server.get("/web/search/settings").await;
    for field in [
        "user_id",
        "enabled",
        "provider_setting_ids",
        "allow_env_fallback",
        "allowed_domains",
        "blocked_domains",
        "max_queries_per_day",
        "semantic_rerank",
        "org_allowed_domains",
        "org_blocked_domains",
    ] {
        assert!(settings.get(field).is_some(), "{field} in {settings}");
    }
    assert_eq!(
        (
            settings["enabled"].clone(),
            settings["allow_env_fallback"].clone(),
            settings["max_queries_per_day"].clone()
        ),
        (json!(true), json!(true), json!(0))
    );
    assert_eq!(settings["semantic_rerank"], json!(false), "off until asked: {settings}");

    // What the page's save sends.
    let saved = json(
        server
            .put(
                "/web/search/settings",
                &json!({
                    "enabled": false,
                    "allow_env_fallback": false,
                    "max_queries_per_day": 20,
                    "semantic_rerank": true,
                    "allowed_domains": ["https://www.Reuters.com/world", "bbc.com"],
                    "blocked_domains": [],
                    "provider_setting_ids": []
                }),
            )
            .await,
    )
    .await;
    assert_eq!(
        saved["allowed_domains"],
        json!(["reuters.com", "bbc.com"]),
        "cleaned: {saved}"
    );
    assert_eq!(
        (
            saved["enabled"].clone(),
            saved["allow_env_fallback"].clone(),
            saved["max_queries_per_day"].clone()
        ),
        (json!(false), json!(false), json!(20))
    );
    assert_eq!(saved["semantic_rerank"], json!(true), "{saved}");
    assert!(server.host.web_search().prefs().unwrap().semantic_rerank);
    assert_eq!(server.get("/web/search/settings").await, saved, "read back as saved");
    assert!(
        !server.host.web_search().prefs().unwrap().enabled,
        "the host's own preferences"
    );

    let refused = server
        .put("/web/search/settings", &json!({"max_queries_per_day": -1}))
        .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
}

/** The free key's page and plan (14.10j2b), and the keyless card (14.10j2), as the list gives them. */
fn free_key_and_keyless_cards(list: &Value) {
    // Where a free key is made (14.10j2b): a page and a line for the providers with a key, none for the others.
    let tavily = provider(list, "tavily");
    assert_eq!(tavily["signup_url"], "https://app.tavily.com/home");
    assert!(
        tavily["free_tier"].as_str().unwrap().contains("1,000 credits a month"),
        "{tavily}"
    );
    for none in ["keyless", "searxng"] {
        let card = provider(list, none);
        assert!(card["signup_url"].is_null() && card["free_tier"].is_null(), "{card}");
    }
    // The keyless sources (14.10j2): on and usable with nothing to give.
    let keyless = provider(list, "keyless");
    assert_eq!(
        (
            keyless["enabled"].clone(),
            keyless["usable"].clone(),
            keyless["requires_api_key"].clone(),
            keyless["requires_base_url"].clone()
        ),
        (json!(true), json!(true), json!(false), json!(false)),
        "{keyless}"
    );
}

#[tokio::test]
async fn every_provider_is_listed_and_one_is_set_up_from_its_card() {
    let server = start(&[]).await;
    let list = server.get("/web/search/providers").await;
    assert_eq!(list["count"], 7);
    let names: Vec<&str> = list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["provider"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["tavily", "exa", "brave", "jina", "langsearch", "searxng", "keyless"]
    );
    let priorities: Vec<u64> = list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["priority"].as_u64().unwrap())
        .collect();
    assert!(
        priorities.windows(2).all(|w| w[0] < w[1]),
        "the page sorts by priority: {priorities:?}"
    );
    let searx = provider(&list, "searxng");
    assert_eq!(
        (
            searx["requires_base_url"].clone(),
            searx["requires_api_key"].clone(),
            searx["default_base_url"].clone()
        ),
        (json!(true), json!(false), json!("http://localhost:8888"))
    );
    assert!(
        provider(&list, "tavily")["enabled"] == json!(false)
            && provider(&list, "tavily")["has_api_key"] == json!(false)
    );
    free_key_and_keyless_cards(&list);

    // The card's save: on, with a key.
    let card = json(
        server
            .put(
                "/web/search/providers/langsearch",
                &json!({"enabled": true, "api_key": "ls-secret"}),
            )
            .await,
    )
    .await;
    assert_eq!(
        (
            card["provider"].clone(),
            card["enabled"].clone(),
            card["has_api_key"].clone(),
            card["usable"].clone()
        ),
        (json!("langsearch"), json!(true), json!(true), json!(true)),
        "{card}"
    );
    let settings = std::fs::read_to_string(server.host.data_dir().join("settings.json")).unwrap();
    assert!(
        !settings.contains("ls-secret"),
        "the key is kept apart from the settings"
    );

    // SearXNG behind a login: an address, a user name, a password.
    let card = json(
        server
            .put(
                "/web/search/providers/searxng",
                &json!({"enabled": true, "base_url": "https://searx.example/", "auth_username": "me", "api_key": "pw"}),
            )
            .await,
    )
    .await;
    assert_eq!(
        (
            card["base_url"].clone(),
            card["auth_username"].clone(),
            card["usable"].clone()
        ),
        (json!("https://searx.example"), json!("me"), json!(true))
    );

    let unknown = server
        .put("/web/search/providers/duckduckgo", &json!({"enabled": true}))
        .await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    let bad = server
        .put("/web/search/providers/searxng", &json!({"base_url": "ftp://x"}))
        .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_key_from_the_environment_shows_as_ready_and_says_so() {
    let server = start(&[("TAVILY_API_KEY", "env-key")]).await;
    let list = server.get("/web/search/providers").await;
    let tavily = provider(&list, "tavily");
    assert_eq!(
        (
            tavily["enabled"].clone(),
            tavily["has_api_key"].clone(),
            tavily["source"].clone()
        ),
        (json!(true), json!(true), json!("environment")),
        "{tavily}"
    );
    assert_eq!(provider(&list, "exa")["source"], json!(""));
}

#[tokio::test]
async fn a_provider_is_tested_with_what_its_card_holds_and_nothing_is_kept() {
    let server = start(&[]).await;
    let fake = answering(
        "200 OK",
        r#"{"results": [{"title": "T", "url": "https://example.com/", "content": "x"}]}"#,
    )
    .await;
    let missing = json(server.post("/web/search/providers/tavily/test", &json!({})).await).await;
    assert_eq!(missing["ok"], json!(false));
    assert!(
        missing["error"].as_str().unwrap().contains("needs its API key"),
        "{missing}"
    );

    let test = json(
        server
            .post(
                "/web/search/providers/tavily/test",
                &json!({"api_key": "typed-key", "base_url": format!("{fake}/search")}),
            )
            .await,
    )
    .await;
    assert_eq!(
        (test["ok"].clone(), test["error"].clone()),
        (json!(true), json!("")),
        "{test}"
    );
    assert!(test["latency_ms"].as_u64().is_some());
    let after = server.get("/web/search/providers").await;
    assert_eq!(
        provider(&after, "tavily")["has_api_key"],
        json!(false),
        "the typed key is not kept"
    );

    let refusing = answering("401 Unauthorized", "{}").await;
    let test = json(
        server
            .post(
                "/web/search/providers/tavily/test",
                &json!({"api_key": "bad", "base_url": refusing}),
            )
            .await,
    )
    .await;
    assert_eq!(test["ok"], json!(false));
    assert!(test["error"].as_str().unwrap().contains("refused the key"), "{test}");
}

#[tokio::test]
async fn the_domain_catalogue_and_the_log_are_served() {
    let server = start(&[]).await;
    let catalog = server.get("/web/search/domain-catalog").await;
    let categories = catalog["categories"].as_array().unwrap();
    assert_eq!(categories.len(), 14);
    for category in categories {
        assert!(category["id"].is_string() && category["label"].is_string() && category["icon"].is_string());
        assert!(!category["domains"].as_array().unwrap().is_empty());
    }
    let logs = server.get("/web/search/logs").await;
    assert_eq!((logs["count"].clone(), logs["logs"].clone()), (json!(0), json!([])));
}
