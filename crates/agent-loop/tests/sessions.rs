//! Sessions: the in-memory store, runs that write as they go, and resuming after an interrupted turn.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use seshat_agent_loop::approval::{Approval, ApprovalFuture, ApprovalRequest, Approver, ScriptedApprover};
use seshat_agent_loop::hooks::{Hook, HookFuture, TurnStart};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::session::{MemoryStore, Session, SessionId, SessionStore, StoreFuture};
use seshat_agent_loop::{Agent, AgentEvent, INTERRUPTED, Stop, repair_transcript};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A tool that counts its runs and can take a minute.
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

struct Setup {
    model: Arc<ScriptedModel>,
    agent: Agent,
    ran: Arc<AtomicUsize>,
}

fn setup(
    turns: Vec<Turn>,
    configure: impl FnOnce(seshat_agent_loop::AgentBuilder) -> seshat_agent_loop::AgentBuilder,
) -> Setup {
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
    Setup {
        model,
        agent: configure(builder).build().unwrap(),
        ran,
    }
}

async fn new_session(store: &Arc<dyn SessionStore>) -> SessionId {
    store.create(Map::new()).await.unwrap().id
}

async fn transcript(store: &Arc<dyn SessionStore>, id: &SessionId) -> Vec<Message> {
    store.load(id).await.unwrap().unwrap().messages
}

/// Every call has exactly one result in the next message, and no result answers nothing.
fn assert_valid(messages: &[Message]) {
    assert_eq!(
        repair_transcript(messages.to_vec()),
        messages,
        "repairing a valid transcript changes nothing"
    );
}

