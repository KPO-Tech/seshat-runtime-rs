//! The environments' routes (31.E9), over a real port, with an environment of a mock place.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::HeaderValue;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_env_api::mock::MockBackend;
use seshat_env_api::{BackendKind, EnvOwner, EnvSpec, Mount, NetworkPolicy, Persistence, Resources};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "test-token-123";

fn spec(session: &str) -> EnvSpec {
    EnvSpec {
        owner: EnvOwner {
            session: session.into(),
            role: None,
            team: None,
        },
        profile: None,
        image: None,
        workspace: Mount {
            host: "/work/app".into(),
            guest: "/workspace".into(),
            writable: true,
        },
        mounts: Vec::new(),
        volumes: Vec::new(),
        resources: Resources::default(),
        network: NetworkPolicy::Inherit,
        persistence: Persistence::Session,
        labels: std::collections::BTreeMap::new(),
        ttl: None,
    }
}

#[tokio::test]
async fn the_page_lists_stops_and_resets_the_environments_of_its_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(Host::open(dir.path().join("data")).unwrap());
    host.environments().set_backend(Arc::new(MockBackend::container()));
    let placement = seshat_env_manager::Placement {
        role: Some(BackendKind::Mock),
        ..seshat_env_manager::Placement::default()
    };
    host.environments()
        .ensure_running(&spec("s1"), &placement, &CancellationToken::new())
        .await
        .unwrap();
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
            .request(method, &format!("{base}/api/v1/environments{path}"))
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

    let (status, listed) = call(Method::GET, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["environments"][0]["session"], "s1");
    assert_eq!(listed["environments"][0]["backend"], "mock");
    assert_eq!(listed["environments"][0]["state"], "running");
    // Nothing is left behind by a mock place, and asking removes nothing.
    assert_eq!(
        call(Method::GET, "/leftovers").await,
        (StatusCode::OK, json!({"count": 0, "leftovers": []}))
    );

    assert_eq!(
        call(Method::POST, "/s1/stop").await,
        (StatusCode::OK, json!({"stopped": true}))
    );
    let (_, listed) = call(Method::GET, "").await;
    assert_eq!(listed["environments"][0]["state"], "stopped");
    assert_eq!(
        call(Method::POST, "/s1/stop").await.0,
        StatusCode::NOT_FOUND,
        "already stopped"
    );
    assert_eq!(call(Method::POST, "/none/stop").await.0, StatusCode::NOT_FOUND);

    assert_eq!(
        call(Method::DELETE, "/s1").await,
        (StatusCode::OK, json!({"reset": true}))
    );
    let (_, listed) = call(Method::GET, "").await;
    assert_eq!(listed["count"], 0);
    assert_eq!(call(Method::DELETE, "/s1").await.0, StatusCode::NOT_FOUND);
}
