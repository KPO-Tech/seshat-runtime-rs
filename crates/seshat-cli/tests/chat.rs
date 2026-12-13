//! `seshat-rs chat`: turns that build on each other, a conversation that survives a restart, a long one within its
//! budget, Ctrl-C stopping one answer, approvals read from the same input.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream;
use serde_json::json;
use seshat_agent_loop::context::estimate_request;
use seshat_agent_loop::session::{MemoryStore, SessionStore};
use seshat_agent_store::SqliteStore;
use seshat_cli::{Command, Exit, Interrupt, Options, Prepared, Sink, chat, parse, tools};
use seshat_core_types::{Event, Message, StopReason, Usage};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn};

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

fn chat_options(dir: &std::path::Path, extra: &[&str]) -> Options {
    let mut words = vec!["--dir", dir.to_str().unwrap()];
    words.extend_from_slice(extra);
    words.push("chat");
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    match parse(&words, |name| {
        (name == "SESHAT_PROVIDER").then(|| "scripted".to_owned())
    })
    .unwrap()
    {
        Command::Chat(options) => options,
        other => panic!("not a chat: {other:?}"),
    }
}

struct Chatted {
    exit: Exit,
    out: String,
    err: String,
}

async fn chat_with(
    options: &Options,
    model: Arc<dyn Model>,
    lines: &str,
    ask: bool,
    store: Arc<dyn SessionStore>,
    interrupt: Interrupt,
) -> Chatted {
    let (out, err) = (Buffer::default(), Buffer::default());
    let exit = chat(
        options,
        model,
        Prepared::new(tools().unwrap()),
        Box::new(Cursor::new(lines.to_owned())),
        ask,
        store,
        Arc::new(Mutex::new(out.clone())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        interrupt,
    )
    .await;
    Chatted {
        exit,
        out: out.text(),
        err: err.text(),
    }
}

#[test]
fn chat_and_resume_are_read() {
    let words = |list: &[&str]| -> Vec<String> { list.iter().map(|word| (*word).to_owned()).collect() };
    let env = |name: &str| (name == "SESHAT_PROVIDER").then(|| "scripted".to_owned());
    let Ok(Command::Chat(options)) = parse(&words(&["--resume", "last", "--context", "5000", "chat"]), env) else {
        panic!("not a chat")
    };
    assert_eq!((options.resume.as_deref(), options.context), (Some("last"), 5000));
    assert!(options.sessions_file.ends_with(".seshat-rs/sessions.db"));
    assert_eq!(
        parse(&words(&["--resume", "s1", "hello"]), env).unwrap_err(),
        "`--resume` goes with `chat`"
    );
    let Ok(Command::Run(run)) = parse(&words(&["--", "code", "this"]), env) else {
        panic!("after `--`, words are a prompt")
    };
    assert_eq!(run.prompt, "code this");
    // `tui` opens the terminal client, with no words of its own.
    let Ok(Command::Tui(tui)) = parse(&words(&["tui"]), env) else {
        panic!("not the terminal client")
    };
    assert!(tui.prompt.is_empty());
    assert!(
        parse(&words(&["--context", "10", "chat"]), env)
            .unwrap_err()
            .contains("at least 1000")
    );
    assert!(
        matches!(parse(&words(&["--", "chat"]), env), Ok(Command::Run(_))),
        "after `--`, a prompt"
    );
}

#[tokio::test]
async fn each_line_is_a_turn_that_sees_the_ones_before() {
    let dir = tempfile::tempdir().unwrap();
    let model = Arc::new(ScriptedModel::new([
        Turn::text("First answer."),
        Turn::text("Second answer."),
    ]));
    let store = Arc::new(MemoryStore::new());
    let chatted = chat_with(
        &chat_options(dir.path(), &[]),
        Arc::clone(&model) as Arc<dyn Model>,
        "first question\n\n   \nsecond question\n/exit\nnever read\n",
        false,
        Arc::clone(&store) as Arc<dyn SessionStore>,
        Interrupt::new(),
    )
    .await;
    assert_eq!(chatted.exit, Exit::Finished);
    assert_eq!(chatted.out, "First answer.\nSecond answer.\n");
    assert!(
        chatted.err.starts_with("Conversation session-1 (resume it with"),
        "{}",
        chatted.err
    );
    let second = &model.requests()[1].messages;
    let texts: Vec<String> = second.iter().map(Message::text).collect();
    assert_eq!(
        texts,
        ["first question", "First answer.", "second question"],
        "empty lines skipped"
    );
    let summaries = store.list().await.unwrap();
    assert_eq!((summaries.len(), summaries[0].message_count), (1, 4));
    assert_eq!(summaries[0].metadata["provider"], "scripted");
}

#[tokio::test]
async fn a_conversation_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sessions.db");
    let first = Arc::new(ScriptedModel::new([Turn::text("Noted: blue.")]));
    chat_with(
        &chat_options(dir.path(), &[]),
        first,
        "my colour is blue\n",
        false,
        Arc::new(SqliteStore::open(&file).unwrap()),
        Interrupt::new(),
    )
    .await;

    // A new process: a new store on the same file, the conversation resumed by id, then by `last`.
    for resume in ["session-1", "last"] {
        let again = Arc::new(ScriptedModel::new([Turn::text("Blue.")]));
        let chatted = chat_with(
            &chat_options(dir.path(), &["--resume", resume]),
            Arc::clone(&again) as Arc<dyn Model>,
            "what is my colour?\n",
            false,
            Arc::new(SqliteStore::open(&file).unwrap()),
            Interrupt::new(),
        )
        .await;
        assert_eq!(chatted.out, "Blue.\n");
        let texts: Vec<String> = again.requests()[0].messages.iter().map(Message::text).collect();
        assert_eq!(
            texts[..2],
            ["my colour is blue".to_owned(), "Noted: blue.".to_owned()],
            "the earlier turn"
        );
    }
    // A second conversation: `last` is now that one, not the first.
    chat_with(
        &chat_options(dir.path(), &[]),
        Arc::new(ScriptedModel::new([Turn::text("Noted: tea.")])),
        "I drink tea\n",
        false,
        Arc::new(SqliteStore::open(&file).unwrap()),
        Interrupt::new(),
    )
    .await;
    let latest = Arc::new(ScriptedModel::new([Turn::text("Tea.")]));
    chat_with(
        &chat_options(dir.path(), &["--resume", "last"]),
        Arc::clone(&latest) as Arc<dyn Model>,
        "what do I drink?\n",
        false,
        Arc::new(SqliteStore::open(&file).unwrap()),
        Interrupt::new(),
    )
    .await;
    assert_eq!(
        latest.requests()[0].messages[0].text(),
        "I drink tea",
        "the latest conversation"
    );
    let unknown = chat_with(
        &chat_options(dir.path(), &["--resume", "session-9"]),
        Arc::new(ScriptedModel::new([])),
        "",
        false,
        Arc::new(SqliteStore::open(&file).unwrap()),
        Interrupt::new(),
    )
    .await;
    assert_eq!(unknown.exit, Exit::Failed);
    assert!(unknown.err.contains("there is no conversation `session-9`"));
}

