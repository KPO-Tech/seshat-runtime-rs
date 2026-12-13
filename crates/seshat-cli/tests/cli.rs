//! The command line read, then runs on a scripted model: the answer on stdout, the rest on stderr, changes asked or
//! denied, Ctrl-C, exit codes; and the binary itself, on the scripted provider.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use seshat_cli::{Answers, Command, Exit, Options, Prepared, Provider, Sink, parse, run, tools};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn parsed(words: &[&str], env: &[(&str, &str)]) -> Result<Command, String> {
    let env: HashMap<String, String> = env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    parse(&args(words), |name| env.get(name).cloned())
}

fn options(words: &[&str], env: &[(&str, &str)]) -> Options {
    match parsed(words, env).unwrap() {
        Command::Run(options) => options,
        other => panic!("not a run: {other:?}"),
    }
}

#[test]
fn flags_win_over_variables_and_the_key_comes_from_the_environment_only() {
    let env = [
        ("SESHAT_PROVIDER", "openai"),
        ("SESHAT_MODEL", "from-env"),
        ("SESHAT_API_KEY", "sk-test"),
        ("SESHAT_WORKDIR", "/work"),
    ];
    let run = options(
        &["--model", "from-flag", "--max-turns", "5", "list", "the", "files"],
        &env,
    );
    assert_eq!(run.provider, Provider::OpenAi);
    assert_eq!((run.model.as_str(), run.max_turns), ("from-flag", 5));
    assert_eq!(run.base_url, "https://api.openai.com/v1");
    assert_eq!(run.api_key.as_deref(), Some("sk-test"));
    assert_eq!(run.dir, Path::new("/work"));
    assert_eq!(run.prompt, "list the files");
    assert!(!run.auto);

    let anthropic = options(
        &["--provider", "anthropic", "--auto", "--", "--not-a-flag"],
        &[("SESHAT_MODEL", "m")],
    );
    assert_eq!(anthropic.base_url, "https://api.anthropic.com/v1");
    assert!(anthropic.auto);
    assert_eq!(anthropic.prompt, "--not-a-flag", "after `--`, words are the prompt");

    assert_eq!(parsed(&["-h"], &[]), Ok(Command::Help));
    assert_eq!(parsed(&["--version"], &[]), Ok(Command::Version));
}

#[test]
fn a_wrong_command_line_says_what_is_wrong() {
    let scripted = [("SESHAT_PROVIDER", "scripted")];
    let error = |words: &[&str], env: &[(&str, &str)]| parsed(words, env).unwrap_err();
    assert!(error(&["--api-key", "sk-x", "hi"], &scripted).contains("SESHAT_API_KEY only"));
    assert_eq!(error(&[], &scripted), "no prompt");
    assert!(error(&["hi"], &[]).contains("no provider"));
    assert!(error(&["--provider", "gemini", "hi"], &[]).contains("unknown provider `gemini`"));
    assert!(error(&["--provider", "openai", "hi"], &[]).contains("no model"));
    assert!(error(&["--max-turns", "0", "hi"], &scripted).contains("a number of at least 1"));
    assert!(error(&["--model"], &scripted).contains("needs a value"));
    assert!(error(&["--colour", "hi"], &scripted).contains("unknown option `--colour`"));
}

/// A buffer the run writes into, read back by the test.
#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Buffer {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

struct Ran {
    exit: Exit,
    out: String,
    err: String,
}

