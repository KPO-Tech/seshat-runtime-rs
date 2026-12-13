//! The language servers' client against a fake server (this very binary, run again with `--play-lsp`), and against
//! rust-analyzer and gopls when they are on the machine.
//!
//! It has no test harness (`harness = false` in `Cargo.toml`): the fake speaks LSP frames on stdout, which the
//! harness's own lines would break. `main` either plays the server or runs the tests.

// Test code: printing the results is its job, and failing loudly is what a test does.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::future::Future;
use std::io::{BufRead, Write};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolRegistry};
use seshat_tools_code::lsp::{LanguageServers, ServerSpec};
use seshat_tools_files::fs::{ApplyPatch, EditFile, FileStates, WriteFile};
use seshat_tools_process::jobs::ExecutorStart;
use seshat_tools_process::process::{Executor, HostExecutor};

const PLAY: &str = "--play-lsp";
/// Makes this binary a server that, as rust-analyzer, publishes on an opening and a save, never on a change.
const PLAY_ON_SAVE: &str = "--play-lsp-on-save";
/// Makes it, beyond that, report a work around each check and publish in bursts, as rust-analyzer: an empty list, then
/// the diagnostics 0.8 s later; nothing when they did not change.
const PLAY_BURSTS: &str = "--play-lsp-bursts";
/// Makes this binary a server that, as TypeScript 7, publishes nothing and answers `textDocument/diagnostic`, refusing
/// the first one as busy.
const PLAY_PULL: &str = "--play-lsp-pull";
/// Makes this binary a server that says why on stderr and ends at once.
const QUIT: &str = "--quit-lsp";

// ---- The fake server ----

