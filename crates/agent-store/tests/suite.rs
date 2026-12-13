//! One suite for every session store: the in-memory store, `SQLite` in memory, and a `SQLite` file. Each test runs the
//! store contract or agent runs on top of the store, the same way for all three.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, json};
use seshat_agent_loop::approval::{Approval, ScriptedApprover};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::session::{MemoryStore, Session, SessionId, SessionStore};
use seshat_agent_loop::{Agent, AgentBuilder, AgentEvent, INTERRUPTED, repair_transcript};
use seshat_agent_store::SqliteStore;
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{
    ContentBlock, ErrorKind, Event, ImageSource, Message, Role, StopReason, ToolResultContent, Usage,
};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};
use tempfile::TempDir;

/// A store, and the directory its file lives in (kept as long as the store is used).
type Made = (Arc<dyn SessionStore>, Option<TempDir>);

fn memory() -> Made {
    (Arc::new(MemoryStore::new()), None)
}

fn sqlite_memory() -> Made {
    (Arc::new(SqliteStore::open_in_memory().unwrap()), None)
}

fn sqlite_file() -> Made {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open(dir.path().join("sessions.db")).unwrap();
    (Arc::new(store), Some(dir))
}

/// Runs every test of the suite against the stores `make` builds.
macro_rules! suite {
    ($name:ident, $make:expr) => {
        mod $name {
            use std::sync::Arc;
            #[tokio::test]
            async fn the_store_contract() {
                let (store, _dir) = $make;
                super::the_store_contract(store).await;
            }

            #[tokio::test]
            async fn each_write_changes_only_its_part() {
                let (store, _dir) = $make;
                super::each_write_changes_only_its_part(store).await;
            }

            #[tokio::test]
            async fn writes_made_at_once_are_all_kept() {
                let (store, _dir) = $make;
                super::writes_made_at_once_are_all_kept(Arc::clone(&store), store).await;
            }

            #[tokio::test]
            async fn every_kind_of_message_comes_back_the_same() {
                let (store, _dir) = $make;
                super::every_kind_of_message_comes_back_the_same(store).await;
            }

            #[tokio::test]
            async fn a_deleted_session_id_is_never_given_again() {
                let (store, _dir) = $make;
                super::a_deleted_session_id_is_never_given_again(store).await;
            }

            #[tokio::test]
            async fn runs_build_on_each_other() {
                let (store, _dir) = $make;
                super::runs_build_on_each_other(store).await;
            }

            #[tokio::test]
            async fn a_run_cut_during_a_tool_resumes_valid() {
                let (store, _dir) = $make;
                super::a_run_cut_during_a_tool_resumes_valid(store).await;
            }

            #[tokio::test]
            async fn approvals_last_for_the_session() {
                let (store, _dir) = $make;
                super::approvals_last_for_the_session(store).await;
            }
        }
    };
}

suite!(memory_store, super::memory());
suite!(sqlite_in_memory, super::sqlite_memory());
suite!(sqlite_file, super::sqlite_file());

// ---- The store contract ----