async fn run_with(dir: &Path, flags: &[&str], turns: Vec<Turn>, answers: Answers, cancel: CancellationToken) -> Ran {
    let mut words = vec!["--dir", dir.to_str().unwrap()];
    words.extend_from_slice(flags);
    words.push("do it");
    let options = options(&words, &[("SESHAT_PROVIDER", "scripted")]);
    let model: Arc<dyn Model> = Arc::new(ScriptedModel::new(turns));
    let (out, err) = (Buffer::default(), Buffer::default());
    let exit = run(
        &options,
        model,
        Prepared::new(tools().unwrap()),
        answers,
        Arc::new(Mutex::new(out.clone())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        cancel,
    )
    .await;
    Ran {
        exit,
        out: out.text(),
        err: err.text(),
    }
}

fn write_turns() -> Vec<Turn> {
    vec![
        Turn::tool_call("c1", "write_file", json!({"path": "note.txt", "content": "hello"})),
        Turn::text("Done."),
    ]
}

#[tokio::test]
async fn the_answer_goes_to_stdout_and_the_tools_to_stderr() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("readme.md"), "# A project\n").unwrap();
    let turns = vec![Turn::tool_call("c1", "list_dir", json!({})), Turn::text("One readme.")];
    let ran = run_with(dir.path(), &[], turns, Answers::Nobody, CancellationToken::new()).await;
    assert_eq!(ran.exit, Exit::Finished);
    assert_eq!(ran.exit.code(), 0);
    assert_eq!(ran.out, "One readme.\n", "only the answer");
    assert!(ran.err.contains("-> list_dir {}"), "{}", ran.err);
    assert!(ran.err.contains("<- readme.md"), "{}", ran.err);
    assert!(ran.err.contains("[Finished after 2 model calls"), "{}", ran.err);
}

#[tokio::test]
async fn with_no_one_to_ask_a_change_is_denied() {
    let dir = tempfile::tempdir().unwrap();
    let ran = run_with(
        dir.path(),
        &[],
        write_turns(),
        Answers::Nobody,
        CancellationToken::new(),
    )
    .await;
    assert!(!dir.path().join("note.txt").exists());
    assert!(ran.err.contains("<- write_file denied"), "{}", ran.err);
    assert_eq!(ran.exit, Exit::Finished);
}