fn read_message(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0u8; length?];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn write_message(out: &mut impl Write, message: &Value) {
    let body = message.to_string();
    write!(out, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    out.flush().unwrap();
}

/// The diagnostics the fake gives a text: an error on each line that holds `BAD`, a warning for `MEH`, the language
/// it was opened as for `LANG`.
fn fake_diagnostics(text: &str, language: &str) -> Vec<Value> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.contains("BAD"))
        .map(|(number, line)| {
            json!({"range": {"start": {"line": number, "character": line.find("BAD").unwrap()},
                             "end": {"line": number, "character": 0}},
                   "severity": 1, "code": "F1", "source": "fake", "message": "BAD is not allowed"})
        })
        .chain(text.contains("MEH").then(|| {
            json!({"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                   "severity": 2, "message": "meh"})
        }))
        .chain(text.contains("LANG").then(|| {
            json!({"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                   "severity": 3, "message": format!("opened as {language}")})
        }))
        .collect()
}

/// The pull server: diagnostics only when asked.
fn fake_pull() -> ExitCode {
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut texts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut asked = 0;
    while let Some(message) = read_message(&mut input) {
        let params = &message["params"];
        let key = params["textDocument"]["uri"].as_str().unwrap_or_default().to_owned();
        match message["method"].as_str() {
            Some("initialize") => write_message(
                &mut out,
                &json!({"jsonrpc": "2.0", "id": message["id"], "result": {"capabilities": {
                    "textDocumentSync": 1,
                    "diagnosticProvider": {"interFileDependencies": false, "workspaceDiagnostics": false}}}}),
            ),
            Some("textDocument/didOpen" | "textDocument/didChange") => {
                let text = params["textDocument"]["text"]
                    .as_str()
                    .or_else(|| params["contentChanges"][0]["text"].as_str())
                    .unwrap_or_default();
                texts.insert(key, text.to_owned());
            }
            Some("textDocument/diagnostic") => {
                asked += 1;
                let answer = if asked == 1 {
                    json!({"jsonrpc": "2.0", "id": message["id"],
                           "error": {"code": -32802, "message": "ServerCancelled"}})
                } else {
                    let items = fake_diagnostics(texts.get(&key).map_or("", String::as_str), "fake");
                    json!({"jsonrpc": "2.0", "id": message["id"], "result": {"kind": "full", "items": items}})
                };
                write_message(&mut out, &answer);
            }
            _ => {}
        }
    }
    ExitCode::SUCCESS
}

/// A server for `.fake` files: an error on each line that holds `BAD`. Before answering `initialize` it asks for its
/// configuration and checks the answer, as Pyright does.
fn fake(on_save: bool, bursts: bool) -> ExitCode {
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut texts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut sent: std::collections::HashMap<String, Vec<Value>> = std::collections::HashMap::new();
    let mut works = 0u64;
    let sync = if on_save {
        json!({"openClose": true, "change": 1, "save": {"includeText": false}})
    } else {
        json!(1)
    };
    while let Some(message) = read_message(&mut input) {
        match message["method"].as_str() {
            Some("initialize") => {
                write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": 99, "method": "workspace/configuration",
                            "params": {"items": [{"section": "a"}, {"section": "b"}]}}),
                );
                let answer = read_message(&mut input).unwrap();
                assert_eq!(answer["id"], 99);
                assert_eq!(answer["result"], json!([null, null]));
                write_message(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": message["id"], "result": {"capabilities": {"textDocumentSync": sync}}}),
                );
            }
            Some(method @ ("textDocument/didOpen" | "textDocument/didChange" | "textDocument/didSave")) => {
                let params = &message["params"];
                let uri = params["textDocument"]["uri"].clone();
                let key = uri.as_str().unwrap_or_default().to_owned();
                if let Some(text) = params["textDocument"]["text"]
                    .as_str()
                    .or_else(|| params["contentChanges"][0]["text"].as_str())
                {
                    texts.insert(key.clone(), text.to_owned());
                }
                if on_save && method == "textDocument/didChange" {
                    continue;
                }
                // A save it did not ask for shows as one more error.
                let text = if method == "textDocument/didSave" && !on_save {
                    "BAD: a save it did not ask for"
                } else {
                    texts.get(&key).map_or("", String::as_str)
                };
                let language = params["textDocument"]["languageId"].as_str().unwrap_or("none");
                let diagnostics = fake_diagnostics(text, language);
                let publish = |out: &mut std::io::StdoutLock<'_>, diagnostics: &[Value]| {
                    write_message(
                        out,
                        &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                                "params": {"uri": uri, "diagnostics": diagnostics}}),
                    );
                };
                if !bursts {
                    publish(&mut out, &diagnostics);
                    continue;
                }
                works += 1;
                let progress = |out: &mut std::io::StdoutLock<'_>, kind: &str| {
                    write_message(
                        out,
                        &json!({"jsonrpc": "2.0", "method": "$/progress",
                                "params": {"token": format!("check/{works}"), "value": {"kind": kind, "title": "check"}}}),
                    );
                };
                progress(&mut out, "begin");
                if sent.get(&key) == Some(&diagnostics) {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                } else {
                    publish(&mut out, &[]);
                    std::thread::sleep(std::time::Duration::from_millis(800));
                    publish(&mut out, &diagnostics);
                    sent.insert(key, diagnostics);
                }
                progress(&mut out, "end");
            }
            _ => {}
        }
    }
    ExitCode::SUCCESS
}

// ---- The tests ----

/// Starts every server on the host, counting the starts.
fn host_start(starts: &Arc<AtomicUsize>) -> ExecutorStart {
    let starts = Arc::clone(starts);
    Arc::new(move || {
        starts.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Arc::new(HostExecutor) as Arc<dyn Executor>) })
    })
}

fn fake_spec() -> ServerSpec {
    let me = std::env::current_exe().unwrap().display().to_string();
    ServerSpec::new("fake", "fake", &["fake"], &["fake.toml"], vec![me, PLAY.to_owned()])
}

fn canonical(path: &Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap()
}

