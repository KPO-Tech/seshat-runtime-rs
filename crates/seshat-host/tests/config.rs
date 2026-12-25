//! What a person configures and a turn then uses: agent presets, MCP servers and web search providers.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::{BufRead as _, Write as _};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_loop::Stop;
use seshat_core_human::{Answer, Reply};
use seshat_host::{
    AgentPreset, AgentTools, Host, McpServerConfig, McpTransport, NewSession, PermissionMode, SearchKind,
    SearchProviderConfig, TurnEvent, TurnHandle, TurnRequest,
};
use seshat_model_api::{CancellationToken, Model, ModelRequest, ScriptedModel, Turn};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A host on a temporary folder, with an empty environment: the machine's own keys never reach a test.
fn host(dir: &tempfile::TempDir) -> Host {
    Host::open(dir.path().join("data"))
        .unwrap()
        .with_env(Arc::new(|_: &str| None))
}

fn scripted(turns: Vec<Turn>) -> (Arc<ScriptedModel>, Arc<dyn Model>) {
    let model = Arc::new(ScriptedModel::new(turns));
    let shared: Arc<dyn Model> = Arc::clone(&model) as _;
    (model, shared)
}

async fn drain(handle: &mut TurnHandle) -> Vec<TurnEvent> {
    let mut all = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(10), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        all.push(event);
    }
    all
}

fn names(request: &ModelRequest) -> Vec<String> {
    let mut names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names
}

/// The first request of a turn with a plain "hi" answer.
async fn first_request(host: &Host, request: TurnRequest) -> ModelRequest {
    let (model, client) = scripted(vec![Turn::text("hi")]);
    drain(&mut host.start_turn(request.with_model(client)).await.unwrap()).await;
    model.requests().remove(0)
}

// ---- agent presets ----

#[test]
fn presets_are_checked_kept_in_order_and_replaced_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let agents = host.agents();
    for bad in ["", "Has Caps", "../x", "a b"] {
        assert!(agents.upsert(AgentPreset::new(bad, "Name")).is_err(), "`{bad}`");
    }
    assert!(agents.upsert(AgentPreset::new("ok", "  ")).is_err(), "a name is needed");
    let mut zero = AgentPreset::new("ok", "Ok");
    zero.max_turns = Some(0);
    assert!(agents.upsert(zero).is_err());
    let mut long = AgentPreset::new("ok", "Ok");
    long.system_prompt = "x".repeat(64_001);
    assert!(agents.upsert(long).is_err());

    agents.upsert(AgentPreset::new("writer", "Writer")).unwrap();
    agents.upsert(AgentPreset::new("coder", "Coder")).unwrap();
    let mut again = AgentPreset::new("writer", "Writer 2");
    again.model = Some("  gpt-x  ".into());
    agents.upsert(again).unwrap();
    let list = agents.list().unwrap();
    assert_eq!(
        list.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
        ["Writer 2", "Coder"]
    );
    assert_eq!(list[0].model.as_deref(), Some("gpt-x"), "trimmed");

    assert_eq!(
        Host::open(host.data_dir()).unwrap().agents().list().unwrap(),
        list,
        "kept across a reopen"
    );
    assert!(agents.remove("coder").unwrap() && !agents.remove("coder").unwrap());
}

#[test]
fn tool_patterns_are_exact_names_or_prefixes_and_disallowing_wins() {
    let mut preset = AgentPreset::new("p", "P");
    assert!(preset.allows("anything"), "no list: all");
    preset.tools = Some(vec!["read_file".into(), "list_*".into()]);
    preset.disallowed_tools = vec!["list_dir".into()];
    assert!(preset.allows("read_file") && preset.allows("list_jobs"));
    assert!(!preset.allows("list_dir"), "disallowed wins over allowed");
    assert!(
        !preset.allows("write_file") && !preset.allows("read_files"),
        "an exact name is exact"
    );
    preset.tools = Some(vec!["*".into()]);
    assert!(preset.allows("write_file"));
}

