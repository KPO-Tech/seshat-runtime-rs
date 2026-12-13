//! The command line on the host (step 14.7f): a run and a chat are turns of `seshat-host`, and the flags and the
//! configuration file become its settings. Scripted models, real folders, real `SQLite` conversations.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
use seshat_agent_loop::session::SessionStore;
use seshat_agent_store::SqliteStore;
use seshat_cli::{Answers, Command, Config, Exit, Interrupt, Options, Sink, chat_hosted, parse, run_hosted};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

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

/// Options for `words` (a run of the last one as the prompt), working in `dir` and keeping everything under `home`.
fn options(home: &Path, dir: &Path, words: &[&str]) -> Options {
    let mut args = vec!["--dir".to_owned(), dir.to_str().unwrap().to_owned()];
    args.extend(words.iter().map(|w| (*w).to_owned()));
    let command = parse(&args, |name| (name == "SESHAT_PROVIDER").then(|| "scripted".to_owned())).unwrap();
    let mut options = match command {
        Command::Run(options) | Command::Chat(options) => options,
        other => panic!("not a run or a chat: {other:?}"),
    };
    options.sessions_file = home.join(".seshat-rs").join("sessions.db");
    options
}

struct Ran {
    exit: Exit,
    out: String,
    err: String,
}

async fn run_with(options: &Options, model: Arc<dyn Model>, answers: Answers) -> Ran {
    let (out, err) = (Buffer::default(), Buffer::default());
    let exit = run_hosted(
        options,
        model,
        answers,
        Arc::new(Mutex::new(out.clone())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        CancellationToken::new(),
    )
    .await;
    Ran {
        exit,
        out: out.text(),
        err: err.text(),
    }
}

fn scripted(turns: Vec<Turn>) -> Arc<ScriptedModel> {
    Arc::new(ScriptedModel::new(turns))
}

#[tokio::test]
async fn a_run_prints_the_answer_and_a_closing_line() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let options = options(home.path(), dir.path(), &["say hello"]);
    let ran = run_with(&options, scripted(vec![Turn::text("Hello there.")]), Answers::Nobody).await;
    assert_eq!(ran.exit, Exit::Finished);
    assert_eq!(ran.out, "Hello there.\n");
    assert!(ran.err.contains("[Finished after 1 model calls"), "{}", ran.err);
    assert!(
        !home.path().join(".seshat-rs").exists(),
        "a run keeps no conversation and leaves nothing in the home folder"
    );
}

#[tokio::test]
async fn changes_wait_for_the_person_and_are_refused_when_no_one_is_there() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let write = || Turn::tool_call("c1", "write_file", json!({"path": "out.txt", "content": "hi\n"}));

    let options = options(home.path(), dir.path(), &["write it"]);
    let refused = run_with(
        &options,
        scripted(vec![write(), Turn::text("I could not.")]),
        Answers::Nobody,
    )
    .await;
    assert_eq!(refused.exit, Exit::Finished);
    assert!(!dir.path().join("out.txt").exists());
    assert!(refused.err.contains("no one is there to approve"), "{}", refused.err);

    let asked = run_with(
        &options,
        scripted(vec![write(), Turn::text("Done.")]),
        Answers::Ask(Box::new(Cursor::new("o\n".to_owned()))),
    )
    .await;
    assert_eq!(asked.exit, Exit::Finished);
    assert_eq!(std::fs::read_to_string(dir.path().join("out.txt")).unwrap(), "hi\n");
    assert!(
        asked.err.contains("?? write_file"),
        "the question is on stderr: {}",
        asked.err
    );

    std::fs::remove_file(dir.path().join("out.txt")).unwrap();
    let auto = options_auto(home.path(), dir.path());
    let ran = run_with(&auto, scripted(vec![write(), Turn::text("Done.")]), Answers::Nobody).await;
    assert_eq!(ran.exit, Exit::Finished);
    assert!(
        dir.path().join("out.txt").exists(),
        "--auto runs changes without asking"
    );
}