async fn a_file_is_checked_and_checked_again_after_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    std::fs::create_dir(root.join("app")).unwrap();
    std::fs::write(root.join("app/fake.toml"), "").unwrap();
    let file = root.join("app/main.fake");
    let starts = Arc::new(AtomicUsize::new(0));
    let servers = LanguageServers::new(vec![fake_spec()], host_start(&starts));

    let checked = servers
        .check(&root, &file, "fine\nBAD here\nMEH")
        .await
        .unwrap()
        .unwrap();
    assert!(checked.complete);
    assert_eq!(checked.diagnostics.len(), 2);
    let error = &checked.diagnostics[0];
    assert_eq!((error.line, error.column, error.severity), (2, 1, "error"));
    assert_eq!(error.code.as_deref(), Some("F1"));
    let summary = checked.summary("app/main.fake");
    assert!(
        summary.starts_with("fake: 1 error in `app/main.fake`, 1 warning."),
        "{summary}"
    );
    assert!(summary.contains("- 2:1 [F1] BAD is not allowed"), "{summary}");

    let fixed = servers.check(&root, &file, "fine\n").await.unwrap().unwrap();
    assert!(fixed.diagnostics.is_empty(), "the change replaced them");
    assert_eq!(fixed.summary("app/main.fake"), "fake: no error in `app/main.fake`.");
    assert!(
        servers.check(&root, &root.join("notes.txt"), "BAD").await.is_none(),
        "no server takes it"
    );
    assert_eq!(starts.load(Ordering::SeqCst), 1, "one server for the project");

    // Another root (no marker above it): another server.
    servers
        .check(&root, &root.join("other.fake"), "x")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

async fn each_extension_is_opened_with_its_language() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let me = std::env::current_exe().unwrap().display().to_string();
    let spec =
        ServerSpec::new("fake", "fake", &["fake", "FAKEX"], &[], vec![me, PLAY.to_owned()]).language("FakeX", "fake-x");
    let servers = LanguageServers::new(vec![spec], host_start(&starts));
    for (file, wanted) in [("a.fake", "opened as fake"), ("b.fakex", "opened as fake-x")] {
        let checked = servers.check(&root, &root.join(file), "LANG").await.unwrap().unwrap();
        assert!(
            checked.diagnostics.iter().any(|d| d.message == wanted),
            "{file}: {checked:?}"
        );
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1, "one server takes both");
}

async fn a_server_that_publishes_on_save_sees_each_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let me = std::env::current_exe().unwrap().display().to_string();
    let spec = ServerSpec::new("saver", "fake", &["fake"], &[], vec![me, PLAY_ON_SAVE.to_owned()]);
    let servers = LanguageServers::new(vec![spec], host_start(&starts));
    let file = root.join("main.fake");
    for (text, errors) in [
        ("BAD", 1),
        ("fine", 0),
        (
            "BAD
BAD", 2,
        ),
    ] {
        let checked = servers.check(&root, &file, text).await.unwrap().unwrap();
        assert!(checked.complete, "{text}: {checked:?}");
        assert_eq!(checked.diagnostics.len(), errors, "{text}: {checked:?}");
    }
}

async fn a_server_that_publishes_in_bursts_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let me = std::env::current_exe().unwrap().display().to_string();
    let spec = ServerSpec::new("bursts", "fake", &["fake"], &[], vec![me, PLAY_BURSTS.to_owned()]);
    let servers = LanguageServers::new(vec![spec], host_start(&starts));
    let file = root.join("main.fake");
    // The same text twice: the second check publishes nothing, its work's end settles it.
    for (text, errors) in [
        ("BAD", 1),
        ("BAD", 1),
        ("fine", 0),
        ("fine", 0),
        (
            "BAD
BAD", 2,
        ),
    ] {
        let started = std::time::Instant::now();
        let checked = servers.check(&root, &file, text).await.unwrap().unwrap();
        assert!(checked.complete, "{text}: {checked:?}");
        assert_eq!(checked.diagnostics.len(), errors, "{text}: {checked:?}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{text}: {:?}",
            started.elapsed()
        );
    }
}