async fn the_store_contract(store: Arc<dyn SessionStore>) {
    let mut metadata = Map::new();
    metadata.insert("title".into(), json!("first"));
    let first = store.create(metadata.clone()).await.unwrap();
    let second = store.create(Map::new()).await.unwrap();
    assert_ne!(first.id, second.id);
    assert!(first.messages.is_empty() && first.approved_tools.is_empty());
    assert_eq!(first.metadata, metadata);

    store.append(&first.id, &[Message::user("a")]).await.unwrap();
    store
        .append(&first.id, &[Message::assistant("b"), Message::user("c")])
        .await
        .unwrap();
    store.append(&first.id, &[]).await.unwrap();
    let loaded = store.load(&first.id).await.unwrap().unwrap();
    assert_eq!(
        loaded.messages,
        [Message::user("a"), Message::assistant("b"), Message::user("c")]
    );
    assert_eq!(loaded.metadata, metadata);

    let mut changed = loaded.clone();
    changed.messages.truncate(1);
    changed.approved_tools.insert("work".into());
    changed.metadata.insert("title".into(), json!("renamed"));
    // What a compaction took out is kept apart from the transcript, in order, and comes back with it.
    changed.archived = vec![Message::user("old question"), Message::assistant("old answer")];
    store.replace(&changed).await.unwrap();
    assert_eq!(store.load(&first.id).await.unwrap().unwrap(), changed);
    assert!(
        store.load(&first.id).await.unwrap().unwrap().archived.len() == 2,
        "the archive is not part of the transcript"
    );
    store.append(&first.id, &[Message::assistant("after")]).await.unwrap();
    assert_eq!(
        store.load(&first.id).await.unwrap().unwrap().messages.len(),
        2,
        "appending goes on after a replace"
    );

    let list = store.list().await.unwrap();
    let rows: Vec<_> = list
        .iter()
        .map(|summary| (summary.id.clone(), summary.message_count))
        .collect();
    assert_eq!(
        rows,
        [(first.id.clone(), 2), (second.id.clone(), 0)],
        "in creation order"
    );
    assert_eq!(list[0].metadata["title"], "renamed");

    assert!(store.delete(&second.id).await.unwrap());
    assert!(!store.delete(&second.id).await.unwrap());
    assert!(store.load(&second.id).await.unwrap().is_none());
    let missing = SessionId::new("nope");
    assert!(store.load(&missing).await.unwrap().is_none());
    assert_eq!(
        store.append(&missing, &[Message::user("x")]).await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        store
            .replace(&Session::new(missing, Map::new()))
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
}

async fn each_write_changes_only_its_part(store: Arc<dyn SessionStore>) {
    let metadata = Map::from_iter([("title".to_owned(), json!("first")), ("pinned".to_owned(), json!(true))]);
    let id = store.create(metadata).await.unwrap().id;
    store
        .append(&id, &[Message::user("about walruses"), Message::assistant("ok")])
        .await
        .unwrap();
    let mut expected = store.load(&id).await.unwrap().unwrap();

    // Metadata: the keys given are set, a null removes its key, the others stay.
    let changes = Map::from_iter([("pinned".to_owned(), json!(null)), ("project".to_owned(), json!("p1"))]);
    assert!(store.update_metadata(&id, changes).await.unwrap());
    expected.metadata.remove("pinned");
    expected.metadata.insert("project".into(), json!("p1"));
    assert_eq!(store.load(&id).await.unwrap().unwrap(), expected);

    // Approvals add up.
    for tool in ["work", "shell", "work"] {
        store.approve(&id, &BTreeSet::from([tool.to_owned()])).await.unwrap();
    }
    expected.approved_tools = BTreeSet::from(["shell".to_owned(), "work".to_owned()]);
    assert_eq!(store.load(&id).await.unwrap().unwrap(), expected);

    // The transcript and the archive, and with them what a search finds.
    expected.messages = vec![Message::user("the summary, about narwhals")];
    expected.archived = vec![Message::user("about walruses"), Message::assistant("ok")];
    store
        .rewrite_transcript(&id, &expected.messages, &expected.archived)
        .await
        .unwrap();
    assert_eq!(store.load(&id).await.unwrap().unwrap(), expected);
    for (word, archived) in [("narwhals", false), ("walruses", true)] {
        let hits = store.search(&[word.to_owned()], 10).await.unwrap();
        assert_eq!(hits.len(), 1, "{word}: {hits:?}");
        assert_eq!(hits[0].archived, archived, "{word}");
        assert_eq!(hits[0].metadata["project"], "p1", "{word}");
    }
    store.append(&id, &[Message::assistant("after")]).await.unwrap();
    assert_eq!(store.load(&id).await.unwrap().unwrap().messages.len(), 2);

    let missing = SessionId::new("nope");
    assert!(!store.update_metadata(&missing, Map::new()).await.unwrap());
    for error in [
        store.approve(&missing, &BTreeSet::new()).await.unwrap_err(),
        store.rewrite_transcript(&missing, &[], &[]).await.unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
}

/// Many writers at once, on two handles of the same sessions: nothing any of them wrote is lost.
async fn writes_made_at_once_are_all_kept(one: Arc<dyn SessionStore>, other: Arc<dyn SessionStore>) {
    const WRITERS: usize = 20;
    let id = one.create(Map::new()).await.unwrap().id;
    let mut tasks = Vec::new();
    for n in 0..WRITERS {
        let store = Arc::clone(if n % 2 == 0 { &one } else { &other });
        let id = id.clone();
        tasks.push(tokio::spawn(async move {
            let change = Map::from_iter([(format!("key {n}"), json!(n))]);
            assert!(store.update_metadata(&id, change).await.unwrap());
            store
                .append(&id, &[Message::user(format!("message {n}"))])
                .await
                .unwrap();
            store
                .approve(&id, &BTreeSet::from([format!("tool {n}")]))
                .await
                .unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    let session = one.load(&id).await.unwrap().unwrap();
    assert_eq!(session.metadata.len(), WRITERS);
    assert_eq!(session.messages.len(), WRITERS);
    assert_eq!(session.approved_tools.len(), WRITERS);
}

/// Two openings of one file, as two programs on the same data have.
#[tokio::test]
async fn two_openings_of_one_file_keep_each_others_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions.db");
    let one: Arc<dyn SessionStore> = Arc::new(SqliteStore::open(&path).unwrap());
    let other: Arc<dyn SessionStore> = Arc::new(SqliteStore::open(&path).unwrap());
    writes_made_at_once_are_all_kept(one, other).await;
}

async fn every_kind_of_message_comes_back_the_same(store: Arc<dyn SessionStore>) {
    let messages = vec![
        Message::new(
            Role::User,
            vec![
                ContentBlock::text("caf\u{e9} \u{1f600} \"quoted\" \\ back"),
                ContentBlock::Image {
                    source: ImageSource::Base64 {
                        media_type: "image/png".into(),
                        data: "AAAA".into(),
                    },
                },
            ],
        ),
        Message::new(
            Role::Assistant,
            vec![
                ContentBlock::Thinking {
                    thinking: "plan".into(),
                    provider_data: Some(json!({"signature": "sig"})),
                },
                ContentBlock::ToolUse {
                    id: "c1".into(),
                    name: "read".into(),
                    input: json!({"n": [1, 2.5, null]}),
                    provider_data: None,
                },
            ],
        ),
        Message::new(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "c1".into(),
                content: vec![ToolResultContent::Text {
                    text: "x".repeat(100_000),
                }],
                is_error: true,
            }],
        ),
    ];
    let session = store.create(Map::new()).await.unwrap();
    store.append(&session.id, &messages).await.unwrap();
    assert_eq!(store.load(&session.id).await.unwrap().unwrap().messages, messages);
}

async fn a_deleted_session_id_is_never_given_again(store: Arc<dyn SessionStore>) {
    let first = store.create(Map::new()).await.unwrap();
    let second = store.create(Map::new()).await.unwrap();
    store.delete(&second.id).await.unwrap();
    let third = store.create(Map::new()).await.unwrap();
    assert_ne!(third.id, second.id);
    assert_ne!(third.id, first.id);
}

// ---- Agent runs on the store ----

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// Counts its runs; `slow` takes a minute.
struct Counted {
    name: &'static str,
    slow: bool,
    ran: Arc<AtomicUsize>,
}

impl TypedTool for Counted {
    type Args = NoArgs;

    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &'static str {
        "Counts."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        if self.slow {
            tokio::time::sleep(Duration::from_mins(1)).await;
        }
        self.ran.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text("ran")
    }
}

fn call(id: &str, name: &str, text: &str) -> Turn {
    let content = vec![
        ContentBlock::text(text),
        ContentBlock::ToolUse {
            id: id.into(),
            name: name.into(),
            input: json!({}),
            provider_data: None,
        },
    ];
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

fn agent(
    turns: Vec<Turn>,
    configure: impl FnOnce(AgentBuilder) -> AgentBuilder,
) -> (Arc<ScriptedModel>, Agent, Arc<AtomicUsize>) {
    let model = Arc::new(ScriptedModel::new(turns));
    let ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools
        .register_typed(Counted {
            name: "work",
            slow: false,
            ran: Arc::clone(&ran),
        })
        .unwrap();
    tools
        .register_typed(Counted {
            name: "slow",
            slow: true,
            ran: Arc::clone(&ran),
        })
        .unwrap();
    let builder = Agent::builder()
        .shared_model(Arc::clone(&model) as Arc<dyn Model>)
        .tools(tools)
        .permissions(Policy::auto());
    (model, configure(builder).build().unwrap(), ran)
}

async fn transcript(store: &Arc<dyn SessionStore>, id: &SessionId) -> Vec<Message> {
    store.load(id).await.unwrap().unwrap().messages
}

fn assert_valid(messages: &[Message]) {
    assert_eq!(
        repair_transcript(messages.to_vec()),
        messages,
        "a valid transcript needs no repair"
    );
}

async fn runs_build_on_each_other(store: Arc<dyn SessionStore>) {
    let id = store.create(Map::new()).await.unwrap().id;
    let (model, agent, _) = agent(
        vec![
            call("c1", "work", "Working."),
            Turn::text("Done."),
            Turn::text("You are welcome."),
        ],
        |b| b,
    );
    agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("do it"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let first = transcript(&store, &id).await;
    assert_eq!(first.len(), 4);
    assert_valid(&first);
    agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("thanks"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(model.requests()[2].messages[..4], first[..]);
    assert_eq!(transcript(&store, &id).await.len(), 6);
}

async fn a_run_cut_during_a_tool_resumes_valid(store: Arc<dyn SessionStore>) {
    let id = store.create(Map::new()).await.unwrap().id;
    let (model, agent, _) = agent(
        vec![
            call("c1", "slow", "Let me run the slow check."),
            Turn::text("All good now."),
        ],
        |b| b,
    );
    let mut stream = agent.stream_in(
        Arc::clone(&store),
        id.clone(),
        Message::user("check it"),
        CancellationToken::new(),
    );
    while let Some(event) = stream.next().await {
        if matches!(event.unwrap(), AgentEvent::Step(Event::MessageFinished { .. })) {
            break;
        }
    }
    let _ = tokio::time::timeout(Duration::from_millis(50), stream.next()).await;
    drop(stream);
    assert_eq!(
        transcript(&store, &id).await.len(),
        2,
        "the prompt and the model's message are kept"
    );

    agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("continue"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let sent = &model.requests()[1].messages;
    assert_valid(sent);
    assert_eq!(sent[1].text(), "Let me run the slow check.");
    assert_eq!(
        sent[2]
            .tool_results()
            .map(|result| result.content.to_vec())
            .collect::<Vec<_>>(),
        [vec![ToolResultContent::Text {
            text: INTERRUPTED.into()
        }]]
    );
    let stored = transcript(&store, &id).await;
    assert_valid(&stored);
    assert_eq!(stored.last().unwrap().text(), "All good now.");
}

async fn approvals_last_for_the_session(store: Arc<dyn SessionStore>) {
    let id = store.create(Map::new()).await.unwrap().id;
    let yes = Arc::new(ScriptedApprover::new([Approval::Always]));
    let (_, first, _) = agent(vec![call("c1", "work", "one"), Turn::text("ok")], |b| {
        b.permissions(Policy::default()).shared_approver(yes)
    });
    first
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("first"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let refuser = Arc::new(ScriptedApprover::new([]));
    let (_, second, ran) = agent(vec![call("c2", "work", "two"), Turn::text("ok")], |b| {
        b.permissions(Policy::default())
            .shared_approver(Arc::clone(&refuser) as _)
    });
    second
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("second"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(refuser.requests().is_empty(), "not asked again in the same session");
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

// ---- The file store only ----

#[tokio::test]
async fn what_is_written_is_there_after_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions.db");
    let id = {
        let store: Arc<dyn SessionStore> = Arc::new(SqliteStore::open(&path).unwrap());
        let id = store.create(Map::new()).await.unwrap().id;
        let (_, agent, _) = agent(vec![call("c1", "work", "Working."), Turn::text("Done.")], |b| b);
        agent
            .run_in(
                Arc::clone(&store),
                id.clone(),
                Message::user("do it"),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        id
    };
    let reopened = SqliteStore::open(&path).unwrap();
    let session = reopened.load(&id).await.unwrap().unwrap();
    assert_eq!(session.messages.len(), 4);
    assert_eq!(session.messages[3].text(), "Done.");
    assert_valid(&session.messages);
}

#[tokio::test]
async fn a_newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions.db");
    drop(SqliteStore::open(&path).unwrap());
    // What a later release would leave in the file.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("PRAGMA user_version = 99;")
        .unwrap();
    let error = SqliteStore::open(&path).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert!(error.message().contains("schema version 99"), "{}", error.message());
}

// ---- Graph checkpoints ----

mod checkpoints {
    use std::path::Path;
    use std::sync::Arc;

    use futures_util::StreamExt;
    use serde::{Deserialize, Serialize};
    use serde_json::json;
    use seshat_agent_graph::checkpoint::{Checkpoint, CheckpointStore, MemoryCheckpoints};
    use seshat_agent_graph::{
        CancellationToken, CompiledGraph, END, GraphEvent, NodeContext, START, StateGraph, ThreadInput,
    };
    use seshat_agent_store::SqliteStore;

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Doc {
        log: Vec<String>,
        approved: bool,
    }

    fn graph() -> CompiledGraph<Doc> {
        StateGraph::new()
            .node("draft", |mut doc: Doc, _ctx| async move {
                doc.log.push("drafted".into());
                Ok(doc)
            })
            .node("approve", |mut doc: Doc, ctx: NodeContext| async move {
                let answer = ctx.interrupt(json!("publish?"))?;
                doc.approved = answer == json!("yes");
                doc.log.push("answered".into());
                Ok(doc)
            })
            .node("publish", |mut doc: Doc, _ctx| async move {
                doc.log.push("published".into());
                Ok(doc)
            })
            .edge(START, "draft")
            .edge("draft", "approve")
            .edge("approve", "publish")
            .edge("publish", END)
            .compile()
            .unwrap()
    }

    async fn contract(store: Arc<dyn CheckpointStore>) {
        assert!(store.load("t").await.unwrap().is_none());
        let first = Checkpoint::new(json!({"n": 1}), "a", 1, vec!["start".into()]);
        store.save("t", &first).await.unwrap();
        assert_eq!(store.load("t").await.unwrap(), Some(first));
        let second = Checkpoint::new(json!({"n": 2}), END, 2, vec!["start".into(), "a".into()]);
        store.save("t", &second).await.unwrap();
        assert_eq!(
            store.load("t").await.unwrap(),
            Some(second),
            "the latest replaces the one before"
        );
        assert!(store.load("other").await.unwrap().is_none());
        assert!(store.delete("t").await.unwrap());
        assert!(!store.delete("t").await.unwrap());
    }

    #[tokio::test]
    async fn the_checkpoint_store_contract() {
        contract(Arc::new(MemoryCheckpoints::new())).await;
        contract(Arc::new(SqliteStore::open_in_memory().unwrap())).await;
        let dir = tempfile::tempdir().unwrap();
        contract(Arc::new(SqliteStore::open(dir.path().join("graph.db")).unwrap())).await;
    }

    fn reopen(path: &Path) -> Arc<dyn CheckpointStore> {
        Arc::new(SqliteStore::open(path).unwrap())
    }

    #[tokio::test]
    async fn an_interrupt_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph.db");
        {
            let outcome = graph()
                .invoke_thread(
                    reopen(&path),
                    "doc-1",
                    ThreadInput::Start(Doc::default()),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(
                outcome.interrupt.map(|interrupt| (interrupt.node, interrupt.payload)),
                Some(("approve".into(), json!("publish?")))
            );
        }
        // A new process: a new store on the same file, a new graph value.
        let done = graph()
            .invoke_thread(
                reopen(&path),
                "doc-1",
                ThreadInput::Resume(json!("yes")),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            done.state,
            Doc {
                log: vec!["drafted".into(), "answered".into(), "published".into()],
                approved: true
            }
        );
        assert_eq!(done.steps, 3);
    }

    #[tokio::test]
    async fn a_crash_between_steps_resumes_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph.db");
        {
            let mut stream = graph().stream_thread(
                reopen(&path),
                "doc-2",
                ThreadInput::Start(Doc::default()),
                CancellationToken::new(),
            );
            while let Some(event) = stream.next().await {
                if matches!(event.unwrap(), GraphEvent::NodeFinished { ref node, .. } if node == "draft") {
                    break;
                }
            }
        }
        let saved = reopen(&path).load("doc-2").await.unwrap().unwrap();
        assert_eq!((saved.next.as_str(), saved.step), ("approve", 1));
        let outcome = graph()
            .invoke_thread(reopen(&path), "doc-2", ThreadInput::Continue, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            outcome.interrupt.map(|interrupt| interrupt.node),
            Some("approve".into()),
            "it goes on to the interrupt"
        );
        assert_eq!(outcome.state.log, ["drafted"], "draft did not run again");
    }
}

mod settings {
    //! The settings row: one JSON value, written once and replaced in place.

    use seshat_agent_store::SqliteStore;

    #[tokio::test]
    async fn the_settings_row_is_read_written_and_replaced() {
        let store = SqliteStore::open_in_memory().unwrap();
        assert_eq!(store.settings_json().await.unwrap(), None, "no settings yet");
        store
            .save_settings_json("{\"provider\":\"openai\"}".to_owned())
            .await
            .unwrap();
        assert_eq!(
            store.settings_json().await.unwrap().as_deref(),
            Some("{\"provider\":\"openai\"}")
        );
        store
            .save_settings_json("{\"provider\":\"scripted\"}".to_owned())
            .await
            .unwrap();
        assert_eq!(
            store.settings_json().await.unwrap().as_deref(),
            Some("{\"provider\":\"scripted\"}"),
            "one row, replaced"
        );
    }
}