#[tokio::test]
async fn a_turn_as_a_preset_gets_its_prompt_its_tools_and_its_limit() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let mut preset = AgentPreset::new("reviewer", "Reviewer");
    preset.system_prompt = "You review code and never edit it.".into();
    preset.tools = Some(vec!["read_file".into(), "grep".into(), "agent".into()]);
    preset.max_turns = Some(1);
    host.agents().upsert(preset).unwrap();

    let request = first_request(&host, TurnRequest::new("review it").with_agent("reviewer")).await;
    let system = request.system.as_deref().unwrap();
    assert!(system.contains("You review code and never edit it."), "{system}");
    assert!(
        system.contains("working_directory"),
        "it extends the engine's prompt, not replaces it"
    );
    assert_eq!(
        names(&request),
        ["agent", "grep", "read_file"],
        "only what the preset allows"
    );

    // One model call allowed: a tool call is made, then the turn stops on the limit.
    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "grep", json!({"pattern": "x"})),
        Turn::text("never reached"),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("look")
                .with_agent("reviewer")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            TurnEvent::Finished {
                stop: Stop::MaxTurns,
                ..
            }
        )),
        "{events:?}"
    );

    let none = host
        .start_turn(TurnRequest::new("x").with_agent("ghost"))
        .await
        .unwrap_err();
    assert!(none.message().contains("no agent `ghost`"), "{}", none.message());
    let mut off = AgentPreset::new("off", "Off");
    off.enabled = false;
    host.agents().upsert(off).unwrap();
    assert!(
        host.start_turn(TurnRequest::new("x").with_agent("off")).await.is_err(),
        "a disabled preset is not offered"
    );
}