async fn a_server_that_waits_to_be_asked_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let me = std::env::current_exe().unwrap().display().to_string();
    let spec = ServerSpec::new("puller", "fake", &["fake"], &[], vec![me, PLAY_PULL.to_owned()]);
    let servers = LanguageServers::new(vec![spec], host_start(&starts));
    let file = root.join("main.fake");
    for (text, errors) in [
        ("BAD", 1),
        ("fine", 0),
        (
            "BAD
BAD", 2,
        ),
    ] {
        let started = std::time::Instant::now();
        let checked = servers.check(&root, &file, text).await.unwrap().unwrap();
        assert!(checked.complete, "{text}: {checked:?}");
        assert_eq!(checked.diagnostics.len(), errors, "{text}: {checked:?}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "{text}: {:?}",
            started.elapsed()
        );
    }
    let mut tools = ToolRegistry::new();
    tools.register_typed(servers.tool()).unwrap();
    let ctx = ToolContext::new(&root, CancellationToken::new());
    let all = tools.call("diagnostics", json!({}), &ctx).await;
    assert!(
        all.text_content().contains("2 errors in `main.fake`"),
        "{}",
        all.text_content()
    );
}

async fn a_server_that_ends_at_once_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let me = std::env::current_exe().unwrap().display().to_string();
    let spec = ServerSpec::new("quitter", "quitter", &["quit"], &[], vec![me, QUIT.to_owned()]);
    let servers = LanguageServers::new(vec![spec], host_start(&starts));
    let why = servers
        .check(&root, &root.join("a.quit"), "")
        .await
        .unwrap()
        .unwrap_err();
    // Not only that its input closed: its own words.
    assert!(why.contains("no toolchain for this project"), "{why}");
}

async fn a_server_that_cannot_start_is_said_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let missing = ServerSpec::new(
        "ghost",
        "ghost",
        &["ghost"],
        &[],
        vec!["seshat-no-such-server".to_owned()],
    );
    let servers = LanguageServers::new(vec![missing], host_start(&starts));
    let first = servers
        .check(&root, &root.join("a.ghost"), "x")
        .await
        .unwrap()
        .unwrap_err();
    assert!(first.contains("ghost"), "{first}");
    let again = servers
        .check(&root, &root.join("b.ghost"), "x")
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(again, first);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "not started again at each edit");

    let hook = servers.after_write();
    let told = hook.written(&root, &root.join("a.ghost"), "x").await;
    assert!(told.unwrap().starts_with("No diagnostics for this file"));
    assert!(
        hook.written(&root, &root.join("a.ghost"), "x").await.is_none(),
        "said once"
    );
}

async fn the_file_tools_add_the_errors_and_the_tool_reads_them() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let servers = LanguageServers::new(vec![fake_spec()], host_start(&starts));
    let states = FileStates::default().with_after_write(servers.after_write());
    let mut tools = ToolRegistry::new();
    tools.register_typed(WriteFile::with_states(states.clone())).unwrap();
    tools.register_typed(EditFile::with_states(states)).unwrap();
    tools.register_typed(servers.tool()).unwrap();
    let ctx = ToolContext::new(&root, CancellationToken::new());

    let written = tools
        .call(
            "write_file",
            json!({"path": "src/a.fake", "content": "ok\nBAD\n"}),
            &ctx,
        )
        .await;
    let text = written.text_content();
    assert!(!written.is_error, "{text}");
    assert!(
        text.contains("fake: 1 error in `src/a.fake`.") && text.contains("- 2:1"),
        "{text}"
    );
    let edited = tools
        .call(
            "edit_file",
            json!({"path": "src/a.fake", "old_string": "BAD", "new_string": "good"}),
            &ctx,
        )
        .await;
    assert!(
        edited.text_content().contains("fake: no error in `src/a.fake`."),
        "{}",
        edited.text_content()
    );
    let plain = tools
        .call("write_file", json!({"path": "notes.txt", "content": "BAD"}), &ctx)
        .await;
    assert!(
        !plain.text_content().contains("fake"),
        "no server takes it: {}",
        plain.text_content()
    );

    std::fs::write(root.join("b.fake"), "BAD BAD\n").unwrap();
    let asked = tools.call("diagnostics", json!({"path": "b.fake"}), &ctx).await;
    assert!(
        asked.text_content().contains("fake: 1 error in `b.fake`."),
        "{}",
        asked.text_content()
    );
    let all = tools.call("diagnostics", json!({}), &ctx).await;
    let text = all.text_content();
    assert!(text.contains("`b.fake`") && text.contains("`src/a.fake`"), "{text}");
    let outside = tools.call("diagnostics", json!({"path": "../x.fake"}), &ctx).await;
    assert!(outside.is_error);
}

