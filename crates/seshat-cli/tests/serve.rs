//! `seshat-rs serve`: the flags, and the real binary listening, printing its address and token, and answering.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};

use seshat_cli::{Command, parse, token_line};

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| (*w).to_owned()).collect()
}

#[test]
fn the_flags_of_serve_are_read_and_its_defaults_are_apart_from_the_command_lines_own_folder() {
    let env = |name: &str| (name == "SESHAT_HOME").then(|| "/home/ana".to_owned());
    let Ok(Command::Serve(options)) = parse(&words(&["serve"]), env) else {
        panic!("not serve")
    };
    assert_eq!(options.addr, "127.0.0.1:8090");
    assert_eq!(
        options.data_dir,
        PathBuf::from("/home/ana").join(".seshat-rs").join("host")
    );
    assert_eq!(options.token, None);

    let Ok(Command::Serve(options)) = parse(
        &words(&["serve", "--addr", "127.0.0.1:0", "--data-dir", "d", "--token", "abc"]),
        env,
    ) else {
        panic!("not serve")
    };
    assert_eq!(
        (options.addr.as_str(), options.token.as_deref()),
        ("127.0.0.1:0", Some("abc"))
    );
    assert_eq!(options.data_dir, PathBuf::from("d"));

    let from_env = |name: &str| (name == "SESHAT_SERVE_TOKEN").then(|| "from-env".to_owned());
    let Ok(Command::Serve(options)) = parse(&words(&["serve"]), from_env) else {
        panic!("not serve")
    };
    assert_eq!(options.token.as_deref(), Some("from-env"));

    assert!(
        parse(&words(&["serve", "--bogus"]), env)
            .unwrap_err()
            .contains("unknown option `--bogus`")
    );
    assert!(
        parse(&words(&["serve", "--addr"]), env)
            .unwrap_err()
            .contains("needs a value")
    );
    // From the standard input: what the environment says is left aside, and the two flags do not go together.
    let Ok(Command::Serve(options)) = parse(&words(&["serve", "--token-stdin"]), from_env) else {
        panic!("not serve")
    };
    assert_eq!((options.token_stdin, options.token), (true, None));
    assert!(
        parse(&words(&["serve", "--token-stdin", "--token", "abc"]), env)
            .unwrap_err()
            .contains("use one")
    );
    // A prompt that happens to contain the word is still a prompt.
    let scripted = |name: &str| (name == "SESHAT_PROVIDER").then(|| "scripted".to_owned());
    assert!(matches!(
        parse(&words(&["--", "serve", "it"]), scripted),
        Ok(Command::Run(_))
    ));
}