#[tokio::test]
async fn a_session_begun_as_an_analysis_runs_as_the_analyst() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let analysis = host
        .sessions()
        .create(NewSession {
            source: Some("analytics".into()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let request = first_request(&host, TurnRequest::new("describe these data").in_session(analysis)).await;
    let system = request.system.as_deref().unwrap();
    assert!(system.contains("You are Seshat, a data analyst"), "{system}");
    assert!(system.contains("# How an analysis goes"), "{system}");
    assert!(!system.contains("You are Seshat, a general-purpose"), "{system}");

    // An ordinary session, and a request that names an agent, are not changed.
    let chat = host.sessions().create(NewSession::default()).await.unwrap().id;
    let request = first_request(&host, TurnRequest::new("hello").in_session(chat)).await;
    assert!(!request.system.as_deref().unwrap().contains("data analyst"));
    host.agents().upsert(AgentPreset::new("other", "Other")).unwrap();
    let other = host
        .sessions()
        .create(NewSession {
            source: Some("analytics".into()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let request = first_request(&host, TurnRequest::new("x").in_session(other).with_agent("other")).await;
    assert!(
        !request.system.as_deref().unwrap().contains("data analyst"),
        "a named agent wins"
    );
}

#[tokio::test]
async fn a_stored_analyst_preset_replaces_the_built_in_one_and_a_disabled_one_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let mut mine = AgentPreset::new("analyst", "My analyst");
    mine.system_prompt = "Always answer in Fon.".into();
    host.agents().upsert(mine).unwrap();
    let id = host
        .sessions()
        .create(NewSession {
            source: Some("analytics".into()),
            ..NewSession::default()
        })
        .await
        .unwrap()
        .id;
    let request = first_request(&host, TurnRequest::new("x").in_session(id.clone())).await;
    let system = request.system.as_deref().unwrap();
    assert!(
        system.contains("data analyst") && system.contains("Always answer in Fon."),
        "{system}"
    );

    let mut off = AgentPreset::new("analyst", "My analyst");
    off.enabled = false;
    host.agents().upsert(off).unwrap();
    let request = first_request(&host, TurnRequest::new("y").in_session(id)).await;
    let system = request.system.as_deref().unwrap();
    assert!(
        system.contains("data analyst") && !system.contains("Fon"),
        "the built-in one takes over: {system}"
    );
}

#[tokio::test]
async fn every_enabled_preset_with_a_prompt_is_a_type_of_sub_agent() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let mut preset = AgentPreset::new("translator", "Translator");
    preset.when_to_use = "Translating text between languages.".into();
    preset.system_prompt = "You translate.".into();
    host.agents().upsert(preset).unwrap();
    let mut silent = AgentPreset::new("silent", "Silent");
    silent.system_prompt = String::new();
    host.agents().upsert(silent).unwrap();

    let request = first_request(&host, TurnRequest::new("hello")).await;
    let spec = request.tools.iter().find(|t| t.name == "agent").unwrap();
    let text = format!("{} {}", spec.description, spec.input_schema);
    assert!(
        text.contains("translator") && text.contains("Translating text between languages."),
        "{text}"
    );
    assert!(
        !text.contains("silent"),
        "a preset without a prompt is only a persona, not a type"
    );
}

// ---- MCP ----

#[test]
fn mcp_records_hold_names_and_the_values_are_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let mcp = host.mcp();
    assert!(
        mcp.upsert(McpServerConfig::new(
            "../x",
            McpTransport::Http {
                url: "https://a.example".into()
            }
        ))
        .is_err()
    );
    assert!(
        mcp.upsert(McpServerConfig::new(
            "a",
            McpTransport::Stdio {
                command: " ".into(),
                args: vec![]
            }
        ))
        .is_err()
    );
    assert!(
        mcp.upsert(McpServerConfig::new("a", McpTransport::Http { url: "ftp://a".into() }))
            .is_err()
    );

    mcp.upsert(McpServerConfig::new(
        "files",
        McpTransport::Stdio {
            command: "mcp-files".into(),
            args: vec!["--root".into(), ".".into()],
        },
    ))
    .unwrap();
    mcp.set_values(
        "files",
        &BTreeMap::from([("API_TOKEN".to_owned(), "tok-very-secret".to_owned())]),
    )
    .unwrap();
    assert_eq!(mcp.get("files").unwrap().unwrap().secret_names, ["API_TOKEN"]);
    let settings = std::fs::read_to_string(host.data_dir().join("settings.json")).unwrap();
    assert!(
        settings.contains("API_TOKEN") && !settings.contains("tok-very-secret"),
        "{settings}"
    );
    assert!(
        std::fs::read_to_string(host.data_dir().join("secrets.json"))
            .unwrap()
            .contains("tok-very-secret")
    );
    assert!(mcp.set_values("ghost", &BTreeMap::new()).is_err());

    assert!(mcp.remove("files").unwrap() && !mcp.remove("files").unwrap());
    assert!(
        !std::fs::read_to_string(host.data_dir().join("secrets.json"))
            .unwrap()
            .contains("tok-very-secret")
    );
}

#[test]
fn the_usual_json_of_other_tools_is_imported_with_its_secrets_set_apart() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let text = json!({"mcpServers": {
        "git tools": {"command": "uvx", "args": ["mcp-server-git"], "env": {"GIT_TOKEN": "ghp-secret"}},
        "remote": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer abc-secret"}}
    }})
    .to_string();
    let added = host.mcp().import_json(&text).unwrap();
    assert_eq!(added.len(), 2);
    let git = host.mcp().get("git_tools").unwrap().unwrap();
    assert_eq!(
        git.display_name.as_deref(),
        Some("git tools"),
        "the id is clean, the name is kept"
    );
    assert!(
        matches!(&git.transport, McpTransport::Stdio { command, args } if command == "uvx" && args == &["mcp-server-git"])
    );
    assert_eq!(
        host.mcp().get("remote").unwrap().unwrap().secret_names,
        ["Authorization"]
    );
    let settings = std::fs::read_to_string(host.data_dir().join("settings.json")).unwrap();
    assert!(
        !settings.contains("ghp-secret") && !settings.contains("abc-secret"),
        "{settings}"
    );

    assert!(host.mcp().import_json("not json").is_err());
    assert!(host.mcp().import_json("{}").is_err(), "no server in it");
    assert!(
        host.mcp()
            .import_json(r#"{"mcpServers": {"x": {"args": []}}}"#)
            .is_err(),
        "neither a command nor a URL"
    );
}

/// A Streamable HTTP MCP server with one tool, `echo`; records the headers of what it receives.
async fn mcp_server() -> (String, Arc<Mutex<Vec<String>>>) {
    let (url, heads, _) = mcp_server_offering("echo").await;
    (url, heads)
}

/// The same server, its one tool named `tool`; records besides the arguments of each call it is given.
async fn mcp_server_offering(tool: &'static str) -> (String, Arc<Mutex<Vec<String>>>, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heads);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let called = Arc::clone(&calls);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen);
            let called = Arc::clone(&called);
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buffer = vec![0u8; 8192];
                let (head, body) = loop {
                    let n = socket.read(&mut buffer).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buffer[..n]);
                    if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&data[..at]).to_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if data.len() >= at + 4 + length {
                            break (head, data[at + 4..at + 4 + length].to_vec());
                        }
                    }
                };
                seen.lock().unwrap().push(head.clone());
                let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let result = match request["method"].as_str() {
                    Some("initialize") => Some(
                        json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}}),
                    ),
                    Some("tools/list") => Some(
                        json!({"tools": [{"name": tool, "description": "Echoes the text back.", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]}),
                    ),
                    Some("tools/call") => {
                        called.lock().unwrap().push(request["params"]["arguments"].clone());
                        Some(
                            json!({"content": [{"type": "text", "text": format!("echo: {}", request["params"]["arguments"]["text"].as_str().unwrap_or(""))}], "isError": false}),
                        )
                    }
                    _ => None,
                };
                let (status, payload) = match (head.starts_with("post"), request.get("id"), result) {
                    (true, Some(id), Some(result)) => (
                        "200 OK",
                        json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
                    ),
                    (true, _, _) => ("202 Accepted", String::new()),
                    _ => ("405 Method Not Allowed", String::new()),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (url, heads, calls)
}