async fn a_patch_adds_the_errors_of_each_file_it_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let servers = LanguageServers::new(vec![fake_spec()], host_start(&starts));
    let states = FileStates::default().with_after_write(servers.after_write());
    let mut tools = ToolRegistry::new();
    tools.register_typed(ApplyPatch::with_states(states)).unwrap();
    let ctx = ToolContext::new(&root, CancellationToken::new());
    std::fs::write(root.join("good.fake"), "fine\n").unwrap();
    std::fs::write(root.join("old.fake"), "fine\n").unwrap();
    std::fs::write(root.join("gone.fake"), "BAD\n").unwrap();

    let patch = "*** Begin Patch\n\
                 *** Add File: new.fake\n\
                 +BAD\n\
                 *** Update File: good.fake\n\
                 -fine\n\
                 +still fine\n\
                 *** Update File: old.fake\n\
                 *** Move to: moved.fake\n\
                 -fine\n\
                 +BAD BAD\n\
                 *** Delete File: gone.fake\n\
                 *** End Patch\n";
    let applied = tools.call("apply_patch", json!({"patch": patch}), &ctx).await;
    let text = applied.text_content();
    assert!(!applied.is_error, "{text}");
    let new = text.find("fake: 1 error in `new.fake`.").expect(&text);
    let good = text.find("fake: no error in `good.fake`.").expect(&text);
    let moved = text.find("fake: 1 error in `moved.fake`.").expect(&text);
    assert!(new < good && good < moved, "in the patch's order: {text}");
    assert!(!text.contains("gone.fake`."), "a deleted file is not checked: {text}");

    let failed = tools
        .call(
            "apply_patch",
            json!({"patch": "*** Begin Patch\n*** Update File: missing.fake\n-x\n+BAD\n*** End Patch\n"}),
            &ctx,
        )
        .await;
    assert!(failed.is_error);
    assert!(!failed.text_content().contains("fake:"), "{}", failed.text_content());
}

