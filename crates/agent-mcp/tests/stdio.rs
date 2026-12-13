//! A real child process: this test binary, run again with `SESHAT_FAKE_MCP` set, plays the server on its stdin and
//! stdout. The test harness prints its own lines on stdout too; the transport skips them, as it skips any banner.
#![cfg(feature = "stdio")]
// Test code: failing loudly is what a test does.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seshat_agent_mcp::stdio::StdioCommand;
use seshat_agent_mcp::{McpOptions, McpServer};
use seshat_agent_tools::CancellationToken;

const FAKE: &str = "SESHAT_FAKE_MCP";
/// How the fake server behaves: `saves` (once its input is closed it takes a moment, says a lot, then writes its file),
/// `stays` (it goes on after its input is closed, adding to its file), `deaf` (it reads nothing once it has listed its
/// tools), `mute` (it answers nothing).
const MODE: &str = "SESHAT_FAKE_MCP_MODE";
/// The file the fake server writes.
const MARK: &str = "SESHAT_FAKE_MCP_MARK";

/// The server, when this binary runs as one; a no-op test otherwise.
#[test]
fn fake_server() {
    if std::env::var_os(FAKE).is_none() {
        return;
    }
    // Written straight to the process's stdout: the harness captures `print!`, not this.
    let mut out = std::io::stdout();
    writeln!(out, "a banner that is not JSON").unwrap();
    let mode = std::env::var(MODE).unwrap_or_default();
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = message.get("id") else { continue };
        if mode == "mute" {
            continue;
        }
        let result = match (message["method"].as_str(), message["params"]["name"].as_str()) {
            (Some("initialize"), _) => json!({
                "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "child", "version": "1"}
            }),
            (Some("tools/list"), _) => json!({"tools": [
                {"name": "pid", "description": "The process id.", "inputSchema": {"type": "object"}},
                {"name": "exit", "description": "Exits.", "inputSchema": {"type": "object"}}
            ]}),
            (Some("tools/call"), Some("pid")) => {
                json!({"content": [{"type": "text", "text": std::process::id().to_string()}]})
            }
            (Some("tools/call"), Some("exit")) => std::process::exit(0),
            _ => continue,
        };
        writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result})).unwrap();
        out.flush().unwrap();
        if mode == "deaf" && message["method"] == "tools/list" {
            // Never for ever: a failed test leaves no process behind for long.
            std::thread::sleep(Duration::from_mins(1));
            std::process::exit(0);
        }
    }
    match (mode.as_str(), std::env::var_os(MARK)) {
        ("saves", Some(mark)) => {
            std::thread::sleep(Duration::from_millis(500));
            // More than a pipe holds: it gets further only if someone reads.
            for _ in 0..4096 {
                writeln!(out, "{}", "goodbye ".repeat(128)).unwrap();
            }
            out.flush().unwrap();
            std::fs::write(mark, "saved").unwrap();
        }
        ("stays", Some(mark)) => {
            let mut file = std::fs::File::create(mark).unwrap();
            for _ in 0..600 {
                file.write_all(b".").unwrap();
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        _ => {}
    }
    std::process::exit(0);
}

/// A server in `mode`, which writes `mark`.
fn ending(mode: &str, mark: &Path) -> StdioCommand {
    child().env(MODE, mode).env(MARK, mark.to_str().unwrap())
}

#[tokio::test]
async fn a_server_that_is_closed_ends_by_itself_first_and_is_not_started_again() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("mark");
    let server = McpServer::stdio("child", ending("saves", &mark), McpOptions::default());
    let cancel = CancellationToken::new();
    server.tools(&cancel).await.unwrap();
    let client = server.client().await.unwrap();

    server.close().await;
    // At once: closing waits for the end, it does not only ask for it.
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), "saved");
    assert!(client.is_closed());
    let called = server.call("pid", json!({}), &cancel).await;
    assert!(
        called.is_error && called.text_content().contains("is closed"),
        "{}",
        called.text_content()
    );
    server.close().await;
}

#[tokio::test]
async fn a_server_that_is_dropped_ends_by_itself_too() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("mark");
    let server = McpServer::stdio("child", ending("saves", &mark), McpOptions::default());
    server.tools(&CancellationToken::new()).await.unwrap();

    drop(server);
    let saved = async {
        while !std::fs::read_to_string(&mark).is_ok_and(|text| text == "saved") {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), saved)
        .await
        .expect("the server was ended before it had saved");
}