fn result_texts(message: &Message) -> Vec<String> {
    message
        .tool_results()
        .flat_map(|result| result.content.iter())
        .filter_map(|part| match part {
            ToolResultContent::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

// ---- The memory store ----

#[tokio::test]
async fn the_memory_store_keeps_sessions() {
    let store = MemoryStore::new();
    let mut metadata = Map::new();
    metadata.insert("title".into(), json!("first"));
    let first = store.create(metadata.clone()).await.unwrap();
    let second = store.create(Map::new()).await.unwrap();
    assert_ne!(first.id, second.id);
    assert!(first.messages.is_empty());

    store.append(&first.id, &[Message::user("a")]).await.unwrap();
    store
        .append(&first.id, &[Message::assistant("b"), Message::user("c")])
        .await
        .unwrap();
    let loaded = store.load(&first.id).await.unwrap().unwrap();
    assert_eq!(
        loaded.messages,
        [Message::user("a"), Message::assistant("b"), Message::user("c")]
    );
    assert_eq!(loaded.metadata, metadata);

    let mut changed = loaded.clone();
    changed.messages.truncate(1);
    changed.approved_tools.insert("work".into());
    store.replace(&changed).await.unwrap();
    assert_eq!(store.load(&first.id).await.unwrap().unwrap(), changed);

    let list = store.list().await.unwrap();
    assert_eq!(
        list.iter()
            .map(|summary| (summary.id.clone(), summary.message_count))
            .collect::<Vec<_>>(),
        [(first.id.clone(), 1), (second.id.clone(), 0)]
    );

    assert!(store.delete(&second.id).await.unwrap());
    assert!(!store.delete(&second.id).await.unwrap());
    let missing = SessionId::new("nope");
    assert!(store.load(&missing).await.unwrap().is_none());
    assert_eq!(
        store.append(&missing, &[]).await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let ghost = Session::new(missing, Map::new());
    assert_eq!(store.replace(&ghost).await.unwrap_err().kind(), ErrorKind::InvalidInput);
}

// ---- Runs in a session ----

#[tokio::test]
async fn runs_in_a_session_build_on_each_other() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = new_session(&store).await;
    let s = setup(
        vec![
            call("c1", "work", "Working."),
            Turn::text("Done."),
            Turn::text("You are welcome."),
        ],
        |b| b,
    );
    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("do it"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let after_first = transcript(&store, &id).await;
    assert_eq!(after_first.len(), 4, "prompt, call, result, answer");
    assert_valid(&after_first);

    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("thanks"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let sent = &s.model.requests()[2].messages;
    assert_eq!(
        sent[..4],
        after_first[..],
        "the second run starts from the first one's transcript"
    );
    assert_eq!(transcript(&store, &id).await.len(), 6);
}

#[tokio::test]
async fn a_run_cut_during_a_tool_keeps_its_work_and_the_resume_is_valid() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = new_session(&store).await;
    let s = setup(
        vec![
            call("c1", "slow", "Let me run the slow check."),
            Turn::text("All good now."),
        ],
        |b| b,
    );

    // The process "dies" while the slow tool runs: the stream is dropped mid-call.
    let mut stream = s.agent.stream_in(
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

    let cut = transcript(&store, &id).await;
    assert_eq!(
        cut.len(),
        2,
        "the prompt and the model's message were written; the result never came"
    );
    assert_eq!(cut[1].text(), "Let me run the slow check.");

    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("continue"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let sent = &s.model.requests()[1].messages;
    assert_valid(sent);
    assert_eq!(sent[1].text(), "Let me run the slow check.", "the model's work is kept");
    assert_eq!(result_texts(&sent[2]), [INTERRUPTED]);
    // The repaired result answers the call right after it; the new prompt follows as its own message.
    assert_eq!(sent[3], Message::user("continue"));
    let stored = transcript(&store, &id).await;
    assert_valid(&stored);
    assert_eq!(stored.last().unwrap().text(), "All good now.");
}

#[tokio::test]
async fn a_cancelled_run_is_stored_whole_and_valid() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = new_session(&store).await;
    let s = setup(vec![call("c1", "slow", "Checking."), Turn::text("Back.")], |b| b);
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            cancel.cancel();
        }
    });
    let outcome = s
        .agent
        .run_in(Arc::clone(&store), id.clone(), Message::user("check"), cancel)
        .await
        .unwrap();
    assert_eq!(outcome.stop, Stop::Cancelled);
    let stored = transcript(&store, &id).await;
    assert_valid(&stored);
    assert_eq!(stored.len(), 3);
    assert_eq!(result_texts(&stored[2]), [seshat_agent_loop::CANCELLED_WHILE_RUNNING]);

    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("go on"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_valid(&transcript(&store, &id).await);
}

#[tokio::test]
async fn always_approvals_last_for_the_session() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = new_session(&store).await;
    let first_approver = Arc::new(ScriptedApprover::new([Approval::Always]));
    let s = setup(vec![call("c1", "work", "one"), Turn::text("ok")], |b| {
        b.permissions(Policy::default())
            .shared_approver(Arc::clone(&first_approver) as _)
    });
    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("first"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(store.load(&id).await.unwrap().unwrap().approved_tools.contains("work"));

    // A new agent, with an approver that would refuse: it is not asked.
    let refuser = Arc::new(ScriptedApprover::new([]));
    let s2 = setup(vec![call("c2", "work", "two"), Turn::text("ok")], |b| {
        b.permissions(Policy::default())
            .shared_approver(Arc::clone(&refuser) as _)
    });
    s2.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("second"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(refuser.requests().is_empty());
    assert_eq!(s2.ran.load(Ordering::SeqCst), 1);
}

/// Writes a title while the person is asked, as the title model does beside a run, then allows the tool for good.
struct TitledWhileAsked {
    store: Arc<dyn SessionStore>,
    id: SessionId,
}

impl Approver for TitledWhileAsked {
    fn approve<'a>(&'a self, _request: &'a ApprovalRequest) -> ApprovalFuture<'a> {
        Box::pin(async move {
            let title = Map::from_iter([("title".to_owned(), json!("written meanwhile"))]);
            assert!(self.store.update_metadata(&self.id, title).await.unwrap());
            Approval::Always
        })
    }
}

#[tokio::test]
async fn a_title_written_during_a_run_outlives_an_approval_for_the_session() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = new_session(&store).await;
    let approver = TitledWhileAsked {
        store: Arc::clone(&store),
        id: id.clone(),
    };
    let s = setup(vec![call("c1", "work", "one"), Turn::text("ok")], |b| {
        b.permissions(Policy::default()).approver(approver)
    });
    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("do it"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let stored = store.load(&id).await.unwrap().unwrap();
    assert_eq!(stored.metadata.get("title"), Some(&json!("written meanwhile")));
    assert!(stored.approved_tools.contains("work"));
    assert_eq!(stored.messages.len(), 4, "prompt, call, result, answer");
}

/// Adds a note at each turn start.
struct Note;

impl Hook for Note {
    fn turn_start(&self, turn: u32) -> HookFuture<'_, TurnStart> {
        Box::pin(std::future::ready(TurnStart::AddContext(format!("note {turn}"))))
    }
}

#[tokio::test]
async fn the_store_holds_what_the_model_read() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = new_session(&store).await;
    let s = setup(vec![Turn::text("ok")], |b| b.hook(Note));
    s.agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("hi"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(transcript(&store, &id).await[0], s.model.requests()[0].messages[0]);
    assert_eq!(transcript(&store, &id).await[0].content[1].as_text(), Some("note 1"));
}

/// A store whose writes fail.
struct Broken(MemoryStore);

impl SessionStore for Broken {
    fn create(&self, metadata: Map<String, Value>) -> StoreFuture<'_, Session> {
        self.0.create(metadata)
    }

    fn load<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, Option<Session>> {
        self.0.load(id)
    }

    fn append<'a>(&'a self, _id: &'a SessionId, _messages: &'a [Message]) -> StoreFuture<'a, ()> {
        Box::pin(std::future::ready(Err(Error::new(
            ErrorKind::Storage,
            "the disk is full",
        ))))
    }

    fn update_metadata<'a>(&'a self, id: &'a SessionId, changes: Map<String, Value>) -> StoreFuture<'a, bool> {
        self.0.update_metadata(id, changes)
    }

    fn approve<'a>(&'a self, id: &'a SessionId, tools: &'a BTreeSet<String>) -> StoreFuture<'a, ()> {
        self.0.approve(id, tools)
    }

    fn rewrite_transcript<'a>(
        &'a self,
        id: &'a SessionId,
        messages: &'a [Message],
        archived: &'a [Message],
    ) -> StoreFuture<'a, ()> {
        self.0.rewrite_transcript(id, messages, archived)
    }

    fn replace<'a>(&'a self, session: &'a Session) -> StoreFuture<'a, ()> {
        self.0.replace(session)
    }

    fn delete<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, bool> {
        self.0.delete(id)
    }

    fn list(&self) -> StoreFuture<'_, Vec<seshat_agent_loop::session::SessionSummary>> {
        self.0.list()
    }
}

#[tokio::test]
async fn a_failing_store_ends_the_run_and_an_unknown_session_is_an_error() {
    let store: Arc<dyn SessionStore> = Arc::new(Broken(MemoryStore::new()));
    let id = new_session(&store).await;
    let s = setup(vec![Turn::text("never sent")], |b| b);
    let outcome = s
        .agent
        .run_in(Arc::clone(&store), id, Message::user("hi"), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.stop, Stop::Failed(ErrorKind::Storage));
    assert_eq!(outcome.error.as_deref(), Some("the disk is full"));
    assert!(s.model.requests().is_empty(), "nothing is sent that could not be kept");

    let memory: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let error = s
        .agent
        .run_in(
            memory,
            SessionId::new("ghost"),
            Message::user("hi"),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}