fn options_auto(home: &Path, dir: &Path) -> Options {
    options(home, dir, &["--auto", "write it"])
}

#[tokio::test]
async fn the_permission_rules_of_the_file_are_the_turns_policy() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut options = options(home.path(), dir.path(), &["write it"]);
    options.config = Config::parse("[permissions]\nmode = \"auto\"\ndeny = [\"write_file\"]\n").unwrap();
    let ran = run_with(
        &options,
        scripted(vec![
            Turn::tool_call("c1", "write_file", json!({"path": "out.txt", "content": "x"})),
            Turn::text("Refused."),
        ]),
        Answers::Nobody,
    )
    .await;
    assert_eq!(ran.exit, Exit::Finished);
    assert!(!dir.path().join("out.txt").exists());
    assert!(ran.err.contains("<- write_file denied"), "{}", ran.err);
}

#[tokio::test]
async fn the_skills_folders_of_the_file_reach_the_system_prompt() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let skills = home.path().join("skills");
    std::fs::create_dir_all(skills.join("pdf-notes")).unwrap();
    std::fs::write(
        skills.join("pdf-notes").join("SKILL.md"),
        "---\nname: pdf-notes\ndescription: Turns a PDF into study notes.\n---\nRead it.\n",
    )
    .unwrap();
    let mut options = options(home.path(), dir.path(), &["hello"]);
    options.config = Config::parse(&format!("[skills]\nfolders = [{:?}]\n", skills.to_str().unwrap())).unwrap();
    let model = scripted(vec![Turn::text("Hi.")]);
    let ran = run_with(&options, Arc::clone(&model) as _, Answers::Nobody).await;
    assert_eq!(ran.exit, Exit::Finished);
    let system = model.requests()[0].system.clone().unwrap();
    assert!(
        system.contains("pdf-notes") && system.contains("study notes"),
        "{system}"
    );
    assert!(
        model.requests()[0].tools.iter().any(|t| t.name == "skill"),
        "the skill tool is offered"
    );
}

/// Set in the environment of the server below: this binary then runs as it, and writes this file a moment after its
/// input is closed.
const SAVES: &str = "SESHAT_FAKE_MCP_SAVES";

/// An MCP server over stdio, when this binary runs as one; a no-op test otherwise.
#[test]
fn fake_stdio_server() {
    let Some(mark) = std::env::var_os(SAVES) else { return };
    let mut out = std::io::stdout();
    // The test harness has written a line with no end: this ends it, so the first answer stands alone.
    writeln!(out).unwrap();
    for line in std::io::BufRead::lines(std::io::stdin().lock()) {
        let message: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = message.get("id") else { continue };
        let result = match message["method"].as_str() {
            Some("initialize") => json!({
                "protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "child", "version": "1"}
            }),
            Some("tools/list") => json!({"tools": []}),
            _ => continue,
        };
        writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result})).unwrap();
        out.flush().unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    std::fs::write(mark, "saved").unwrap();
    std::process::exit(0);
}

/// 23.8i: a run and a chat wait for their MCP servers to end by themselves.
#[tokio::test]
async fn a_run_and_a_chat_end_their_servers_before_they_return() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    for (word, mark) in [("hello", "run"), ("chat", "chat")] {
        let mark = home.path().join(mark);
        let mut options = options(home.path(), dir.path(), &[word]);
        options.config = Config::parse(&format!(
            "[[mcp]]\nname = \"saving\"\ncommand = {:?}\nargs = [\"fake_stdio_server\", \"--exact\", \"--nocapture\", \
             \"--test-threads=1\"]\nenv = {{ {SAVES} = {:?} }}\n",
            std::env::current_exe().unwrap().to_str().unwrap(),
            mark.to_str().unwrap()
        ))
        .unwrap();
        let model = scripted(vec![Turn::text("Hi.")]);
        let err = Buffer::default();
        let exit = if word == "chat" {
            let store = Arc::new(SqliteStore::open_in(&options));
            chat_hosted(
                &options,
                model,
                Box::new(Cursor::new("/exit\n".to_owned())),
                false,
                store as Arc<dyn SessionStore>,
                None,
                Arc::new(Mutex::new(Buffer::default())) as Sink,
                Arc::new(Mutex::new(err.clone())) as Sink,
                Interrupt::new(),
            )
            .await
        } else {
            run_with(&options, model, Answers::Nobody).await.exit
        };
        assert_eq!(exit, Exit::Finished, "{word}: {}", err.text());
        let saved = std::fs::read_to_string(&mark);
        assert_eq!(saved.ok().as_deref(), Some("saved"), "{word}: {}", err.text());
    }
}