#[tokio::test]
async fn a_change_is_asked_and_runs_only_when_approved() {
    let dir = tempfile::tempdir().unwrap();
    let refused = run_with(
        dir.path(),
        &[],
        write_turns(),
        Answers::Ask(Box::new(Cursor::new("n\n"))),
        CancellationToken::new(),
    )
    .await;
    // The arguments in either order: with `serde_json`'s `preserve_order` (which a dependency of the window turns on),
    // they keep the model's order.
    let asked = refused
        .err
        .lines()
        .find(|line| line.starts_with("?? write_file {"))
        .unwrap_or_default();
    assert!(
        asked.contains("\"content\":\"hello\"") && asked.contains("\"path\":\"note.txt\""),
        "{}",
        refused.err
    );
    assert!(!dir.path().join("note.txt").exists());

    let approved = run_with(
        dir.path(),
        &[],
        write_turns(),
        Answers::Ask(Box::new(Cursor::new("o\n"))),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(std::fs::read_to_string(dir.path().join("note.txt")).unwrap(), "hello");
    assert_eq!(approved.out, "Done.\n");
}

fn question_turns() -> Vec<Turn> {
    vec![
        Turn::tool_call(
            "c1",
            "ask_user_question",
            json!({"questions": [{
                "question": "Which target first?",
                "header": "Target",
                "options": [{"label": "Linux", "description": "servers"}, {"label": "Windows", "description": "desktops"}]
            }]}),
        ),
        Turn::text("Noted."),
    ]
}

#[tokio::test]
async fn a_question_of_the_model_is_asked_in_the_terminal_and_a_number_answers_it() {
    let dir = tempfile::tempdir().unwrap();
    let ran = run_with(
        dir.path(),
        &[],
        question_turns(),
        Answers::Ask(Box::new(Cursor::new("2\n"))),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(ran.exit, Exit::Finished);
    assert!(ran.err.contains("?? [1/1] Target Which target first?"), "{}", ran.err);
    assert!(
        ran.err.contains(
            "   1) Linux - servers
   2) Windows - desktops
"
        ),
        "{}",
        ran.err
    );
    assert!(ran.err.contains("a number, or your own answer: "), "{}", ran.err);
    assert!(
        ran.err.contains("<- User answered your questions:"),
        "the model got the answer: {}",
        ran.err
    );
    assert_eq!(
        ran.out,
        "Noted.
"
    );
}

#[tokio::test]
async fn own_words_and_an_end_of_input_are_answers_too() {
    let dir = tempfile::tempdir().unwrap();
    let own = run_with(
        dir.path(),
        &[],
        question_turns(),
        Answers::Ask(Box::new(Cursor::new("macOS, please\n"))),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(own.exit, Exit::Finished);
    assert!(own.err.contains("<- User answered your questions:"), "{}", own.err);
    let silent = run_with(
        dir.path(),
        &[],
        question_turns(),
        Answers::Ask(Box::new(Cursor::new(""))),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(
        silent.exit,
        Exit::Finished,
        "a question nobody answers does not end the run"
    );
    assert!(silent.err.contains("did not answer"), "{}", silent.err);
}

#[tokio::test]
async fn with_no_one_to_ask_the_question_tool_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let ran = run_with(
        dir.path(),
        &[],
        question_turns(),
        Answers::Nobody,
        CancellationToken::new(),
    )
    .await;
    assert_eq!(ran.exit, Exit::Finished);
    assert!(!ran.err.contains("?? [1/1]"), "nobody is asked: {}", ran.err);
    assert!(ran.err.contains("ask_user_question"), "the model tried it: {}", ran.err);
    assert!(!ran.err.contains("User answered"), "{}", ran.err);
}

#[tokio::test]
async fn auto_runs_changes_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let ran = run_with(
        dir.path(),
        &["--auto"],
        write_turns(),
        Answers::Nobody,
        CancellationToken::new(),
    )
    .await;
    assert!(!ran.err.contains("??") && !ran.err.contains("denied"), "{}", ran.err);
    assert_eq!(std::fs::read_to_string(dir.path().join("note.txt")).unwrap(), "hello");
}

#[tokio::test]
async fn ctrl_c_and_limits_have_their_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        stopper.cancel();
    });
    // The delay comes first: the answer would arrive after 30 s.
    let slow = vec![
        Turn::new()
            .delay(Duration::from_secs(30))
            .event(seshat_core_types::Event::MessageFinished {
                message: seshat_core_types::Message::assistant("late"),
                stop_reason: seshat_core_types::StopReason::EndTurn,
                usage: seshat_core_types::Usage::default(),
            }),
    ];
    let cancelled = run_with(dir.path(), &[], slow, Answers::Nobody, cancel).await;
    assert_eq!((cancelled.exit, cancelled.exit.code()), (Exit::Cancelled, 130));

    let looping = (0..3)
        .map(|n| Turn::tool_call(format!("c{n}"), "list_dir", json!({})))
        .collect();
    let limited = run_with(
        dir.path(),
        &["--max-turns", "1"],
        looping,
        Answers::Nobody,
        CancellationToken::new(),
    )
    .await;
    assert_eq!((limited.exit, limited.exit.code()), (Exit::Limit, 3));
}

#[test]
fn the_binary_runs_on_the_scripted_provider_and_reports_bad_usage() {
    let binary = env!("CARGO_BIN_EXE_seshat-rs");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let done = std::process::Command::new(binary)
        .args(["--provider", "scripted", "--dir"])
        .arg(dir.path())
        .arg("what is here?")
        .env_remove("SESHAT_PROVIDER")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(done.status.code(), Some(0), "{}", String::from_utf8_lossy(&done.stderr));
    assert_eq!(
        String::from_utf8_lossy(&done.stdout),
        "That is what this directory holds (a scripted answer: no model was called).\n"
    );
    assert!(String::from_utf8_lossy(&done.stderr).contains("<- a.txt"));

    let usage = std::process::Command::new(binary)
        .env("SESHAT_PROVIDER", "scripted")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).starts_with("seshat-rs: no prompt"));
}

// ---- Ollama ----