/// Answers every request with the same long text, and remembers how big each request was.
#[derive(Default)]
struct Wordy {
    sizes: Mutex<Vec<u64>>,
}

impl Model for Wordy {
    fn stream(&self, request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        self.sizes.lock().unwrap().push(estimate_request(request));
        let message = Message::assistant("words ".repeat(150));
        Box::pin(stream::iter([Ok(Event::MessageFinished {
            message,
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        })]))
    }
}

#[tokio::test]
async fn a_long_conversation_stays_within_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let model = Arc::new(Wordy::default());
    let mut lines = String::new();
    for n in 0..30 {
        // Writing to a `String` cannot fail.
        let _ = writeln!(lines, "question number {n} {}", "detail ".repeat(40));
    }
    let chatted = chat_with(
        // About 3 700 tokens go to the instructions and the tools (shells, files, documents, calculation, web, jobs) before any message, and
        // the last 6 messages are always kept: the budget leaves room for them, and 30 questions still overflow it.
        &chat_options(dir.path(), &["--context", "6500"]),
        Arc::clone(&model) as Arc<dyn Model>,
        &lines,
        false,
        Arc::new(MemoryStore::new()),
        Interrupt::new(),
    )
    .await;
    assert_eq!(chatted.exit, Exit::Finished);
    let sizes = model.sizes.lock().unwrap().clone();
    assert!(sizes.len() > 30, "summaries were asked for too: {}", sizes.len());
    let largest = sizes.iter().max().copied().unwrap();
    assert!(largest <= 6500, "every request within the budget: {sizes:?}");
}

#[tokio::test]
async fn ctrl_c_stops_one_answer_and_the_chat_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let slow = Turn::new()
        .delay(Duration::from_secs(30))
        .event(Event::MessageFinished {
            message: Message::assistant("too late"),
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        });
    let model = Arc::new(ScriptedModel::new([slow, Turn::text("Next one.")]));
    let interrupt = Interrupt::new();
    let firing = interrupt.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        firing.fire();
    });
    let chatted = chat_with(
        &chat_options(dir.path(), &[]),
        model,
        "slow one\nnext\n",
        false,
        Arc::new(MemoryStore::new()),
        interrupt,
    )
    .await;
    assert_eq!(chatted.exit, Exit::Finished);
    assert!(chatted.err.contains("[Cancelled after"), "{}", chatted.err);
    assert!(chatted.out.ends_with("Next one.\n"), "{}", chatted.out);
}