/// One request on a plain socket: the status line and the body.
fn http(addr: &str, request: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .write_all(format!("{request}\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned())
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program, kept away from this machine's person: no sandbox program, so that it writes no refusal on the real
/// secret folders (it would for `SESHAT_SANDBOXD`, which `cargo xtask sandbox` sets), a home of its own, and on Linux
/// no session bus, whose keyring would ask the person to unlock it.
fn program(home: &Path) -> Process {
    let mut command = Process::new(env!("CARGO_BIN_EXE_seshat-rs"));
    command
        .env("SESHAT_SANDBOXD", home.join("no-sandbox-program"))
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .stderr(Stdio::null());
    for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
        command.env(name, home);
    }
    command
}

#[test]
fn the_binary_listens_prints_its_address_and_token_and_answers() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = program(dir.path())
        .args(["serve", "--addr", "127.0.0.1:0", "--data-dir"])
        .arg(dir.path())
        .args(["--token", "secret-token"])
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    let running = Running(child);
    let info: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(info["token"], "secret-token");
    let addr = info["addr"].as_str().unwrap().to_owned();
    assert!(
        addr.starts_with("127.0.0.1:") && !addr.ends_with(":0"),
        "the port that was bound: {addr}"
    );

    let (status, body) = http(&addr, "GET /health HTTP/1.1");
    assert_eq!(status, 200);
    assert!(body.contains("\"status\":\"ok\""), "{body}");
    assert_eq!(
        http(&addr, "GET /api/v1/sessions HTTP/1.1").0,
        401,
        "no token, no sessions"
    );
    let (status, body) = http(
        &addr,
        "GET /api/v1/sessions HTTP/1.1\r\nAuthorization: Bearer secret-token",
    );
    assert_eq!((status, body.trim().contains("\"sessions\"")), (200, true), "{body}");
    assert!(
        dir.path().join("sessions.db").exists(),
        "the host keeps its data in the folder it was given"
    );
    drop(running);
}

#[test]
fn a_token_is_one_line_of_visible_characters_and_nothing_else_is_read() {
    let long = "a".repeat(4096);
    let ended = format!("{long}\r\n");
    for (given, token) in [
        ("abc\n", "abc"),
        ("abc\r\nmore\n", "abc"),
        ("abc", "abc"),
        (ended.as_str(), long.as_str()),
    ] {
        assert_eq!(token_line(given.as_bytes()).as_deref(), Ok(token));
    }
    let (over, far_over) = (format!("{long}a\n"), "a".repeat(10_000));
    for refused in ["", "\n", "two words\n", "tab\there\n", "h\u{e9}\n", &over, &far_over] {
        let said = token_line(refused.as_bytes()).unwrap_err();
        assert!(!said.contains("two words") && !said.contains("aaaa"), "{said}");
    }
    // What follows the line stays to be read.
    let mut input = "abc\nrest\n".as_bytes();
    assert_eq!(token_line(&mut input).as_deref(), Ok("abc"));
    assert_eq!(input, b"rest\n");
}

/// The status the process ends with, if it ends within `limit`.
fn ends(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let started = Instant::now();
    while started.elapsed() < limit {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// As Studio starts it: the token on the standard input, which it keeps open for the host to stop with it.
#[test]
fn a_token_given_on_the_input_serves_and_is_not_printed() {
    let dir = tempfile::tempdir().unwrap();
    let child = program(dir.path())
        .args(["serve", "--addr", "127.0.0.1:0", "--token-stdin", "--data-dir"])
        .arg(dir.path())
        .env("SESHAT_EXIT_WITH_PARENT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let mut input = running.0.stdin.take().unwrap();
    input.write_all(b"secret-from-the-pipe\n").unwrap();
    let mut first = String::new();
    BufReader::new(running.0.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(!first.contains("secret-from-the-pipe"), "{first}");
    let info: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert!(info.get("token").is_none(), "{first}");
    let addr = info["addr"].as_str().unwrap().to_owned();
    let sessions = |token: &str| {
        let request = format!("GET /api/v1/sessions HTTP/1.1\r\nAuthorization: Bearer {token}");
        http(&addr, &request).0
    };
    assert_eq!(sessions("secret-from-the-pipe"), 200);
    assert_eq!(sessions("another"), 401);
    // The window goes: the pipe closes, and the host with it.
    drop(input);
    let ended = ends(&mut running.0, Duration::from_secs(30));
    assert!(ended.is_some_and(|status| status.success()), "{ended:?}");
}

/// Set in the host's environment, which its MCP servers get: this binary then runs as one, and writes this file once it
/// has listed its tools, then a moment after its input is closed.
const SAVES: &str = "SESHAT_FAKE_MCP_SAVES";

/// An MCP server over stdio, when this binary runs as one; a no-op test otherwise.
#[test]
fn fake_stdio_server() {
    let Some(mark) = std::env::var_os(SAVES) else { return };
    let mut out = std::io::stdout();
    // The test harness has written a line with no end: this ends it, so the first answer stands alone.
    writeln!(out).unwrap();
    for line in std::io::stdin().lock().lines() {
        let message: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = message.get("id") else { continue };
        let result = match message["method"].as_str() {
            Some("initialize") => serde_json::json!({
                "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "child", "version": "1"}
            }),
            Some("tools/list") => serde_json::json!({"tools": []}),
            _ => continue,
        };
        writeln!(
            out,
            "{}",
            serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result})
        )
        .unwrap();
        out.flush().unwrap();
        if message["method"] == "tools/list" {
            std::fs::write(&mark, "listed").unwrap();
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(mark, "saved").unwrap();
    std::process::exit(0);
}

/// 23.8i: a host told to stop by its input closing ends its MCP servers, and is gone only once they are.
#[test]
fn a_host_that_stops_ends_its_servers_by_their_input_first() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mark = dir.path().join("mark");
    {
        let host = seshat_host::Host::open(&data).unwrap();
        let args = ["fake_stdio_server", "--exact", "--nocapture", "--test-threads=1"];
        let transport = seshat_host::McpTransport::Stdio {
            command: std::env::current_exe().unwrap().to_str().unwrap().to_owned(),
            args: args.map(str::to_owned).to_vec(),
        };
        host.mcp()
            .upsert(seshat_host::McpServerConfig::new("saving", transport))
            .unwrap();
    }
    let child = program(dir.path())
        .args(["serve", "--addr", "127.0.0.1:0", "--token-stdin", "--data-dir"])
        .arg(&data)
        .env("SESHAT_EXIT_WITH_PARENT", "1")
        .env(SAVES, &mark)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let mut input = running.0.stdin.take().unwrap();
    input.write_all(b"token\n").unwrap();
    let started = Instant::now();
    while !std::fs::read_to_string(&mark).is_ok_and(|text| text == "listed") {
        assert!(started.elapsed() < Duration::from_secs(30), "the server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The host keeps the server once it has read that answer.
    std::thread::sleep(Duration::from_secs(1));
    drop(input);
    let ended = ends(&mut running.0, Duration::from_secs(30));
    assert!(ended.is_some_and(|status| status.success()), "{ended:?}");
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), "saved");
}

#[test]
fn no_token_on_the_input_stops_the_start_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let output = program(dir.path())
        .args(["serve", "--addr", "127.0.0.1:0", "--token-stdin", "--data-dir"])
        .arg(dir.path())
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "nothing listens");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("no token"), "{said}");
}