#[tokio::test]
async fn a_server_that_goes_on_after_its_input_is_closed_is_killed() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (closed, dropped) = (dir.path().join("closed"), dir.path().join("dropped"));
    let cancel = CancellationToken::new();
    let first = McpServer::stdio("closed", ending("stays", &closed), McpOptions::default());
    let second = McpServer::stdio("dropped", ending("stays", &dropped), McpOptions::default());
    first.tools(&cancel).await.unwrap();
    second.tools(&cancel).await.unwrap();
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |file| file.len());

    drop(second);
    let started = Instant::now();
    first.close().await;
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(20),
        "given its time, then killed: {took:?}"
    );
    // The dropped one's time ends with the other's, give or take.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = (size(&closed), size(&dropped));
    assert!(
        before.0 > 0 && before.1 > 0,
        "both went on once their input was closed: {before:?}"
    );
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!((size(&closed), size(&dropped)), before, "neither runs any more");
}

#[tokio::test]
async fn a_server_that_reads_nothing_does_not_hold_the_close() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = McpServer::stdio("deaf", ending("deaf", &dir.path().join("mark")), McpOptions::default());
    server.tools(&CancellationToken::new()).await.unwrap();
    let call = |arguments: Value| {
        let server = Arc::clone(&server);
        tokio::spawn(async move { server.call("pid", arguments, &CancellationToken::new()).await })
    };
    // One call that is sent and never answered, then one larger than a pipe holds, never taken.
    let waiting = call(json!({}));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let stuck = call(json!({"text": "x".repeat(8 * 1024 * 1024)}));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !waiting.is_finished() && !stuck.is_finished(),
        "both calls wait for the server"
    );

    let started = Instant::now();
    server.close().await;
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    assert!(stuck.await.unwrap().is_error);
    // The call cut short is not told that the server comes back.
    let said = waiting.await.unwrap();
    assert!(
        said.is_error && said.text_content().ends_with("the server `deaf` is closed"),
        "{}",
        said.text_content()
    );
}

#[tokio::test]
async fn a_connection_being_made_is_given_up_by_a_close() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = McpServer::stdio("mute", ending("mute", &dir.path().join("mark")), McpOptions::default());
    let connecting = {
        let server = Arc::clone(&server);
        tokio::spawn(async move { server.client().await.map(drop) })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;

    let started = Instant::now();
    server.close().await;
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    let error = connecting.await.unwrap().unwrap_err();
    assert!(error.message().contains("is closed"), "{}", error.message());
}

fn child() -> StdioCommand {
    StdioCommand::new(std::env::current_exe().unwrap())
        .arg("fake_server")
        .arg("--exact")
        .arg("--nocapture")
        .arg("--test-threads=1")
        .env(FAKE, "1")
}

#[tokio::test]
async fn a_child_process_serves_its_tools_and_is_started_again_after_it_exits() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let server = McpServer::stdio("child", child(), McpOptions::default());
    let cancel = CancellationToken::new();
    let tools = server.tools(&cancel).await.unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool.spec().name.as_str()).collect();
    assert_eq!(names, ["mcp__child__pid", "mcp__child__exit"]);

    let first = server.call("pid", json!({}), &cancel).await.text_content();
    assert_ne!(first, std::process::id().to_string(), "a separate process answered");
    let exited = server.call("exit", json!({}), &cancel).await;
    assert!(
        exited.is_error && exited.text_content().contains("may have run"),
        "{}",
        exited.text_content()
    );
    let second = server.call("pid", json!({}), &cancel).await;
    assert!(!second.is_error, "{}", second.text_content());
    assert_ne!(second.text_content(), first, "a new process");
}

#[tokio::test]
async fn a_missing_program_is_unavailable() {
    if std::env::var_os(FAKE).is_some() {
        return;
    }
    let server = McpServer::stdio(
        "nothing",
        StdioCommand::new("seshat-no-such-program-here"),
        McpOptions::default(),
    );
    let error = server.client().await.unwrap_err();
    assert_eq!(error.kind(), seshat_core_types::ErrorKind::Unavailable);
    assert!(error.message().contains("could not start"), "{}", error.message());
}