#[tokio::test]
async fn a_chat_keeps_its_conversation_and_is_resumed_where_it_stopped() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let chat_options = options(home.path(), dir.path(), &["chat"]);
    let store = Arc::new(SqliteStore::open_in(&chat_options));

    let first = scripted(vec![Turn::text("Nice to meet you."), Turn::text("Anna, you said.")]);
    let (out, err) = (Buffer::default(), Buffer::default());
    let exit = chat_hosted(
        &chat_options,
        Arc::clone(&first) as _,
        Box::new(Cursor::new("My name is Anna\nWhat is my name?\n/exit\n".to_owned())),
        false,
        Arc::clone(&store) as Arc<dyn SessionStore>,
        None,
        Arc::new(Mutex::new(out.clone())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        Interrupt::new(),
    )
    .await;
    assert_eq!(exit, Exit::Finished);
    assert!(
        !home.path().join(".seshat-rs").join("secrets.json").exists(),
        "keys from the environment live in memory for the run, never on disk"
    );
    assert!(out.text().contains("Nice to meet you.") && out.text().contains("Anna, you said."));
    assert!(err.text().contains("Conversation session-"), "{}", err.text());
    let second_request = &first.requests()[1];
    assert_eq!(second_request.messages.len(), 3, "the second line sees the first turn");

    // A new process: the same file, `--resume last`.
    let resumed_options = options(home.path(), dir.path(), &["--resume", "last", "chat"]);
    let second = scripted(vec![Turn::text("Still Anna.")]);
    let exit = chat_hosted(
        &resumed_options,
        Arc::clone(&second) as _,
        Box::new(Cursor::new("And now?\n".to_owned())),
        false,
        Arc::clone(&store) as Arc<dyn SessionStore>,
        None,
        Arc::new(Mutex::new(Buffer::default())) as Sink,
        Arc::new(Mutex::new(Buffer::default())) as Sink,
        Interrupt::new(),
    )
    .await;
    assert_eq!(exit, Exit::Finished);
    assert_eq!(
        second.requests()[0].messages.len(),
        5,
        "both earlier turns, then the new line"
    );
    assert_eq!(store.list().await.unwrap().len(), 1, "one conversation, not two");

    let missing = options(home.path(), dir.path(), &["--resume", "session-999", "chat"]);
    let err = Buffer::default();
    let exit = chat_hosted(
        &missing,
        scripted(vec![]) as _,
        Box::new(Cursor::new(String::new())),
        false,
        store as Arc<dyn SessionStore>,
        None,
        Arc::new(Mutex::new(Buffer::default())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        Interrupt::new(),
    )
    .await;
    assert_eq!(exit, Exit::Failed);
    assert!(
        err.text().contains("there is no conversation `session-999`"),
        "{}",
        err.text()
    );
}

/// The conversations file of `options`, opened (its folder made).
trait OpenIn {
    fn open_in(options: &Options) -> SqliteStore;
}

impl OpenIn for SqliteStore {
    fn open_in(options: &Options) -> SqliteStore {
        std::fs::create_dir_all(options.sessions_file.parent().unwrap()).unwrap();
        SqliteStore::open(&options.sessions_file).unwrap()
    }
}
