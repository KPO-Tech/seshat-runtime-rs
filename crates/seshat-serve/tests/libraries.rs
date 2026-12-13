//! A previewed page's libraries on a real port (14.9d2), over a fake CDN: nothing downloaded before a page the app
//! previewed names it, then downloaded once and served from the cache (across a restart too); only exact versions and
//! library kinds; a served module's imports pointed back at the host.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use reqwest::header::HeaderValue;
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_host::Host;
use seshat_serve::{ServeConfig, serve};
use tokio::net::TcpListener;

const TOKEN: &str = "libraries-token";

/// What the fake CDN answers, by `<host>/<path>`, and how many times each was asked.
#[derive(Default)]
struct Cdn {
    files: HashMap<String, (&'static str, &'static str)>,
    asked: Mutex<HashMap<String, usize>>,
    total: AtomicUsize,
}

impl Cdn {
    fn asked(&self, path: &str) -> usize {
        self.asked.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}

async fn cdn_file(State(cdn): State<Arc<Cdn>>, Path(path): Path<String>) -> axum::response::Response {
    cdn.total.fetch_add(1, Ordering::SeqCst);
    *cdn.asked.lock().unwrap().entry(path.clone()).or_default() += 1;
    // Slow enough that two requests at once meet.
    tokio::time::sleep(Duration::from_millis(200)).await;
    match cdn.files.get(&path) {
        Some((kind, body)) => ([(CONTENT_TYPE, *kind)], *body).into_response(),
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

async fn start_cdn() -> (String, Arc<Cdn>) {
    let mut files = HashMap::new();
    files.insert(
        "cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/chart.umd.min.js".to_owned(),
        ("application/javascript", "window.Chart = function () {};"),
    );
    files.insert(
        "cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/helpers.js".to_owned(),
        ("application/javascript", "export const help = 1;"),
    );
    files.insert(
        "esm.sh/react@18.3.1".to_owned(),
        (
            "application/javascript; charset=utf-8",
            "export * from \"/v135/react@18.3.1/es2022/react.mjs\";",
        ),
    );
    files.insert(
        "unpkg.com/icons@1.0.0/logo.svg".to_owned(),
        ("image/svg+xml", "<svg onload=\"alert(1)\"/>"),
    );
    files.insert(
        "cdn.jsdelivr.net/npm/chart.js@4/dist/chart.umd.min.js".to_owned(),
        ("application/javascript", "window.Chart = 'latest';"),
    );
    let cdn = Arc::new(Cdn {
        files,
        ..Cdn::default()
    });
    let app = axum::Router::new()
        .route("/{*path}", axum::routing::get(cdn_file))
        .with_state(Arc::clone(&cdn));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (origin, cdn)
}

struct Server {
    base: String,
    client: EgressClient,
}

async fn start(data: &std::path::Path, cdn: &str) -> Server {
    let host = Arc::new(Host::open(data).unwrap().with_library_origin(cdn));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(host, listener, ServeConfig::new(TOKEN), std::future::pending()));
    Server {
        base,
        client: EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap(),
    }
}

impl Server {
    fn lib(&self) -> String {
        format!("{}/api/v1/artifacts/lib", self.base)
    }

    /// A library file, asked as the page's module loader asks for it: no token, from the origin `null`.
    async fn library(&self, path: &str) -> Response {
        self.client
            .get(&format!("{}/{path}", self.lib()))
            .header(reqwest::header::ORIGIN, HeaderValue::from_static("null"))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .unwrap()
    }

    async fn preview(&self, html: &str) -> String {
        let response = self
            .client
            .post(&format!("{}/api/v1/artifacts/preview", self.base))
            .header(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {TOKEN}")).unwrap(),
            )
            .header(
                reqwest::header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )
            .body(json!({"html": html}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let made: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
        let id = made["id"].as_str().unwrap();
        let page = self
            .client
            .request(Method::GET, &format!("{}/api/v1/artifacts/preview/{id}", self.base))
            .send()
            .await
            .unwrap();
        page.text().await.unwrap()
    }
}

const CHART: &str = "cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/chart.umd.min.js";

#[tokio::test]
async fn a_previewed_page_s_libraries_are_downloaded_once_then_served_from_the_cache() {
    let (cdn_origin, cdn) = start_cdn().await;
    let data = tempfile::tempdir().unwrap();
    let server = start(data.path(), &cdn_origin).await;

    // Nothing previewed named it: nothing downloaded.
    let refused = server.library(CHART).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        cdn.total.load(Ordering::SeqCst),
        0,
        "an address alone downloads nothing"
    );

    let page = server
        .preview(&format!(
            "<html><head><script src=\"https://{CHART}\"></script>\
             <script type=\"module\">import React from 'https://esm.sh/react@18.3.1';</script>\
             <img src=\"https://unpkg.com/icons@1.0.0/logo.svg\">\
             <script src=\"https://cdn.jsdelivr.net/npm/chart.js@4/dist/chart.umd.min.js\"></script></head></html>"
        ))
        .await;
    assert!(page.contains(&format!("src=\"{}/{CHART}\"", server.lib())), "{page}");
    assert!(
        page.contains(&format!("from '{}/esm.sh/react@18.3.1'", server.lib())),
        "{page}"
    );

    let first = server.library(CHART).await;
    assert_eq!(first.status(), StatusCode::OK);
    let headers = first.headers().clone();
    assert_eq!(headers["x-seshat-library-source"], "download");
    assert_eq!(headers["access-control-allow-origin"], "*", "the page has no origin");
    assert_eq!(headers["content-type"], "text/javascript; charset=utf-8");
    assert_eq!(headers["content-security-policy"], "default-src 'none'; sandbox");
    assert_eq!(first.text().await.unwrap(), "window.Chart = function () {};");
    let again = server.library(CHART).await;
    assert_eq!(again.headers()["x-seshat-library-source"], "cache");
    assert_eq!(cdn.asked(CHART), 1);

    // Another file of the same package version, asked twice at once: downloaded once.
    let helpers = "cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/helpers.js";
    let (a, b) = tokio::join!(server.library(helpers), server.library(helpers));
    assert_eq!((a.status(), b.status()), (StatusCode::OK, StatusCode::OK));
    assert_eq!(cdn.asked(helpers), 1);

    // A module's root-relative import is pointed back here.
    let module = server.library("esm.sh/react@18.3.1").await.text().await.unwrap();
    assert_eq!(
        module,
        format!(
            "export * from \"{}/esm.sh/v135/react@18.3.1/es2022/react.mjs\";",
            server.lib()
        )
    );

    // An SVG is no library file; a range is never downloaded.
    assert_eq!(
        server.library("unpkg.com/icons@1.0.0/logo.svg").await.status(),
        StatusCode::NOT_FOUND
    );
    let range = "cdn.jsdelivr.net/npm/chart.js@4/dist/chart.umd.min.js";
    assert_eq!(server.library(range).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(cdn.asked(range), 0);
    for outside in ["evil.example/x.js", "unpkg.com/icons@1.0.0/../../secret.js"] {
        assert_eq!(
            server.library(outside).await.status(),
            StatusCode::NOT_FOUND,
            "{outside}"
        );
    }

    // After a restart, with no page previewed: what was downloaded is still served.
    let index = data.path().join("cache").join("artifact-libs").join("index.json");
    assert!(index.is_file());
    let restarted = start(data.path(), &cdn_origin).await;
    let cached = restarted.library(CHART).await;
    assert_eq!(cached.headers()["x-seshat-library-source"], "cache");
    assert_eq!(cdn.asked(CHART), 1);
}
