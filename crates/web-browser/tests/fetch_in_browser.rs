//! `web_fetch` with a real browser: a page its script writes, what the browser reaches on its own, and `auto` choosing
//! the browser only when HTTP reads too little. Skipped unless `SESHAT_BROWSER` names a Chrome, Edge or Chromium.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, Typed};
use seshat_core_egress::EgressPolicy;
use seshat_web_fetch::{FETCH_CACHE_FOR, WebFetch};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// What the server answers to a path: status, content type, extra headers, body.
type Answer = (u16, &'static str, String, String);
type Routes = Arc<dyn Fn(&str) -> Answer + Send + Sync>;

/// Each request: its first line, its headers (lower case), its body.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

async fn serve(routes: Routes) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let (routes, log) = (Arc::clone(&routes), Arc::clone(&log));
            tokio::spawn(async move {
                let (read, mut write) = socket.into_split();
                let mut read = BufReader::new(read);
                let mut first = String::new();
                if read.read_line(&mut first).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut headers = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    read.read_line(&mut line).await.unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    headers.push_str(&lower);
                }
                let mut body = vec![0; length];
                read.read_exact(&mut body).await.unwrap();
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_owned();
                log.lock().unwrap().push((
                    first.trim().to_owned(),
                    headers,
                    String::from_utf8_lossy(&body).into_owned(),
                ));
                let (status, kind, extra, body) = routes(&path);
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n{extra}\r\n",
                    body.len()
                );
                let _ = write.write_all(head.as_bytes()).await;
                let _ = write.write_all(body.as_bytes()).await;
            });
        }
    });
    (base, seen)
}

fn ctx() -> ToolContext {
    ToolContext::new(".", CancellationToken::new())
}

async fn fetch(tool: &Typed<WebFetch>, input: Value) -> (bool, String, Value) {
    let output = tool.call(input, &ctx()).await;
    (
        output.is_error,
        output.text_content(),
        output.structured.unwrap_or(Value::Null),
    )
}

/// The browser named by `SESHAT_BROWSER` (Chrome, Edge or Chromium); the test is skipped without it. With
/// `SESHAT_SANDBOXD`, the sandbox's sidecar starts it, which on Windows is what gives it its pipes.
fn browser() -> Option<seshat_web_browser::Browser> {
    let path = std::env::var_os("SESHAT_BROWSER").filter(|path| !path.is_empty());
    if path.is_none() {
        eprintln!("skipped: set SESHAT_BROWSER to a Chrome, Edge or Chromium to run it");
    }
    let browser = seshat_web_browser::Browser::new(path?);
    let sidecar = std::env::var_os("SESHAT_SANDBOXD").filter(|path| !path.is_empty());
    browser.set_pipe_launcher(sidecar.map(Into::into));
    Some(browser)
}

/// A site whose page is written by its script, which also tries to reach `elsewhere`, opens a WebSocket to its own
/// server and shows an image; and an article long enough to be read over HTTP.
fn scripted(elsewhere: String) -> Routes {
    Arc::new(move |path: &str| match path {
        "/app" | "/later" => (
            200,
            "text/html; charset=utf-8",
            String::new(),
            "<html><head><title>Shell</title></head><body><main><h1>Live</h1><p id=\"out\">Loading...</p>\
             <p id=\"net\"></p><img src=\"/pic.png\"></main><script src=\"/app.js\"></script></body></html>"
                .into(),
        ),
        "/app.js" => (
            200,
            "text/javascript",
            String::new(),
            format!(
                "document.getElementById('out').textContent = 'Written by a script';\n\
                 new WebSocket(location.origin.replace('http', 'ws') + '/socket').onerror = () => {{\n\
                   document.getElementById('out').textContent += ', socket refused';\n\
                 }};\n\
                 fetch('{elsewhere}/secret').then(r => r.text())\n\
                   .then(t => {{ document.getElementById('net').textContent = 'Leaked ' + t; }})\n\
                   .catch(() => {{ document.getElementById('net').textContent = 'Blocked request'; }});"
            ),
        ),
        "/pic.png" => (200, "image/png", String::new(), "png".into()),
        "/article" => (
            200,
            "text/html; charset=utf-8",
            String::new(),
            format!(
                "<html><body><main><p>{}</p></main></body></html>",
                "Plain words. ".repeat(40)
            ),
        ),
        _ => (404, "text/plain", String::new(), "missing".into()),
    })
}