#[test]
fn the_ollama_provider_needs_no_key_and_finds_its_address() {
    let run = options(&["--provider", "ollama", "--model", "lfm3", "hi"], &[]);
    assert_eq!(run.provider, Provider::Ollama);
    assert_eq!(run.base_url, "http://localhost:11434");
    assert_eq!((run.api_key, run.num_ctx), (None, None));

    let host = options(
        &["--provider", "ollama", "--model", "lfm3", "--num-ctx", "16384", "hi"],
        &[("OLLAMA_HOST", "gpu.lan:11500")],
    );
    assert_eq!(host.base_url, "http://gpu.lan:11500");
    assert_eq!(host.num_ctx, Some(16384));

    // The flag wins over the variable.
    let flag = options(
        &[
            "--provider",
            "ollama",
            "--model",
            "m",
            "--base-url",
            "http://other:1",
            "hi",
        ],
        &[("OLLAMA_HOST", "gpu.lan:11500")],
    );
    assert_eq!(flag.base_url, "http://other:1");

    let error = |words: &[&str]| parsed(words, &[]).unwrap_err();
    assert!(error(&["--provider", "ollama", "hi"]).contains("no model"));
    assert!(error(&["--provider", "ollama", "--model", "m", "--num-ctx", "10", "hi"]).contains("--num-ctx"));
}

#[test]
fn the_file_sets_the_ollama_context() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("c.toml");
    std::fs::write(&file, "provider = \"ollama\"\nmodel = \"lfm3\"\nnum_ctx = 8192\n").unwrap();
    let path = file.to_string_lossy().into_owned();
    let run = options(&["--config", &path, "hi"], &[]);
    assert_eq!((run.provider, run.num_ctx), (Provider::Ollama, Some(8192)));
    let flag = options(&["--config", &path, "--num-ctx", "4096", "hi"], &[]);
    assert_eq!(flag.num_ctx, Some(4096));
}

#[test]
fn the_binary_answers_through_an_ollama_server() {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut data = Vec::new();
        let mut buffer = [0u8; 4096];
        let body = loop {
            let read = socket.read(&mut buffer).unwrap();
            assert!(read > 0, "the binary closed before sending a whole request");
            data.extend_from_slice(&buffer[..read]);
            let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
            let length: usize = head
                .lines()
                .find_map(|line| {
                    line.strip_prefix("content-length:")
                        .map(|value| value.trim().parse().unwrap())
                })
                .unwrap_or(0);
            if data.len() >= end + 4 + length {
                break String::from_utf8_lossy(&data[end + 4..end + 4 + length]).to_string();
            }
        };
        let answer = concat!(
            r#"{"message":{"role":"assistant","content":"Bonjour"},"done":false}"#,
            "\n",
            r#"{"message":{"content":""},"done":true,"done_reason":"stop","prompt_eval_count":3,"eval_count":1}"#,
            "\n"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        );
        socket.write_all(response.as_bytes()).unwrap();
        body
    });
    let dir = tempfile::tempdir().unwrap();
    let done = std::process::Command::new(env!("CARGO_BIN_EXE_seshat-rs"))
        .args([
            "--provider",
            "ollama",
            "--model",
            "lfm3",
            "--num-ctx",
            "8192",
            "--base-url",
            &url,
            "--dir",
        ])
        .arg(dir.path())
        .arg("hello")
        .env("SESHAT_HOME", dir.path())
        .env_remove("SESHAT_PROVIDER")
        .env_remove("SESHAT_API_KEY")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(done.status.code(), Some(0), "{}", String::from_utf8_lossy(&done.stderr));
    assert_eq!(String::from_utf8_lossy(&done.stdout), "Bonjour\n");
    let sent: serde_json::Value = serde_json::from_str(&server.join().unwrap()).unwrap();
    assert_eq!(sent["model"], "lfm3");
    assert_eq!(sent["options"]["num_ctx"], 8192);
    assert!(
        sent["tools"].as_array().is_some_and(|tools| !tools.is_empty()),
        "the agent's tools are sent"
    );
}

