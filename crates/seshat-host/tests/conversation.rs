//! The exit of step 14.7: the host drives a whole conversation, a resume and a compaction with no window and no
//! network. Real file tools on a real folder, real `SQLite` sessions, a model that is a script.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::context::{SUMMARY_HEADER, SUMMARY_INSTRUCTIONS};
use seshat_agent_loop::session::SessionId;
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, Usage};
use seshat_host::{AgentTools, Host, PermissionMode, Selection, ToolFactory, TurnEvent, TurnHandle, TurnRequest};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn};
use seshat_model_catalog::{Catalog, Model as CatalogModel, Provider};

async fn drain(handle: &mut TurnHandle) -> Vec<TurnEvent> {
    let mut all = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(20), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        all.push(event);
    }
    all
}

fn text(events: &[TurnEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            TurnEvent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_conversation_with_real_tools_survives_a_restart_and_goes_on_where_it_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let project_dir = dir.path().join("notes-app");
    std::fs::create_dir(&project_dir).unwrap();

    // First run of the host: a project, a conversation that writes a file.
    let (project, session) = {
        let host = Host::open(&data).unwrap();
        let project = host.projects().add("Notes", &project_dir).unwrap();
        let model = Arc::new(ScriptedModel::new([
            Turn::tool_call(
                "c1",
                "write_file",
                json!({"path": "todo.md", "content": "- buy bread\n- call Ana\n"}),
            ),
            Turn::text("I wrote todo.md with two items."),
        ]));
        let mut handle = host
            .start_turn(
                TurnRequest::new("Please create a todo list")
                    .in_project(project.id.clone())
                    .with_mode(PermissionMode::Autonomous)
                    .with_model(model),
            )
            .await
            .unwrap();
        let session = handle.session.clone();
        let events = drain(&mut handle).await;
        assert_eq!(text(&events), "I wrote todo.md with two items.");
        assert_eq!(
            std::fs::read_to_string(project_dir.join("todo.md")).unwrap(),
            "- buy bread\n- call Ana\n"
        );
        (project, session)
    };

    // The host is gone. A new one opens the same folder and finds everything.
    let host = Host::open(&data).unwrap();
    assert_eq!(host.projects().list().unwrap(), std::slice::from_ref(&project));
    let listed = host.sessions().list(Some(&project.id)).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, session);
    assert_eq!(listed[0].meta.title.as_deref(), Some("Create a todo list"));
    assert_eq!(listed[0].message_count, 4, "question, tool call, tool result, answer");

    // The conversation goes on in the same session: the model reads what was written, and sees the earlier turn.
    let model = Arc::new(ScriptedModel::new([
        Turn::tool_call("c1", "read_file", json!({"path": "todo.md"})),
        Turn::text("You still have to call Ana."),
    ]));
    let mut handle = host
        .start_turn(
            TurnRequest::new("What is left to do?")
                .in_session(session.clone())
                .with_mode(PermissionMode::Ask)
                .with_model(Arc::clone(&model) as _),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolResult { text, is_error: false, .. } if text.contains("call Ana"))),
        "a read needs no approval, and it finds the file: {events:?}"
    );
    assert_eq!(text(&events), "You still have to call Ana.");
    let first_request = &model.requests()[0];
    assert_eq!(
        first_request.messages.len(),
        5,
        "the whole earlier turn, then the new question"
    );
    assert_eq!(first_request.messages[0].text(), "Please create a todo list");

    let stored = host.sessions().get(&session).await.unwrap().unwrap();
    assert_eq!(stored.messages.len(), 8);
    assert_eq!(
        host.sessions().list(None).await.unwrap().len(),
        1,
        "one conversation, not two"
    );
}

// ---- compaction ----

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A tool whose output is large.
struct Big;

impl TypedTool for Big {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "big"
    }

    fn description(&self) -> &'static str {
        "Returns a lot of output."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        ToolOutput::text("line of output\n".repeat(300))
    }
}

/// A model that calls `big` once for each new question, answers after the result, and summarizes when asked.
struct Chatty {
    summaries: Mutex<usize>,
    requests: Mutex<Vec<ModelRequest>>,
}

fn finished(message: Message, stop_reason: StopReason) -> EventStream {
    let usage = Usage {
        input_tokens: 10,
        output_tokens: 5,
        ..Usage::default()
    };
    Box::pin(stream::iter([Ok(Event::MessageFinished {
        message,
        stop_reason,
        usage,
    })]))
}

impl Model for Chatty {
    fn stream(&self, request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        if request.system.as_deref() == Some(SUMMARY_INSTRUCTIONS) {
            *self.summaries.lock().unwrap() += 1;
            return finished(
                Message::assistant("The user keeps asking for big output; it was fetched."),
                StopReason::EndTurn,
            );
        }
        self.requests.lock().unwrap().push(request.clone());
        let last = request.messages.last().unwrap();
        if last.tool_results().next().is_some() {
            return finished(Message::assistant("Here it is."), StopReason::EndTurn);
        }
        let call = ContentBlock::ToolUse {
            id: format!("c{}", request.messages.len()).into(),
            name: "big".into(),
            input: json!({}),
            provider_data: None,
        };
        finished(Message::new(Role::Assistant, vec![call]), StopReason::ToolUse)
    }
}