/// How many requests asked for `path`.
fn asked_for(seen: &Seen, path: &str) -> usize {
    let wanted = format!(" {path} ");
    seen.lock()
        .unwrap()
        .iter()
        .filter(|(line, _, _)| line.contains(&wanted))
        .count()
}

#[tokio::test]
async fn a_page_written_by_its_script_is_read_in_the_browser_which_reaches_nothing_on_its_own() {
    let Some(browser) = browser() else { return };
    let (elsewhere, secret) = serve(Arc::new(|_: &str| {
        (200, "text/plain", String::new(), "the secret".into())
    }))
    .await;
    let denied = elsewhere.trim_start_matches("http://").to_owned();
    let (base, seen) = serve(scripted(elsewhere)).await;
    let policy = Arc::new(EgressPolicy::allow_all().deny(&denied));
    let tool = Typed::new(
        WebFetch::with_local_network(policy)
            .unwrap()
            .with_renderer(Arc::new(browser.clone())),
    );

    let (failed, text, data) = fetch(&tool, json!({"url": format!("{base}/app"), "render_mode": "http"})).await;
    assert!(
        !failed && text.contains("Loading...") && !text.contains("Written by a script"),
        "{text}"
    );
    assert_eq!(data["rendered"], "http");

    let (failed, text, data) = fetch(&tool, json!({"url": format!("{base}/app"), "render_mode": "browser"})).await;
    assert!(!failed, "{text}");
    assert!(
        text.contains("# Shell") && text.contains("Written by a script"),
        "{text}"
    );
    assert!(text.contains("Blocked request") && !text.contains("Leaked"), "{text}");
    assert!(text.contains("socket refused"), "{text}");
    assert_eq!(
        asked_for(&seen, "/socket"),
        0,
        "a WebSocket is refused, even to an allowed server"
    );
    assert_eq!(
        (data["rendered"].clone(), data["cached"].clone()),
        (json!("browser"), json!(false))
    );
    assert!(secret.lock().unwrap().is_empty(), "the denied server was never reached");
    assert_eq!(
        asked_for(&seen, "/app.js"),
        1,
        "the script came through the egress client"
    );
    assert_eq!(asked_for(&seen, "/pic.png"), 0, "images are not fetched");
    let (_, line_headers, _) = seen
        .lock()
        .unwrap()
        .iter()
        .find(|(line, _, _)| line.contains(" /app.js "))
        .cloned()
        .unwrap();
    assert!(!line_headers.contains("accept-encoding"), "{line_headers}");
    browser.close().await;
}

#[tokio::test]
async fn auto_opens_the_browser_only_when_http_reads_too_little_and_remembers_it() {
    let Some(browser) = browser() else { return };
    let (base, seen) = serve(scripted("http://127.0.0.1:9".to_owned())).await;
    let tool = Typed::new(
        WebFetch::with_local_network(Arc::default())
            .unwrap()
            .with_renderer(Arc::new(browser.clone())),
    );

    let (failed, text, data) = fetch(&tool, json!({"url": format!("{base}/article")})).await;
    assert!(!failed && text.contains("Plain words."), "{text}");
    assert_eq!(data["rendered"], "http");
    assert_eq!(
        asked_for(&seen, "/article"),
        1,
        "a page with enough text is read once, over HTTP"
    );

    let (failed, text, data) = fetch(&tool, json!({"url": format!("{base}/later")})).await;
    assert!(!failed && text.contains("Written by a script"), "{text}");
    assert_eq!(data["rendered"], "browser");
    assert_eq!(asked_for(&seen, "/later"), 2, "over HTTP first, then in the browser");

    // Past the fifteen minutes of the page, inside the thirty of the choice: straight to the browser.
    tokio::time::pause();
    tokio::time::advance(FETCH_CACHE_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    let (failed, text, data) = fetch(&tool, json!({"url": format!("{base}/later")})).await;
    assert!(
        !failed && data["rendered"] == "browser" && data["cached"] == false,
        "{text}"
    );
    assert_eq!(
        asked_for(&seen, "/later"),
        3,
        "the choice was remembered: no HTTP read first"
    );
    browser.close().await;
}