/// `program --version` (or `program version`, gopls's form) answers here.
fn installed(program: &str) -> bool {
    ["--version", "version"].iter().any(|arg| {
        std::process::Command::new(program)
            .arg(arg)
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

/// `file` in a folder of the `PATH`, looked for without running it: a language server asked for its version may wait
/// for the protocol instead.
fn on_path(file: &str) -> Option<std::path::PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(file))
        .find(|candidate| candidate.is_file())
}

/// `node <typescript>/lib/tsc.js --lsp --stdio` when the global TypeScript beside npm's `tsc` is the native port
/// (no `tsserver.js`).
fn typescript_native() -> Option<Vec<String>> {
    let tsc = on_path(if cfg!(windows) { "tsc.cmd" } else { "tsc" })?;
    let package = match tsc.parent()?.join("node_modules").join("typescript") {
        beside if beside.is_dir() => beside,
        _ => std::fs::canonicalize(&tsc).ok()?.parent()?.parent()?.to_path_buf(),
    };
    let script = package.join("lib").join("tsc.js");
    if !script.is_file() || package.join("lib").join("tsserver.js").is_file() {
        return None;
    }
    let node = on_path(if cfg!(windows) { "node.exe" } else { "node" })?;
    Some(vec![
        node.display().to_string(),
        script.display().to_string(),
        "--lsp".to_owned(),
        "--stdio".to_owned(),
    ])
}

/// A real server's case: its name, its file, a text with an error, and the text fixed.
type RealCase = (&'static str, std::path::PathBuf, &'static str, &'static str);

/// The installed servers' specs and cases, each in its own small project under `root`.
fn real_cases(root: &Path) -> (Vec<ServerSpec>, Vec<RealCase>) {
    let mut specs = Vec::new();
    let mut cases: Vec<RealCase> = Vec::new();
    if installed("rust-analyzer") {
        // A toolchain the component is installed for: the project's own file decides, as in an editor.
        let channel = std::env::var("SESHAT_LSP_RUST_TOOLCHAIN").unwrap_or_else(|_| "1.97.1".to_owned());
        std::fs::create_dir_all(root.join("rs/src")).unwrap();
        std::fs::write(
            root.join("rs/rust-toolchain.toml"),
            format!("[toolchain]\nchannel = \"{channel}\"\n"),
        )
        .unwrap();
        std::fs::write(
            root.join("rs/Cargo.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        specs.push(ServerSpec::new(
            "rust-analyzer",
            "rust",
            &["rs"],
            &["Cargo.toml"],
            vec!["rust-analyzer".to_owned()],
        ));
        cases.push((
            "rust-analyzer",
            root.join("rs/src/main.rs"),
            "fn main() {\n    let x: u32 = \"text\";\n}\n",
            "fn main() {\n    let _x: u32 = 3;\n}\n",
        ));
    } else {
        println!("  (rust-analyzer not here)");
    }
    if installed("gopls") {
        std::fs::create_dir_all(root.join("go")).unwrap();
        std::fs::write(root.join("go/go.mod"), "module probe\n\ngo 1.21\n").unwrap();
        // A temporary folder that exists: a machine's Go settings may name one that does not (go then builds
        // nothing, and gopls finds no package).
        let gotmp = root.join("gotmp");
        std::fs::create_dir_all(&gotmp).unwrap();
        specs.push(
            ServerSpec::new("gopls", "go", &["go"], &["go.mod"], vec!["gopls".to_owned()])
                .env("GOTMPDIR", gotmp.display().to_string()),
        );
        cases.push((
            "gopls",
            root.join("go/main.go"),
            "package main\n\nfunc main() {\n\tundefinedName()\n}\n",
            "package main\n\nfunc main() {\n}\n",
        ));
    } else {
        println!("  (gopls not here)");
    }
    npm_cases(root, &mut specs, &mut cases);
    (specs, cases)
}

/// The servers npm installs: Pyright, and TypeScript 7's own.
fn npm_cases(root: &Path, specs: &mut Vec<ServerSpec>, cases: &mut Vec<RealCase>) {
    if let Some(program) = on_path(if cfg!(windows) {
        "pyright-langserver.cmd"
    } else {
        "pyright-langserver"
    }) {
        std::fs::create_dir_all(root.join("py")).unwrap();
        std::fs::write(root.join("py/pyproject.toml"), "[project]\nname = \"probe\"\n").unwrap();
        let mut command = if cfg!(windows) {
            let shell = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_owned());
            vec![shell, "/d".to_owned(), "/c".to_owned()]
        } else {
            Vec::new()
        };
        command.extend([program.display().to_string(), "--stdio".to_owned()]);
        specs.push(ServerSpec::new(
            "pyright",
            "python",
            &["py"],
            &["pyproject.toml"],
            command,
        ));
        cases.push((
            "pyright",
            root.join("py/main.py"),
            "count: int = \"text\"\n",
            "count: int = 3\n",
        ));
    } else {
        println!("  (pyright-langserver not here)");
    }
    // TypeScript 7 serves LSP itself and is asked for its diagnostics (14.10g8).
    if let Some(command) = typescript_native() {
        std::fs::create_dir_all(root.join("ts")).unwrap();
        std::fs::write(
            root.join("ts/tsconfig.json"),
            "{\"compilerOptions\": {\"strict\": true}}\n",
        )
        .unwrap();
        specs.push(ServerSpec::new(
            "typescript",
            "typescript",
            &["ts"],
            &["tsconfig.json"],
            command,
        ));
        cases.push((
            "typescript",
            root.join("ts/main.ts"),
            "const count: number = \"text\";\nexport {};\n",
            "const count: number = 3;\nexport { count };\n",
        ));
    } else {
        println!("  (TypeScript 7 not here)");
    }
}

async fn real_servers_find_their_errors() {
    // Not `.tmp...`: Go leaves out a folder whose name starts with a dot, and gopls then finds no package.
    let dir = tempfile::Builder::new().prefix("seshat-lsp-").tempdir().unwrap();
    let root = canonical(dir.path());
    let starts = Arc::new(AtomicUsize::new(0));
    let (specs, cases) = real_cases(&root);
    let servers = LanguageServers::new(specs, host_start(&starts));
    for (name, path, text, fixed) in cases {
        std::fs::write(&path, text).unwrap();
        // A first start loads the project (rust-analyzer: the sysroot and cargo's metadata, a minute when cold):
        // the answer says it had not settled, and asking again later gives the errors.
        let started = std::time::Instant::now();
        let mut checked = servers.check(&root, &path, text).await.unwrap().unwrap();
        while !checked.diagnostics.iter().any(|d| d.severity == "error")
            && started.elapsed() < std::time::Duration::from_secs(90)
        {
            checked = servers.check(&root, &path, text).await.unwrap().unwrap();
        }
        println!("  {name} after {:?}: {:?}", started.elapsed(), checked.diagnostics);
        println!("  {}", checked.summary(name).replace('\n', "\n  "));
        assert!(
            checked.diagnostics.iter().any(|d| d.severity == "error"),
            "{name} found the error: {checked:?}"
        );
        // Fixed, once: rust-analyzer publishes nothing for a change, only for a save (14.10g4).
        std::fs::write(&path, fixed).unwrap();
        let started = std::time::Instant::now();
        let checked = servers.check(&root, &path, fixed).await.unwrap().unwrap();
        println!(
            "  {name} fixed after {:?}: {:?}",
            started.elapsed(),
            checked.diagnostics
        );
        assert!(checked.complete, "{name} settled: {checked:?}");
        assert!(
            !checked.diagnostics.iter().any(|d| d.severity == "error"),
            "{name} saw the fix: {checked:?}"
        );
    }
}

type Test = fn() -> Pin<Box<dyn Future<Output = ()>>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some(PLAY) => return fake(false, false),
        Some(PLAY_ON_SAVE) => return fake(true, false),
        Some(PLAY_BURSTS) => return fake(true, true),
        Some(PLAY_PULL) => return fake_pull(),
        _ => {}
    }
    if args.get(1).map(String::as_str) == Some(QUIT) {
        eprintln!("no toolchain for this project");
        return ExitCode::from(3);
    }
    let tests: &[(&str, Test)] = &[
        ("a_file_is_checked_and_checked_again_after_a_change", || {
            Box::pin(a_file_is_checked_and_checked_again_after_a_change())
        }),
        ("each_extension_is_opened_with_its_language", || {
            Box::pin(each_extension_is_opened_with_its_language())
        }),
        ("a_server_that_publishes_on_save_sees_each_change", || {
            Box::pin(a_server_that_publishes_on_save_sees_each_change())
        }),
        ("a_patch_adds_the_errors_of_each_file_it_leaves", || {
            Box::pin(a_patch_adds_the_errors_of_each_file_it_leaves())
        }),
        ("a_server_that_publishes_in_bursts_is_waited_for", || {
            Box::pin(a_server_that_publishes_in_bursts_is_waited_for())
        }),
        ("a_server_that_waits_to_be_asked_is_asked", || {
            Box::pin(a_server_that_waits_to_be_asked_is_asked())
        }),
        ("a_server_that_ends_at_once_says_why", || {
            Box::pin(a_server_that_ends_at_once_says_why())
        }),
        ("a_server_that_cannot_start_is_said_once", || {
            Box::pin(a_server_that_cannot_start_is_said_once())
        }),
        ("the_file_tools_add_the_errors_and_the_tool_reads_them", || {
            Box::pin(the_file_tools_add_the_errors_and_the_tool_reads_them())
        }),
        ("real_servers_find_their_errors", || {
            Box::pin(real_servers_find_their_errors())
        }),
    ];
    let filter = args.iter().skip(1).find(|arg| !arg.starts_with('-'));
    let (mut ran, mut failed) = (0, 0);
    for (name, test) in tests {
        if filter.is_some_and(|filter| !name.contains(filter.as_str())) {
            continue;
        }
        ran += 1;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| runtime.block_on(test())));
        runtime.shutdown_timeout(std::time::Duration::from_secs(5));
        if result.is_ok() {
            println!("test {name} ... ok");
        } else {
            failed += 1;
            println!("test {name} ... FAILED");
        }
    }
    println!(
        "\ntest result: {}. {} passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out",
        if failed == 0 { "ok" } else { "FAILED" },
        ran - failed
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
