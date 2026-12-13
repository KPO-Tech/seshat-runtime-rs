//! The client against an in-memory fake server: handshake, pages, results, timeouts, cancellation, server requests,
//! list changes and restarts.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_mcp::{McpOptions, McpServer, Transport, memory_pair};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolRegistry};
use seshat_core_types::ErrorKind;
use tokio::sync::mpsc;

/// What the fake server does with one request.
enum Reply {
    Result(Value),
    Error(i64, &'static str),
    /// No answer at all.
    Silent,
    /// Drops the connection.
    Close,
}

type Handler = Arc<dyn Fn(&str, &Value) -> Reply + Send + Sync>;

/// Everything every connection received, and the way to send to the latest one.
#[derive(Clone, Default)]
struct Log {
    received: Arc<Mutex<Vec<Value>>>,
    /// Weak, so a connection the fake closes is really closed.
    push: Arc<Mutex<Option<mpsc::WeakUnboundedSender<Value>>>>,
}

impl Log {
    fn methods(&self) -> Vec<String> {
        let received = self.received.lock().unwrap();
        received
            .iter()
            .filter_map(|m| m["method"].as_str().map(str::to_owned))
            .collect()
    }

    fn find(&self, method: &str) -> Option<Value> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .find(|m| m["method"] == method)
            .cloned()
    }

    /// Sends `message` to the client, as the server.
    fn push(&self, message: Value) {
        let sender = self
            .push
            .lock()
            .unwrap()
            .as_ref()
            .and_then(mpsc::WeakUnboundedSender::upgrade);
        sender.unwrap().send(message).unwrap();
    }
}

fn initialize(version: &str) -> Value {
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": true}},
        "serverInfo": {"name": "fake", "version": "0.1"},
        "instructions": "Be nice."
    })
}

/// Starts one fake connection served by `handler`, logged into `log`.
fn fake(handler: &Handler, log: &Log) -> Arc<dyn Transport> {
    let (transport, mut peer) = memory_pair();
    *log.push.lock().unwrap() = Some(peer.outgoing.downgrade());
    let (handler, log) = (Arc::clone(handler), log.clone());
    tokio::spawn(async move {
        while let Some(message) = peer.incoming.recv().await {
            log.received.lock().unwrap().push(message.clone());
            let (Some(method), Some(id)) = (message["method"].as_str(), message.get("id")) else {
                continue;
            };
            let answer = match handler(method, &message["params"]) {
                Reply::Result(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Reply::Error(code, text) => {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}})
                }
                Reply::Silent => continue,
                Reply::Close => return,
            };
            if peer.outgoing.send(answer).is_err() {
                return;
            }
        }
    });
    Arc::new(transport)
}

/// A server whose every connection is a fresh fake; counts the connections.
fn server(handler: Handler, options: McpOptions) -> (Arc<McpServer>, Log, Arc<AtomicUsize>) {
    let log = Log::default();
    let connections = Arc::new(AtomicUsize::new(0));
    let (made, logged) = (Arc::clone(&connections), log.clone());
    let server = McpServer::new(
        "fake",
        options,
        Box::new(move || {
            made.fetch_add(1, Ordering::SeqCst);
            Ok(fake(&handler, &logged))
        }),
    );
    (server, log, connections)
}

/// The usual fake: two pages of tools, `echo` answering its arguments.
fn usual(method: &str, params: &Value) -> Reply {
    match method {
        "initialize" => Reply::Result(initialize("2025-06-18")),
        "tools/list" if params.get("cursor").is_none() => Reply::Result(json!({
            "tools": [{"name": "echo", "description": "Echoes.", "inputSchema": {"type": "object"},
                       "annotations": {"readOnlyHint": true}}],
            "nextCursor": "page2"
        })),
        "tools/list" => Reply::Result(json!({"tools": [{"name": "write", "description": "Writes."}]})),
        "tools/call" if params["name"] == "echo" => Reply::Result(json!({
            "content": [{"type": "text", "text": params["arguments"].to_string()}]
        })),
        "tools/call" if params["name"] == "fail" => Reply::Result(json!({
            "content": [{"type": "text", "text": "no such file"}], "isError": true
        })),
        "tools/call" if params["name"] == "broken" => Reply::Error(-32602, "unknown tool"),
        "tools/call" if params["name"] == "hang" => Reply::Silent,
        "tools/call" if params["name"] == "die" => Reply::Close,
        _ => Reply::Error(-32601, "method not found"),
    }
}

fn ctx() -> ToolContext {
    ToolContext::new(".", CancellationToken::new())
}

#[tokio::test]
async fn tools_are_listed_across_pages_and_called() {
    let (server, log, _) = server(Arc::new(usual), McpOptions::default());
    let tools = server.tools(&CancellationToken::new()).await.unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool.spec().name.as_str()).collect();
    assert_eq!(names, ["mcp__fake__echo", "mcp__fake__write"]);
    assert!(tools[0].read_only() && !tools[1].read_only());
    assert_eq!(
        tools[1].spec().input_schema,
        json!({"type": "object"}),
        "a missing schema is an object schema"
    );

    let mut registry = ToolRegistry::new();
    for tool in tools {
        registry.register(tool).unwrap();
    }
    let output = registry.call("mcp__fake__echo", json!({"a": 1}), &ctx()).await;
    assert_eq!(
        (output.is_error, output.text_content()),
        (false, "{\"a\":1}".to_owned())
    );

    assert_eq!(&log.methods()[..2], ["initialize", "notifications/initialized"]);
    let init = log.find("initialize").unwrap();
    assert_eq!(init["params"]["protocolVersion"], "2025-06-18");
    let call = log.find("tools/call").unwrap();
    assert_eq!(
        call["params"],
        json!({"name": "echo", "arguments": {"a": 1}}),
        "the server's own name is used"
    );
    let info = server.client().await.unwrap().info().clone();
    assert_eq!((info.name.as_str(), info.tools_list_changed), ("fake", true));
    assert_eq!(info.instructions.as_deref(), Some("Be nice."));
}