fn tiny_catalog() -> Arc<Catalog> {
    let mut catalog = Catalog::new("test");
    let mut provider = Provider::new("tiny", "Tiny");
    let mut model = CatalogModel::new("tiny-1", "Tiny 1");
    model.context_window = 8_000;
    provider.models.insert("tiny-1".into(), model);
    catalog.insert(provider);
    Arc::new(catalog)
}

fn big_only() -> ToolFactory {
    Arc::new(|_| {
        let mut tools = ToolRegistry::new();
        tools.register_typed(Big)?;
        Ok(tools)
    })
}

/// The last turn's figures are kept with its session (14.9d4k): the composer's gauge and the overview's statistics are
/// drawn from them after a restart, before any new turn reports its own.
async fn assert_kept_figures(host: &Host, session: &SessionId) {
    let meta = host.sessions().meta(session).await.unwrap().unwrap();
    assert!(
        meta.input_tokens > 0 && meta.output_tokens > 0,
        "the turn's tokens are kept: {meta:?}"
    );
    assert_eq!(
        meta.context_window, 8_000,
        "the window the gauge is drawn against: {meta:?}"
    );
    assert!(meta.context_used > 0, "the figure the runtime last reported: {meta:?}");
}

fn small_host(data: &std::path::Path) -> Host {
    let mut agent_tools = AgentTools::default();
    agent_tools.tasks = false;
    agent_tools.plan = false;
    agent_tools.subagents = false;
    // Its 6,000-token model gets no rich answers by itself (14.16c).
    Host::open(data)
        .unwrap()
        .with_tools(big_only())
        .with_agent_tools(agent_tools)
        .with_catalog(tiny_catalog())
}

#[tokio::test]
async fn a_long_conversation_is_compacted_to_the_models_window_and_the_session_keeps_the_short_form() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let model = Arc::new(Chatty {
        summaries: Mutex::new(0),
        requests: Mutex::new(Vec::new()),
    });
    let mut session: Option<SessionId> = None;
    let mut compactions = Vec::new();
    {
        let host = small_host(&data);
        for n in 0..8 {
            let mut request = TurnRequest::new(format!("Show me the output again, number {n}"))
                .with_mode(PermissionMode::Autonomous)
                .with_selection(Selection::new("tiny", "tiny-1"))
                .with_model(Arc::clone(&model) as _);
            if let Some(id) = &session {
                request = request.in_session(id.clone());
            }
            let mut handle = host.start_turn(request).await.unwrap();
            session = Some(handle.session.clone());
            for event in drain(&mut handle).await {
                if let TurnEvent::Compacted {
                    trimmed,
                    summarized,
                    tokens_before,
                    tokens_after,
                } = event
                {
                    compactions.push((trimmed, summarized, tokens_before, tokens_after));
                }
            }
        }
    }
    let session = session.unwrap();
    assert!(
        !compactions.is_empty(),
        "eight turns of big output do not fit a 8 000 token window"
    );
    assert!(
        compactions.iter().all(|(_, _, before, after)| after < before),
        "{compactions:?}"
    );
    assert!(
        *model.summaries.lock().unwrap() > 0,
        "trimming alone could not keep it under the budget"
    );

    let host = small_host(&data);
    let stored = host.sessions().get(&session).await.unwrap().unwrap();
    assert!(
        stored.messages.len() < 8 * 4,
        "the session holds what the model reads now, not all {} messages: {}",
        8 * 4,
        stored.messages.len()
    );
    assert!(
        stored.messages.iter().any(|m| m.text().starts_with(SUMMARY_HEADER)),
        "an earlier part was folded into a summary"
    );

    // The conversation is resumed after a restart: the summary is what the model reads first.
    model.requests.lock().unwrap().clear();
    let mut handle = host
        .start_turn(
            TurnRequest::new("And once more, please")
                .in_session(session.clone())
                .with_mode(PermissionMode::Autonomous)
                .with_selection(Selection::new("tiny", "tiny-1"))
                .with_model(Arc::clone(&model) as _),
        )
        .await
        .unwrap();
    let events = drain(&mut handle).await;
    assert!(events.iter().any(|e| matches!(
        e,
        TurnEvent::Finished {
            stop: seshat_agent_loop::Stop::Finished,
            ..
        }
    )));
    let after = host.sessions().get(&session).await.unwrap().unwrap();
    assert_eq!(
        after.messages.last().unwrap().text(),
        "Here it is.",
        "the answer is kept"
    );
    let asked = {
        let requests = model.requests.lock().unwrap();
        assert!(
            requests[0]
                .messages
                .iter()
                .any(|m| m.text().starts_with(SUMMARY_HEADER)),
            "the resumed turn starts from the summary"
        );
        requests[0].messages.len()
    };
    assert!(asked < 8 * 4);
    assert_kept_figures(&host, &session).await;
}