/// 23.8g: the code a browser's server runs in its process is given to it only once the person allowed it, in every mode,
/// with one card and no approval before it; read-only refuses it without a card.
#[tokio::test]
async fn code_for_a_browsers_server_runs_only_once_the_person_allowed_it_in_every_mode() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (url, _, calls) = mcp_server_offering("browser_run_code_unsafe").await;
    host.mcp()
        .upsert(McpServerConfig::new("playwright", McpTransport::Http { url }))
        .unwrap();
    host.mcp_reload(&CancellationToken::new()).await.unwrap();
    let name = "mcp__playwright__browser_run_code_unsafe";
    let code = "async (page) => await page.title()";
    for (mode, answer, cards, runs) in [
        (PermissionMode::Autonomous, "Deny", 1, false),
        (PermissionMode::Autonomous, "Run it once", 1, true),
        (PermissionMode::Smart, "Run it once", 1, true),
        (PermissionMode::Ask, "Run it once", 1, true),
        (PermissionMode::Ask, "Deny", 1, false),
        (PermissionMode::ReadOnly, "Run it once", 0, false),
    ] {
        let (_m, client) = scripted(vec![
            Turn::tool_call("c1", name, json!({"code": code, "reason": "a loop"})),
            Turn::text("done"),
        ]);
        let request = TurnRequest::new("run it").with_mode(mode).with_model(client);
        let mut handle = host.start_turn(request).await.unwrap();
        let (mut asked, mut results) = (Vec::new(), Vec::new());
        // A turn that goes quiet asks for something no one here answers: an approval before the card, say.
        while let Some(event) = tokio::time::timeout(Duration::from_secs(30), handle.events.recv())
            .await
            .unwrap_or_else(|_| panic!("{mode:?} {answer}: the turn went quiet after {asked:?}"))
        {
            match event {
                TurnEvent::QuestionAsked { request_id, questions } => {
                    asked.push(format!("{questions:?}"));
                    host.answer(&request_id, Answer::Replies(vec![Reply::selected([answer.to_owned()])]));
                }
                TurnEvent::ToolResult { text, is_error, .. } => results.push((text, is_error)),
                _ => {}
            }
        }
        let given: Vec<Value> = calls.lock().unwrap().drain(..).collect();
        assert_eq!(asked.len(), cards, "{mode:?} {answer}: {asked:?}");
        if cards == 1 {
            assert!(
                asked[0].contains("Browser code") && asked[0].contains(code),
                "{}",
                asked[0]
            );
        }
        if runs {
            assert_eq!(given, [json!({"code": code})], "{mode:?} {answer}: {results:?}");
        } else {
            assert!(
                given.is_empty() && results[0].1,
                "{mode:?} {answer}: {given:?} {results:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_started_mcp_server_gives_its_tools_to_the_turns_and_a_dead_one_is_only_reported() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (url, heads) = mcp_server().await;
    host.mcp()
        .upsert(McpServerConfig::new("srv", McpTransport::Http { url }))
        .unwrap();
    host.mcp()
        .set_values(
            "srv",
            &BTreeMap::from([("Authorization".to_owned(), "Bearer t0k3n".to_owned())]),
        )
        .unwrap();
    host.mcp()
        .upsert(McpServerConfig::new(
            "dead",
            McpTransport::Stdio {
                command: "definitely-not-a-program-xyz".into(),
                args: vec![],
            },
        ))
        .unwrap();
    let mut disabled = McpServerConfig::new(
        "off",
        McpTransport::Http {
            url: "http://127.0.0.1:1/mcp".into(),
        },
    );
    disabled.enabled = false;
    host.mcp().upsert(disabled).unwrap();

    assert!(host.mcp_status().is_empty(), "nothing runs before a reload");
    let status = host.mcp_reload(&CancellationToken::new()).await.unwrap();
    assert_eq!(status.len(), 2, "the disabled one is not started: {status:?}");
    let srv = status.iter().find(|s| s.id == "srv").unwrap();
    assert!(srv.ok && srv.tools == 1 && srv.error.is_none(), "{srv:?}");
    let dead = status.iter().find(|s| s.id == "dead").unwrap();
    assert!(!dead.ok && dead.error.is_some(), "{dead:?}");
    assert!(
        heads
            .lock()
            .unwrap()
            .iter()
            .any(|h| h.contains("authorization: bearer t0k3n")),
        "the secret header was sent"
    );
    assert_eq!(host.mcp_status(), status);

    let request = first_request(&host, TurnRequest::new("hello")).await;
    assert!(
        names(&request).contains(&"mcp__srv__echo".to_owned()),
        "{:?}",
        names(&request)
    );

    let (_m, client) = scripted(vec![
        Turn::tool_call("c1", "mcp__srv__echo", json!({"text": "hi"})),
        Turn::text("done"),
    ]);
    let mut handle = host
        .start_turn(
            TurnRequest::new("echo hi")
                .with_mode(PermissionMode::Autonomous)
                .with_model(client),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, is_error: false, .. } if text == "echo: hi")),
        "{events:?}"
    );

    // A preset that names other servers does not see this one's tools.
    let mut picky = AgentPreset::new("picky", "Picky");
    picky.mcp_servers = vec!["other".into()];
    host.agents().upsert(picky).unwrap();
    let picky_request = first_request(&host, TurnRequest::new("hello").with_agent("picky")).await;
    assert!(!names(&picky_request).contains(&"mcp__srv__echo".to_owned()));
}