/// An Ollama server of the test's own: in each conversation it asks for the browser's tools, then for a page, then says
/// it is done. It serves for as long as the test runs.
fn ollama_that_opens_a_page() -> String {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            let mut data = Vec::new();
            let mut buffer = [0u8; 4096];
            let (head, body) = loop {
                let read = socket.read(&mut buffer).unwrap();
                if read == 0 {
                    break (String::new(), Vec::new());
                }
                data.extend_from_slice(&buffer[..read]);
                let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map_or(0, |value| value.trim().parse().unwrap());
                if data.len() >= end + 4 + length {
                    break (head, data[end + 4..end + 4 + length].to_vec());
                }
            };
            if !head.starts_with("post /api/chat") {
                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let answered = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "tool")
                .count();
            let call = |name: &str, arguments: serde_json::Value| {
                let function = serde_json::json!({"name": name, "arguments": arguments});
                serde_json::json!({"role": "assistant", "content": "", "tool_calls": [{"function": function}]})
            };
            let message = match answered {
                0 => call("tool_search", serde_json::json!({"query": "select:browser_open"})),
                // A local address is refused to the page: the browser is started all the same, and nothing leaves.
                1 => call("browser_open", serde_json::json!({"url": "http://127.0.0.1:9/"})),
                _ => serde_json::json!({"role": "assistant", "content": "done"}),
            };
            let answer = format!(
                "{}\n{}\n",
                serde_json::json!({"message": message, "done": false}),
                serde_json::json!({"message": {"content": ""}, "done": true, "done_reason": "stop"})
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _ = socket.write_all(response.as_bytes());
        }
    });
    url
}

/// 23.8j: once the program has ended, the temporary profile of the browser it started is gone. With the browser named by
/// `SESHAT_BROWSER`; the test is skipped without it.
#[test]
fn a_run_and_a_chat_leave_no_browser_profile_behind() {
    use std::io::Write;

    if std::env::var_os("SESHAT_BROWSER").is_none_or(|path| path.is_empty()) {
        eprintln!("skipped: set SESHAT_BROWSER to a Chrome, Edge or Chromium to run it");
        return;
    }
    let url = ollama_that_opens_a_page();
    for word in ["run", "chat"] {
        let dir = tempfile::tempdir().unwrap();
        // The program's temporary folder, where the browser's profile goes.
        let temporary = dir.path().join("temporary");
        std::fs::create_dir(&temporary).unwrap();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_seshat-rs"));
        if word == "chat" {
            command.arg("chat");
        }
        command
            .args(["--provider", "ollama", "--model", "lfm3", "--num-ctx", "8192", "--auto"])
            .args(["--base-url", &url, "--dir"])
            .arg(dir.path());
        if word == "run" {
            command.arg("open it");
        }
        for name in ["TMPDIR", "TMP", "TEMP"] {
            command.env(name, &temporary);
        }
        let mut child = command
            .env("SESHAT_HOME", dir.path())
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env_remove("SESHAT_PROVIDER")
            .env_remove("SESHAT_API_KEY")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // A chat reads this and ends with its input; a run reads nothing of it.
        let _ = child.stdin.take().unwrap().write_all(b"open it\n/exit\n");
        let done = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&done.stderr);
        assert_eq!(done.status.code(), Some(0), "{word}: {said}");
        assert!(said.contains("-> browser_open"), "{word}: {said}");
        let left: Vec<_> = std::fs::read_dir(&temporary)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("seshat-browser-"))
            .collect();
        assert!(left.is_empty(), "{word}: {left:?} {said}");
    }
}

// ---- Signing in with a ChatGPT account ----

mod chatgpt {
    use std::sync::{Arc, Mutex};

    use seshat_cli::{Command, Exit, FileTokenStore, Provider, Sink, login};
    use seshat_model_api::CancellationToken;
    use seshat_model_api::codex::auth::{ChatGptAuth, TokenStore, Tokens};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{Buffer, options, parsed};

