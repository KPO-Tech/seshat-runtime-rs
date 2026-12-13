//! The routes of a project's folder in the sandbox (23.1), over a real port. With the sandbox off: no sidecar is
//! needed, and nothing can open an administrator prompt.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::HeaderValue;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "test-token-123";

#[tokio::test]
async fn a_projects_folder_is_off_with_the_sandbox_and_nothing_is_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    let folder = dir.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    let id = host.projects().add("project", &folder).unwrap().id;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(
        Arc::clone(&host),
        listener,
        ServeConfig::new(TOKEN),
        std::future::pending(),
    ));
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap();
    let call = async |method: Method, path: String| {
        let response = client
            .request(method, &format!("{base}/api/v1/projects{path}"))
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

    let (status, state) = call(Method::GET, format!("/{id}/sandbox")).await;
    assert_eq!(
        (status, state),
        (
            StatusCode::OK,
            json!({"state": "off", "reason": "", "repaired": false, "preparing": false})
        )
    );
    // Nothing to prepare with the sandbox off.
    let (status, state) = call(Method::POST, format!("/{id}/sandbox/prepare")).await;
    assert_eq!((status, state["state"].as_str()), (StatusCode::OK, Some("off")));
    for method in [Method::POST, Method::DELETE] {
        let (status, refused) = call(method, format!("/{id}/sandbox/repair")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }
    for (method, path) in [
        (Method::GET, "/none/sandbox"),
        (Method::POST, "/none/sandbox/prepare"),
        (Method::POST, "/none/sandbox/repair"),
        (Method::DELETE, "/none/sandbox/repair"),
    ] {
        let (status, _) = call(method, path.to_owned()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}