#[tokio::test]
async fn errors_become_error_outputs() {
    let (server, _, _) = server(Arc::new(usual), McpOptions::default());
    let cancel = CancellationToken::new();
    let failed = server.call("fail", json!({}), &cancel).await;
    assert!(failed.is_error);
    assert_eq!(failed.text_content(), "no such file");
    let broken = server.call("broken", json!({}), &cancel).await;
    assert!(broken.is_error);
    assert_eq!(broken.text_content(), "MCP error -32602: unknown tool");
}

#[tokio::test]
async fn an_unknown_protocol_version_is_refused() {
    let handler: Handler = Arc::new(|method, _| match method {
        "initialize" => Reply::Result(initialize("1999-01-01")),
        _ => Reply::Silent,
    });
    let (server, _, _) = server(handler, McpOptions::default());
    let error = server.client().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Provider);
    assert!(error.message().contains("`1999-01-01`"), "{}", error.message());
    let handler: Handler = Arc::new(|method, _| match method {
        "initialize" => Reply::Result(initialize("2025-03-26")),
        _ => Reply::Silent,
    });
    assert!(
        self::server(handler, McpOptions::default()).0.client().await.is_ok(),
        "an older version is spoken"
    );
}

#[tokio::test(start_paused = true)]
async fn a_request_past_its_timeout_is_cancelled_on_the_server() {
    let options = McpOptions::default().with_timeout(Duration::from_secs(5));
    let (server, log, _) = server(Arc::new(usual), options);
    let output = server.call("hang", json!({}), &CancellationToken::new()).await;
    assert!(output.is_error);
    assert!(
        output.text_content().contains("no answer within 5 s"),
        "{}",
        output.text_content()
    );
    tokio::task::yield_now().await;
    let cancelled = log.find("notifications/cancelled").unwrap();
    let call = log.find("tools/call").unwrap();
    assert_eq!(
        cancelled["params"],
        json!({"requestId": call["id"], "reason": "timed out"})
    );
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_call_cancels_it_on_the_server() {
    let (server, log, _) = server(Arc::new(usual), McpOptions::default());
    server.client().await.unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        stopper.cancel();
    });
    let output = server.call("hang", json!({}), &cancel).await;
    assert!(output.is_error);
    tokio::task::yield_now().await;
    assert_eq!(
        log.find("notifications/cancelled").unwrap()["params"]["reason"],
        "cancelled"
    );
}

#[tokio::test]
async fn server_requests_are_answered_and_list_changes_are_told() {
    let (server, log, _) = server(Arc::new(usual), McpOptions::default());
    let mut changes = server.changes();
    server.client().await.unwrap();
    log.push(json!({"jsonrpc": "2.0", "id": "p1", "method": "ping"}));
    log.push(json!({"jsonrpc": "2.0", "id": 7, "method": "sampling/createMessage", "params": {}}));
    log.push(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
    tokio::time::timeout(Duration::from_secs(5), changes.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*changes.borrow(), 1);
    // The answers to the server's requests arrive as messages without a method.
    let answers = || -> Vec<Value> {
        log.received
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.get("method").is_none())
            .cloned()
            .collect()
    };
    for _ in 0..100 {
        if answers().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let answers = answers();
    assert!(answers.contains(&json!({"jsonrpc": "2.0", "id": "p1", "result": {}})));
    assert!(answers.iter().any(|a| a["id"] == 7 && a["error"]["code"] == -32601));
}

#[tokio::test]
async fn a_closed_connection_is_reopened_for_the_next_call_but_the_cut_call_is_not_repeated() {
    let (server, log, connections) = server(Arc::new(usual), McpOptions::default().with_max_restarts(1));
    let changes = server.changes();
    let cancel = CancellationToken::new();
    let cut = server.call("die", json!({}), &cancel).await;
    assert!(cut.is_error);
    assert!(cut.text_content().contains("may have run"), "{}", cut.text_content());
    let calls = || log.methods().iter().filter(|m| *m == "tools/call").count();
    assert_eq!(calls(), 1, "the cut call was not sent again");

    let again = server.call("echo", json!({"b": 2}), &cancel).await;
    assert_eq!(again.text_content(), "{\"b\":2}");
    assert_eq!(connections.load(Ordering::SeqCst), 2);
    assert!(
        changes.has_changed().unwrap(),
        "a restart tells that the tools may have changed"
    );

    // The one restart allowed is spent.
    assert!(server.call("die", json!({}), &cancel).await.is_error);
    let refused = server.call("echo", json!({}), &cancel).await;
    assert!(
        refused.text_content().contains("it is not started again"),
        "{}",
        refused.text_content()
    );
    assert_eq!(connections.load(Ordering::SeqCst), 2);
}