    #[test]
    fn login_logout_and_the_chatgpt_provider_are_read() {
        let home = [("SESHAT_HOME", "/home/ana"), ("HOME", "/ignored")];
        let Ok(Command::Login(account)) = parsed(&["login"], &home) else {
            panic!("not a login")
        };
        assert_eq!(
            account.tokens_file,
            std::path::Path::new("/home/ana/.seshat-rs/chatgpt.json")
        );
        assert_eq!(account.issuer, "https://auth.openai.com");
        assert!(matches!(parsed(&["logout"], &[]), Ok(Command::Logout(_))));
        let literal = options(&["--", "login"], &[("SESHAT_PROVIDER", "scripted")]);
        assert_eq!(literal.prompt, "login", "after `--`, a prompt");
        let chatgpt = options(
            &["--provider", "chatgpt", "--model", "gpt-x", "hi"],
            &[("SESHAT_CHATGPT_ISSUER", "http://x")],
        );
        assert_eq!(chatgpt.provider, Provider::ChatGpt);
        assert_eq!(chatgpt.base_url, "https://chatgpt.com/backend-api/codex");
        assert_eq!(chatgpt.account.issuer, "http://x");
    }

    #[tokio::test]
    async fn the_token_file_round_trips_and_is_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileTokenStore::new(dir.path().join("nested/chatgpt.json"));
        assert!(store.load().await.unwrap().is_none());
        store.save(&Tokens::new("acc", "ref", 42)).await.unwrap();
        assert_eq!(store.load().await.unwrap(), Some(Tokens::new("acc", "ref", 42)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.path().join("nested/chatgpt.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "only its owner reads it");
        }
        store.clear().await.unwrap();
        store.clear().await.unwrap();
        assert!(store.load().await.unwrap().is_none());
        std::fs::write(dir.path().join("broken.json"), "{not json").unwrap();
        let broken = FileTokenStore::new(dir.path().join("broken.json"))
            .load()
            .await
            .unwrap_err();
        assert!(broken.message().contains("sign in again"));
    }

    /// The sign-in service: one canned JSON answer per connection, in order.
    async fn service(answers: Vec<(&'static str, &'static str)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buffer = vec![0_u8; 8192];
                let _ = socket.read(&mut buffer).await;
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn login_shows_the_code_and_keeps_the_tokens() {
        let url = service(vec![
            (
                "200 OK",
                r#"{"device_auth_id":"dev","user_code":"WXYZ-9876","interval":"1"}"#,
            ),
            ("200 OK", r#"{"authorization_code":"code","code_verifier":"verifier"}"#),
            (
                "200 OK",
                r#"{"access_token":"acc","refresh_token":"ref","expires_in":3600}"#,
            ),
        ])
        .await;
        let dir = tempfile::tempdir().unwrap();
        let store = FileTokenStore::new(dir.path().join("chatgpt.json"));
        let err = Buffer::default();
        let sink: Sink = Arc::new(Mutex::new(err.clone()));
        let auth = ChatGptAuth::new(Arc::default()).unwrap().with_issuer(&url);
        let exit = login(&auth, &store, &sink, &CancellationToken::new()).await;
        assert_eq!(exit, Exit::Finished);
        let shown = err.text();
        assert!(
            shown.contains(&format!("Open {url}/codex/device and type this code: WXYZ-9876")),
            "{shown}"
        );
        assert!(
            !shown.contains("acc") && !shown.contains("verifier"),
            "no token on the screen: {shown}"
        );
        assert_eq!(store.load().await.unwrap().unwrap().access_token, "acc");
    }

    #[tokio::test]
    async fn a_refused_sign_in_fails_and_keeps_nothing() {
        let url = service(vec![("500 Internal Server Error", "{}")]).await;
        let dir = tempfile::tempdir().unwrap();
        let store = FileTokenStore::new(dir.path().join("chatgpt.json"));
        let sink: Sink = Arc::new(Mutex::new(Buffer::default()));
        let auth = ChatGptAuth::new(Arc::default()).unwrap().with_issuer(&url);
        assert_eq!(
            login(&auth, &store, &sink, &CancellationToken::new()).await,
            Exit::Failed
        );
        assert!(store.load().await.unwrap().is_none());
    }
}
