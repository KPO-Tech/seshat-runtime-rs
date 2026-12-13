//! GitHub's routes (22.1a) over a real port, with a fake GitHub behind the host.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::http::StatusCode as FakeStatus;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::header::HeaderValue;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::{GitHubApp, Host};
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "test-token-123";

/// A GitHub where the person authorizes when the test says so.
async fn fake_github(authorized: Arc<AtomicBool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let page = format!("{base}/login/device");
    let app = Router::new()
        .route(
            "/login/device/code",
            post(move || async move {
                Json(json!({
                    "device_code": "dev-secret", "user_code": "ABCD-1234", "verification_uri": page,
                    "expires_in": 900, "interval": 0,
                }))
            }),
        )
        .route(
            "/login/oauth/access_token",
            post(move || async move {
                Json(if authorized.load(Ordering::SeqCst) {
                    json!({"access_token": "ghu_secret", "expires_in": 28800, "refresh_token": "ghr_secret"})
                } else {
                    json!({"error": "authorization_pending"})
                })
            }),
        )
        .route(
            "/user",
            get(|headers: axum::http::HeaderMap| async move {
                if headers["authorization"] == "Bearer ghp_wrong" {
                    (FakeStatus::UNAUTHORIZED, Json(json!({"message": "Bad credentials"})))
                } else {
                    (FakeStatus::OK, Json(json!({"login": "octo"})))
                }
            }),
        )
        .route(
            "/user/installations",
            get(|| async {
                Json(json!({"total_count": 1, "installations": [{
                    "id": 7, "account": {"login": "o", "type": "Organization"}, "repository_selection": "selected",
                    "html_url": "https://github.com/organizations/o/settings/installations/7",
                }]}))
            }),
        )
        .route(
            "/user/installations/7/repositories",
            get(|| async { Json(json!({"total_count": 1, "repositories": [{"full_name": "o/r", "private": true}]})) }),
        )
        .route(
            "/repos/o/r",
            get(|| async {
                Json(json!({
                    "owner": {"login": "o"}, "name": "r", "full_name": "o/r", "private": false,
                    "default_branch": "main", "html_url": "https://github.com/o/r",
                }))
            }),
        )
        .route(
            "/repos/o/r/branches",
            get(|| async { Json(json!([{"name": "main", "commit": {"sha": "abc"}, "protected": true}])) }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

struct Server {
    base: String,
    client: EgressClient,
    host: Arc<Host>,
    dir: tempfile::TempDir,
}

impl Server {
    /// The status and the body of a call; every body is checked to hold no GitHub token.
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .client
            .request(method, &format!("{}/api/v1/github{path}", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            );
        if let Some(body) = body {
            request = request
                .header(
                    reqwest::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                )
                .body(body.to_string());
        }
        let response = request.timeout(Duration::from_secs(20)).send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        for secret in ["ghu_", "ghr_", "ghp_", "dev-secret"] {
            assert!(!text.contains(secret), "{path} answered a secret: {text}");
        }
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.call(Method::GET, path, None).await
    }

    /// The account route, asked until `done` says so.
    async fn account_when(&self, done: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            let (_, account) = self.get("/account").await;
            if done(&account) {
                return account;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the account did not get there");
    }
}

async fn start(github: &str) -> Server {
    let dir = tempfile::tempdir().unwrap();
    // The default secrets file of the test's own folder: nothing reaches the machine's credential store.
    let host = Arc::new(
        Host::open(dir.path().join("data"))
            .unwrap()
            .with_github_app(GitHubApp::new("Iv23liTest", "test-app"))
            .with_github_urls(github, github),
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
        dir,
    }
}

fn project(server: &Server, remote: &str) -> String {
    let folder = server.dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    for args in [vec!["init", "-q"], vec!["remote", "add", "origin", remote]] {
        let output = std::process::Command::new("git")
            .args(&args)
            .current_dir(&folder)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");
    }
    server.host.projects().add("project", &folder).unwrap().id
}

#[tokio::test]
async fn an_account_is_connected_by_the_device_flow_and_reads_the_projects_repository() {
    let authorized = Arc::new(AtomicBool::new(false));
    let github = fake_github(Arc::clone(&authorized)).await;
    let server = start(&github).await;
    let id = project(&server, "git@github.com:o/r.git");

    let (status, account) = server.get("/account").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        account,
        json!({"configured": true, "account": null, "agent": "read_only", "sign_in": null})
    );
    let (status, off) = server.call(Method::PUT, "/agent", Some(json!({"access": "off"}))).await;
    assert_eq!((status, off), (StatusCode::OK, json!({"agent": "off"})));
    assert_eq!(server.get("/account").await.1["agent"], "off");
    let (status, _) = server
        .call(Method::PUT, "/agent", Some(json!({"access": "everything"})))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "no such level");
    server
        .call(Method::PUT, "/agent", Some(json!({"access": "read_only"})))
        .await;
    let (status, refused) = server.get(&format!("/projects/{id}/repository")).await;
    assert_eq!(
        (status, refused["kind"].as_str()),
        (StatusCode::CONFLICT, Some("signed_out"))
    );

    let (status, code) = server.call(Method::POST, "/sign-in", None).await;
    assert_eq!(status, StatusCode::OK, "{code}");
    assert_eq!(code["user_code"], "ABCD-1234");
    assert_eq!(code["verification_url"], format!("{github}/login/device"));
    let (_, waiting) = server.get("/account").await;
    assert_eq!(waiting["sign_in"]["status"], "pending");

    authorized.store(true, Ordering::SeqCst);
    let connected = server.account_when(|account| !account["account"].is_null()).await;
    assert_eq!(connected["account"], json!({"login": "octo", "method": "app"}));
    let connected = server.account_when(|account| account["sign_in"].is_null()).await;
    assert_eq!(connected["account"]["login"], "octo");

    let (status, read) = server.get(&format!("/projects/{id}/repository")).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["repository"]["full_name"], "o/r");
    assert_eq!(read["remote"], json!({"name": "origin", "owner": "o", "repo": "r"}));
    let (_, branches) = server.get(&format!("/projects/{id}/branches")).await;
    assert_eq!(
        branches,
        json!({"branches": [{"name": "main", "sha": "abc", "protected": true}], "truncated": false})
    );

    let ask = |what: Value| {
        let path = format!("/projects/{id}/read");
        let server = &server;
        async move { server.call(Method::POST, &path, Some(what)).await }
    };
    let (status, paths) = ask(json!({"what": "paths", "at": "main"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the fake has no tree: {paths}");
    let (status, refused) = ask(json!({"what": "file", "path": "../user"})).await;
    assert_eq!(
        (status, refused["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid"))
    );
    let (status, _) = ask(json!({"what": "delete_repository"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "no such question");

    let (status, _) = server.call(Method::DELETE, "/account", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(server.get("/account").await.1["account"].is_null());
}

#[tokio::test]
async fn a_wait_can_be_stopped_and_a_token_pasted_instead() {
    let github = fake_github(Arc::new(AtomicBool::new(false))).await;
    let server = start(&github).await;
    server.call(Method::POST, "/sign-in", None).await;
    let (status, _) = server.call(Method::DELETE, "/sign-in", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(server.get("/account").await.1["sign_in"].is_null());

    let (status, refused) = server
        .call(Method::PUT, "/token", Some(json!({"token": "ghp_wrong"})))
        .await;
    assert_eq!(
        (status, refused["kind"].as_str()),
        (StatusCode::CONFLICT, Some("token_refused")),
        "never a 401: the page would sign itself out"
    );
    let (status, empty) = server.call(Method::PUT, "/token", Some(json!({}))).await;
    assert_eq!(
        (status, empty["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid"))
    );

    server.call(Method::POST, "/sign-in", None).await;
    let (status, account) = server
        .call(Method::PUT, "/token", Some(json!({"token": "ghp_right"})))
        .await;
    assert_eq!(
        (status, account),
        (StatusCode::OK, json!({"login": "octo", "method": "token"}))
    );
    assert!(server.get("/account").await.1["sign_in"].is_null(), "the wait ended");

    let (status, unknown) = server.get("/projects/none/repository").await;
    assert_eq!(
        (status, unknown["kind"].as_str()),
        (StatusCode::NOT_FOUND, Some("not_found"))
    );
}

#[tokio::test]
async fn the_installations_route_tells_the_accounts_and_the_projects_reach() {
    let github = fake_github(Arc::new(AtomicBool::new(true))).await;
    let server = start(&github).await;
    let id = project(&server, "https://github.com/o/r");
    let (status, refused) = server.get("/installations").await;
    assert_eq!(
        (status, refused["kind"].as_str()),
        (StatusCode::CONFLICT, Some("signed_out"))
    );

    server
        .call(Method::PUT, "/token", Some(json!({"token": "ghp_right"})))
        .await;
    let (status, token) = server.get("/installations").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        token,
        json!({"app": false, "installations": [], "truncated": false, "projects": []})
    );

    server.call(Method::POST, "/sign-in", None).await;
    server
        .account_when(|account| account["account"]["method"] == "app")
        .await;
    let (status, found) = server.get("/installations").await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["app"], true);
    assert_eq!(
        found["install_url"],
        format!("{github}/apps/test-app/installations/new")
    );
    assert_eq!(found["installations"][0]["account"], "o");
    assert_eq!(found["installations"][0]["organization"], true);
    // The page of github.com is not the fake's own: the install page stands in.
    assert_eq!(found["installations"][0]["manage_url"], found["install_url"]);
    assert_eq!(
        found["projects"],
        json!([{"project": id, "name": "project", "repository": "o/r", "reachable": true}])
    );
}

#[tokio::test]
async fn the_routes_need_the_servers_token() {
    let github = fake_github(Arc::new(AtomicBool::new(false))).await;
    let server = start(&github).await;
    let response = server
        .client
        .get(&format!("{}/api/v1/github/account", server.base))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