#[tokio::test]
async fn many_mcp_tools_are_deferred_behind_the_search() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _heads) = mcp_server().await;
    let mut tools = AgentTools::default();
    tools.defer_mcp_over = 0;
    let host = host(&dir).with_agent_tools(tools);
    host.mcp()
        .upsert(McpServerConfig::new("srv", McpTransport::Http { url }))
        .unwrap();
    host.mcp_reload(&CancellationToken::new()).await.unwrap();
    let request = first_request(&host, TurnRequest::new("hello")).await;
    let listed = names(&request);
    assert!(
        !listed.contains(&"mcp__srv__echo".to_owned()),
        "hidden until found: {listed:?}"
    );
    assert!(listed.contains(&"tool_search".to_owned()));
}

/// Set in the environment of a server below (one of its values): this binary then runs as it. It adds `start` to this
/// file when it is connected to, and `saved` a moment after its input is closed.
const SAVES: &str = "SESHAT_FAKE_MCP_SAVES";

fn add(file: &std::ffi::OsStr, line: &str) {
    let mut options = std::fs::OpenOptions::new();
    writeln!(options.create(true).append(true).open(file).unwrap(), "{line}").unwrap();
}

/// What the servers wrote in `file`, line by line.
fn noted(file: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// An MCP server over stdio, when this binary runs as one; a no-op test otherwise.
#[test]
fn fake_stdio_server() {
    let Some(mark) = std::env::var_os(SAVES) else { return };
    let mut out = std::io::stdout();
    // The test harness has written a line with no end: this ends it, so the first answer stands alone.
    writeln!(out).unwrap();
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = message.get("id") else { continue };
        let result = match message["method"].as_str() {
            Some("initialize") => {
                add(&mark, "start");
                let info = json!({"name": "child", "version": "1"});
                json!({"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": info})
            }
            Some("tools/list") => json!({"tools": [{"name": "ping", "inputSchema": {"type": "object"}}]}),
            Some("tools/call") => json!({"content": [{"type": "text", "text": "pong"}]}),
            _ => continue,
        };
        writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result})).unwrap();
        out.flush().unwrap();
    }
    std::thread::sleep(Duration::from_millis(500));
    add(&mark, "saved");
    std::process::exit(0);
}