#[tokio::test]
async fn a_question_during_a_turn_reads_the_next_line() {
    let dir = tempfile::tempdir().unwrap();
    let model = Arc::new(ScriptedModel::new([
        Turn::tool_call("c1", "write_file", json!({"path": "note.txt", "content": "hi"})),
        Turn::text("Written."),
    ]));
    let chatted = chat_with(
        &chat_options(dir.path(), &[]),
        model,
        "write a note\no\n/exit\n",
        true,
        Arc::new(MemoryStore::new()),
        Interrupt::new(),
    )
    .await;
    assert!(chatted.err.contains("?? write_file"), "{}", chatted.err);
    assert_eq!(std::fs::read_to_string(dir.path().join("note.txt")).unwrap(), "hi");
    assert_eq!(chatted.out, "Written.\n");
}

/// A chat with memory: `prepared` carries the store.
async fn chat_remembering(options: &Options, model: Arc<dyn Model>, memory: &Arc<SqliteStore>, lines: &str) -> Chatted {
    let mut prepared = Prepared::new(tools().unwrap());
    prepared.memory = Some(seshat_cli::Memory {
        store: Arc::clone(memory) as Arc<dyn seshat_agent_memory::Memories>,
        user: "anne".to_owned(),
        max_chars: 0,
    });
    let (out, err) = (Buffer::default(), Buffer::default());
    let exit = chat(
        options,
        model,
        prepared,
        Box::new(Cursor::new(lines.to_owned())),
        false,
        Arc::clone(memory) as Arc<dyn SessionStore>,
        Arc::new(Mutex::new(out.clone())) as Sink,
        Arc::new(Mutex::new(err.clone())) as Sink,
        Interrupt::new(),
    )
    .await;
    Chatted {
        exit,
        out: out.text(),
        err: err.text(),
    }
}

#[tokio::test]
async fn memory_keeps_what_a_chat_taught_and_recalls_it_in_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("sessions.db")).unwrap());
    let options = chat_options(dir.path(), &[]);
    let first = Arc::new(ScriptedModel::new([
        Turn::text("Noted."),
        Turn::text("Sure."),
        Turn::text("Done."),
        // The extraction, once the chat ends.
        Turn::text(
            r#"{"memories":[{"content":"Anne writes Rust with edition 2024","kind":"preference","origin":"stated","action":"new"}]}"#,
        ),
    ]));
    let chatted = chat_remembering(
        &options,
        Arc::clone(&first) as Arc<dyn Model>,
        &store,
        "I always use edition 2024\nformat with rustfmt\nthanks\n",
    )
    .await;
    assert_eq!(chatted.exit, Exit::Finished);
    assert!(
        chatted
            .err
            .contains("[memory: kept Anne writes Rust with edition 2024]"),
        "{}",
        chatted.err
    );
    assert_eq!(first.remaining(), 0, "the extraction was asked");
    let anne = [seshat_agent_memory::Scope::User("anne".into())];
    let kept = seshat_agent_memory::Memories::list(store.as_ref(), &anne, &seshat_agent_memory::Filter::default())
        .await
        .unwrap();
    assert_eq!(kept.len(), 1);

    // The next chat starts with it in its instructions.
    let second = Arc::new(ScriptedModel::new([Turn::text("Edition 2024.")]));
    let next = chat_remembering(
        &options,
        Arc::clone(&second) as Arc<dyn Model>,
        &store,
        "which edition do I use?\n",
    )
    .await;
    assert_eq!(next.out, "Edition 2024.\n");
    let system = second.requests()[0].system.clone().unwrap_or_default();
    assert!(system.contains("- Anne writes Rust with edition 2024"), "{system}");

    // One turn is too short to learn from: nothing more is asked of the model.
    assert_eq!(second.remaining(), 0);
}

#[tokio::test]
async fn without_memory_nothing_is_recalled_or_asked() {
    let dir = tempfile::tempdir().unwrap();
    let model = Arc::new(ScriptedModel::new([Turn::text("a"), Turn::text("b"), Turn::text("c")]));
    let chatted = chat_with(
        &chat_options(dir.path(), &[]),
        Arc::clone(&model) as Arc<dyn Model>,
        "one\ntwo\nthree\n",
        false,
        Arc::new(MemoryStore::new()),
        Interrupt::new(),
    )
    .await;
    assert_eq!(chatted.exit, Exit::Finished);
    assert!(!chatted.err.contains("[memory"), "{}", chatted.err);
    assert_eq!(model.remaining(), 0, "no extraction asked");
}