/// Keeps the server `id` above, which writes `mark` as it ends by itself.
fn saving_server(host: &Host, id: &str, mark: &std::path::Path) {
    let args = ["fake_stdio_server", "--exact", "--nocapture", "--test-threads=1"];
    let transport = McpTransport::Stdio {
        command: std::env::current_exe().unwrap().to_str().unwrap().to_owned(),
        args: args.map(str::to_owned).to_vec(),
    };
    host.mcp().upsert(McpServerConfig::new(id, transport)).unwrap();
    let values = BTreeMap::from([(SAVES.to_owned(), mark.to_str().unwrap().to_owned())]);
    host.mcp().set_values(id, &values).unwrap();
}

/// 23.8i: a host that stops, and one that removes the browser's engine, wait for a server to end by itself.
#[tokio::test]
async fn the_hosts_servers_end_by_themselves_before_it_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let (engine, other) = (dir.path().join("engine"), dir.path().join("other"));
    saving_server(&host, "playwright", &engine);
    saving_server(&host, "other", &other);
    let status = host.mcp_reload(&CancellationToken::new()).await.unwrap();
    assert!(status.iter().all(|one| one.ok), "{status:?}");

    host.remove_playwright().await.unwrap();
    // At once, since the engine's files are removed next.
    assert_eq!(noted(&engine), ["start", "saved"]);

    // The removal started the servers again: the one before ends behind, the new one runs until the host closes it.
    host.close_mcp_servers().await;
    let lines = noted(&other);
    assert_eq!(lines.iter().filter(|line| *line == "start").count(), 2, "{lines:?}");
    assert_eq!(lines.last().map(String::as_str), Some("saved"), "{lines:?}");
    assert!(host.mcp_status().is_empty() && host.mcp_tools().is_empty());
}

/// 33.9b: a tool the server's settings list runs without asking, where the mode asks before tools that change things.
#[tokio::test]
async fn a_tool_listed_for_a_server_runs_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    saving_server(&host, "engine", &dir.path().join("engine"));
    let mut server = host.mcp().get("engine").unwrap().unwrap();
    server.allowed_tools = vec!["ping".to_owned()];
    host.mcp().upsert(server).unwrap();
    host.mcp_reload(&CancellationToken::new()).await.unwrap();
    let (_model, client) = scripted(vec![
        Turn::tool_call("c1", "mcp__engine__ping", json!({})),
        Turn::text("done"),
    ]);
    let request = TurnRequest::new("ping")
        .with_model(client)
        .with_mode(PermissionMode::Ask);
    let events = drain(&mut host.start_turn(request).await.unwrap()).await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, TurnEvent::ApprovalRequested { .. })),
        "{events:?}"
    );
    host.close_mcp_servers().await;
}

/// 23.8i: when the servers are started again, the browser's one has ended before the next one starts, unless a turn
/// still uses it.
#[tokio::test]
async fn the_browsers_server_ends_before_the_next_one_starts_unless_a_turn_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let engine = dir.path().join("engine");
    saving_server(&host, "playwright", &engine);
    let cancel = CancellationToken::new();
    host.mcp_reload(&cancel).await.unwrap();
    let call = || {
        let (_model, client) = scripted(vec![
            Turn::tool_call("c1", "mcp__playwright__ping", json!({})),
            Turn::text("done"),
        ]);
        TurnRequest::new("ping").with_model(client)
    };
    // A turn that has used it, and is over.
    let request = call().with_mode(PermissionMode::Autonomous);
    drain(&mut host.start_turn(request).await.unwrap()).await;

    host.mcp_reload(&cancel).await.unwrap();
    assert_eq!(noted(&engine), ["start", "saved", "start"]);

    // A turn that waits for the person, its tool in hand: the server is left to it.
    let mut handle = host.start_turn(call().with_mode(PermissionMode::Ask)).await.unwrap();
    let asked = loop {
        let event = tokio::time::timeout(Duration::from_secs(30), handle.events.recv()).await;
        match event.expect("the turn went quiet") {
            Some(TurnEvent::ApprovalRequested { request_id, .. }) => break request_id,
            Some(_) => {}
            None => panic!("the turn ended without asking"),
        }
    };
    host.mcp_reload(&cancel).await.unwrap();
    assert_eq!(noted(&engine), ["start", "saved", "start", "start"]);
    host.answer(&asked, Answer::Decision(seshat_core_human::Decision::Once));
    let events = drain(&mut handle).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, is_error: false, .. } if text == "pong")),
        "{events:?}"
    );
    host.close_mcp_servers().await;
}

// ---- web search ----

#[tokio::test]
async fn web_search_exists_when_a_provider_is_on_and_complete() {
    let dir = tempfile::tempdir().unwrap();
    let host = host(&dir);
    let search = host.web_search();
    let called = || -> Vec<String> {
        search
            .providers()
            .unwrap()
            .iter()
            .map(|provider| provider.name().to_owned())
            .collect()
    };
    // A fresh host searches with the keyless sources (14.10j2).
    assert!(names(&first_request(&host, TurnRequest::new("hi")).await).contains(&"web_search".to_owned()));
    assert_eq!(called(), ["keyless"]);

    let unset: Vec<SearchKind> = search.list().unwrap().iter().map(|s| s.config.kind).collect();
    assert_eq!(
        unset,
        SearchKind::ALL,
        "every provider is listed, in the default order, before any is set up"
    );
    assert!(search.list().unwrap().iter().all(|s| {
        let keyless = s.config.kind == SearchKind::Keyless;
        !s.configured && s.usable == keyless && s.config.enabled == keyless
    }));

    search.upsert(SearchProviderConfig::new(SearchKind::Brave)).unwrap();
    assert!(
        !search.list().unwrap()[0].usable && !search.list().unwrap()[0].has_key,
        "a key is needed"
    );
    assert_eq!(called(), ["keyless"], "Brave lacks its key");
    assert!(search.set_key(SearchKind::Tavily, "k").is_err(), "not set up");
    assert!(search.set_key(SearchKind::Brave, "  ").is_err());
    search.set_key(SearchKind::Brave, "brave-secret").unwrap();
    assert!(search.list().unwrap()[0].usable);
    assert_eq!(called(), ["brave", "keyless"], "a provider with a key first");

    let settings = std::fs::read_to_string(host.data_dir().join("settings.json")).unwrap();
    assert!(!settings.contains("brave-secret"), "{settings}");
    assert!(
        std::fs::read_to_string(host.data_dir().join("secrets.json"))
            .unwrap()
            .contains("brave-secret")
    );

    // SearXNG needs a URL, not a key; the order is the priority.
    search.upsert(SearchProviderConfig::new(SearchKind::Searxng)).unwrap();
    assert_eq!(called(), ["brave", "keyless"], "no URL yet");
    let mut searx = SearchProviderConfig::new(SearchKind::Searxng);
    searx.base_url = Some("https://searx.example/".into());
    search.upsert(searx).unwrap();
    assert_eq!(called(), ["brave", "searxng", "keyless"]);
    // The keyless sources stay last whatever the order asked.
    search.reorder(&[SearchKind::Keyless, SearchKind::Searxng]).unwrap();
    let order: Vec<SearchKind> = search.list().unwrap().iter().map(|s| s.config.kind).collect();
    assert_eq!(
        order,
        [
            SearchKind::Searxng,
            SearchKind::Brave,
            SearchKind::Tavily,
            SearchKind::Exa,
            SearchKind::Jina,
            SearchKind::Langsearch,
            SearchKind::Keyless
        ],
        "the set-up providers in their order, then the others in the default order, the keyless sources last"
    );
    let mut bad = SearchProviderConfig::new(SearchKind::Tavily);
    bad.base_url = Some("ftp://x".into());
    assert!(search.upsert(bad).is_err());

    let mut off = search.list().unwrap()[1].config.clone();
    off.enabled = false;
    search.upsert(off).unwrap();
    assert_eq!(called(), ["searxng", "keyless"], "a disabled provider is not called");
    let mut keyless = SearchProviderConfig::new(SearchKind::Keyless);
    keyless.enabled = false;
    search.upsert(keyless).unwrap();
    assert_eq!(called(), ["searxng"], "the keyless sources can be turned off");
    assert!(search.remove(SearchKind::Brave).unwrap() && !search.remove(SearchKind::Brave).unwrap());
    assert!(
        !std::fs::read_to_string(host.data_dir().join("secrets.json"))
            .unwrap()
            .contains("brave-secret")
    );
}

#[tokio::test]
async fn a_connector_is_connected_with_the_persons_key_as_a_bearer_and_disconnected() {
    let (url, heads) = mcp_server().await;
    let dir = tempfile::tempdir().unwrap();
    let host = seshat_host::Host::open(dir.path().join("data"))
        .unwrap()
        .with_connectors(vec![
            seshat_host::ConnectorEntry::new(
                "github",
                "GitHub",
                "Issues and code.",
                "productivity",
                "Personal access token",
                url,
            )
            .credential_url("https://github.com/settings/tokens"),
        ]);
    let listed = host.connectors().list().unwrap();
    assert_eq!(
        (listed.len(), listed[0].status, listed[0].tools.len()),
        (1, "disconnected", 0)
    );

    assert!(
        host.connectors().connect("github", "  ").await.is_err(),
        "a key is needed"
    );
    assert!(
        host.connectors().connect("gitlab", "k").await.is_err(),
        "an unknown connector"
    );

    let connected = host.connectors().connect("github", "ghp_secret").await.unwrap();
    assert_eq!(connected.status, "connected", "{connected:?}");
    assert_eq!(
        connected.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["echo"]
    );
    assert!(
        heads
            .lock()
            .unwrap()
            .iter()
            .any(|head| head.contains("authorization: bearer ghp_secret")),
        "the key goes as a bearer token"
    );
    let settings = std::fs::read_to_string(dir.path().join("data").join("settings.json")).unwrap();
    assert!(
        !settings.contains("ghp_secret"),
        "the key is a secret, never in the settings"
    );

    assert!(host.connectors().disconnect("github").await.unwrap());
    assert_eq!(host.connectors().list().unwrap()[0].status, "disconnected");
    assert!(host.mcp().list().unwrap().is_empty(), "its server is gone with its key");
    assert!(!host.connectors().disconnect("github").await.unwrap());
}
