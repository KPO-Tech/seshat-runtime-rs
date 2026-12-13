//! A child agent never gets more than its parents: tools, permissions, directory, time, tokens, nesting, approval.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_loop::approval::{Approval, Approver, ScriptedApprover};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentOutcome, Limits, Stop};
use seshat_agent_team::AgentTool;
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, ToolSpec, Usage};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

/// A tool that changes things and records every call it runs.
#[derive(Clone)]
struct Note {
    spec: ToolSpec,
    ran: Arc<Mutex<Vec<Value>>>,
}

impl Note {
    fn new() -> Self {
        Self {
            spec: ToolSpec::new("write_note", "Writes a note.", json!({"type": "object"})),
            ran: Arc::default(),
        }
    }

    fn runs(&self) -> Vec<Value> {
        self.ran.lock().unwrap().clone()
    }
}

impl Tool for Note {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        self.ran.lock().unwrap().push(input);
        Box::pin(std::future::ready(ToolOutput::text("written")))
    }
}

fn registry(tools: impl IntoIterator<Item = Arc<dyn Tool>>) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    for tool in tools {
        registry.register(tool).unwrap();
    }
    registry
}

fn model(turns: impl IntoIterator<Item = Turn>) -> Arc<ScriptedModel> {
    Arc::new(ScriptedModel::new(turns))
}

fn agent(model: &Arc<ScriptedModel>, policy: Policy, tools: ToolRegistry) -> seshat_agent_loop::AgentBuilder {
    Agent::builder()
        .shared_model(Arc::clone(model) as Arc<dyn Model>)
        .permissions(policy)
        .tools(tools)
}

/// A turn that calls `name` with `input`.
fn call(name: &str, input: Value) -> Turn {
    Turn::tool_call("c1", name, input)
}

/// The child as the tool `child`.
fn child_tool(child: Agent) -> Arc<dyn Tool> {
    AgentTool::new("child", "Does what it is told.", child).into_shared()
}

/// A parent that calls `child` once, then answers "done".
async fn run_parent(builder: seshat_agent_loop::AgentBuilder) -> AgentOutcome {
    builder
        .build()
        .unwrap()
        .run(vec![Message::user("go")], CancellationToken::new())
        .await
        .unwrap()
}

fn parent_model() -> Arc<ScriptedModel> {
    model([call("child", json!({"task": "do it"})), Turn::text("done")])
}

/// Everything the model was sent on its call `index`, as JSON text.
fn sent(model: &ScriptedModel, index: usize) -> String {
    serde_json::to_string(&model.requests()[index].messages).unwrap()
}

#[tokio::test]
async fn a_child_cannot_use_a_tool_its_parent_lacks() {
    let note = Note::new();
    let child_model = model([call("write_note", json!({"path": "a"})), Turn::text("could not")]);
    let child = agent(&child_model, Policy::auto(), registry([Arc::new(note.clone()) as _]))
        .build()
        .unwrap();
    let parent = parent_model();
    let outcome = run_parent(agent(&parent, Policy::auto(), registry([child_tool(child)]))).await;

    assert_eq!(outcome.stop, Stop::Finished);
    assert!(note.runs().is_empty(), "the tool never ran");
    assert!(sent(&child_model, 1).contains("an agent above this one has no tool `write_note`"));
    assert!(
        sent(&parent, 1).contains("could not"),
        "the parent got the child's answer"
    );
}

#[tokio::test]
async fn a_parent_rule_holds_for_a_grandchild_in_a_subdirectory() {
    let note = Note::new();
    let note_tool = || Arc::new(note.clone()) as Arc<dyn Tool>;
    // The grandchild works in `secrets` and writes `key` there: the parent's rule sees `secrets/key`.
    let grandchild_model = model([
        call("write_note", json!({"path": "key"})),
        call("write_note", json!({"path": "../notes/a"})),
        Turn::text("one written"),
    ]);
    let grandchild = agent(&grandchild_model, Policy::auto(), registry([note_tool()]))
        .working_dir("secrets")
        .build()
        .unwrap();
    // The child may call the grandchild although the parent has no such tool: it only delegates.
    let child_model = model([call("grandchild", json!({"task": "write"})), Turn::text("asked")]);
    let child = agent(
        &child_model,
        Policy::auto(),
        registry([
            note_tool(),
            AgentTool::new("grandchild", "Writes.", grandchild).into_shared(),
        ]),
    )
    .build()
    .unwrap();
    let parent = parent_model();
    let dir = tempfile::tempdir().unwrap();
    let outcome = run_parent(
        agent(
            &parent,
            Policy::auto().deny("write_note(secrets/*)"),
            registry([note_tool(), child_tool(child)]),
        )
        .working_dir(dir.path()),
    )
    .await;

    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(
        note.runs(),
        [json!({"path": "../notes/a"})],
        "only the call outside `secrets` ran"
    );
    assert!(sent(&grandchild_model, 1).contains("the rule `write_note(secrets/*)`, of an agent above this one"));
    assert!(sent(&child_model, 1).contains("one written"));
}

#[tokio::test]
async fn a_read_only_parent_keeps_its_children_read_only() {
    let note = Note::new();
    let child_model = model([call("write_note", json!({"path": "a"})), Turn::text("could not")]);
    let child = agent(&child_model, Policy::auto(), registry([Arc::new(note.clone()) as _]))
        .build()
        .unwrap();
    let parent = parent_model();
    // The parent may call its child, and has the note tool, but is read-only.
    let policy = Policy::read_only().allow("child");
    run_parent(agent(
        &parent,
        policy,
        registry([Arc::new(note.clone()) as _, child_tool(child)]),
    ))
    .await;
    assert!(note.runs().is_empty());
    assert!(sent(&child_model, 1).contains("read-only mode"));
}

#[tokio::test]
async fn asked_calls_go_to_the_top_approver_not_to_the_child_s_own() {
    let note = Note::new();
    let child_model = model([call("write_note", json!({"path": "a"})), Turn::text("refused")]);
    let lenient = Arc::new(ScriptedApprover::new([Approval::Once]));
    let child = agent(&child_model, Policy::auto(), registry([Arc::new(note.clone()) as _]))
        .shared_approver(Arc::clone(&lenient) as Arc<dyn Approver>)
        .build()
        .unwrap();
    let parent = parent_model();
    let strict = Arc::new(ScriptedApprover::new([Approval::deny("not now")]));
    // The parent asks before writes; calling its child is allowed.
    run_parent(
        agent(
            &parent,
            Policy::default().allow("child"),
            registry([Arc::new(note.clone()) as _, child_tool(child)]),
        )
        .shared_approver(Arc::clone(&strict) as Arc<dyn Approver>),
    )
    .await;
    assert!(note.runs().is_empty());
    assert_eq!(strict.requests().len(), 1, "the top approver was asked");
    assert!(lenient.requests().is_empty(), "the child's own approver was not");
}

#[tokio::test]
async fn a_child_cannot_work_outside_its_parent_s_directory() {
    let root = tempfile::tempdir().unwrap();
    let (inside, outside) = (root.path().join("parent"), root.path().join("other"));
    let child_model = model([Turn::text("never")]);
    let child = agent(&child_model, Policy::auto(), ToolRegistry::new())
        .working_dir(&outside)
        .build()
        .unwrap();
    let parent = parent_model();
    run_parent(agent(&parent, Policy::auto(), registry([child_tool(child)])).working_dir(&inside)).await;
    assert_eq!(child_model.remaining(), 1, "the child did not start");
    let told = sent(&parent, 1);
    assert!(
        told.contains("the agent did not start") && told.contains("is outside the parent agent"),
        "{told}"
    );
    assert!(!Path::new(&outside).exists());
}

#[tokio::test]
async fn the_nesting_limit_of_the_top_holds_below() {
    let grandchild_model = model([Turn::text("never")]);
    let grandchild = agent(&grandchild_model, Policy::auto(), ToolRegistry::new())
        .build()
        .unwrap();
    let child_model = model([call("grandchild", json!({"task": "x"})), Turn::text("stopped")]);
    // The child's own limit would allow it; the parent's room of one level wins.
    let child = agent(
        &child_model,
        Policy::auto(),
        registry([AgentTool::new("grandchild", "Nests.", grandchild).into_shared()]),
    )
    .limits(Limits::default().with_max_depth(5))
    .build()
    .unwrap();
    let parent = parent_model();
    run_parent(
        agent(&parent, Policy::auto(), registry([child_tool(child)])).limits(Limits::default().with_max_depth(1)),
    )
    .await;
    assert_eq!(grandchild_model.remaining(), 1);
    assert!(sent(&child_model, 1).contains("the nesting limit is reached"));
}

/// The finished message of a turn that calls `name`, reporting `tokens` of output.
fn finished_call(name: &str, tokens: u64) -> Event {
    let message = Message::new(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "c9".into(),
            name: name.to_owned(),
            input: json!({}),
            provider_data: None,
        }],
    );
    Event::MessageFinished {
        message,
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            output_tokens: tokens,
            ..Usage::default()
        },
    }
}

fn costly_call(name: &str, tokens: u64) -> Turn {
    Turn::new().event(finished_call(name, tokens))
}

#[tokio::test]
async fn a_child_s_tokens_count_against_its_parent_s_budget() {
    let note = Note::new();
    let child_model = model([costly_call("write_note", 150), Turn::text("never")]);
    let child = agent(&child_model, Policy::auto(), registry([Arc::new(note.clone()) as _]))
        .build()
        .unwrap();
    let parent = parent_model();
    let outcome = run_parent(
        agent(
            &parent,
            Policy::auto(),
            registry([Arc::new(note.clone()) as _, child_tool(child)]),
        )
        .limits(Limits::default().with_max_tokens(100)),
    )
    .await;
    assert!(note.runs().is_empty(), "the child's call was over the parent's budget");
    assert_eq!(child_model.remaining(), 1);
    assert_eq!(outcome.stop, Stop::TokenBudget, "the parent stops too");
    assert_eq!(parent.remaining(), 1, "no second parent call");
}

#[tokio::test(start_paused = true)]
async fn the_parent_s_deadline_stops_the_child() {
    // A slow first call that asks for a tool, so the child would call its model again.
    let child_model = model([
        Turn::new()
            .delay(Duration::from_secs(20))
            .event(finished_call("missing", 0)),
        Turn::text("never"),
    ]);
    let child = agent(&child_model, Policy::auto(), ToolRegistry::new())
        .build()
        .unwrap();
    let parent = parent_model();
    let outcome = run_parent(
        agent(&parent, Policy::auto(), registry([child_tool(child)]))
            .limits(Limits::default().with_max_duration(Duration::from_secs(10))),
    )
    .await;
    assert_eq!(child_model.remaining(), 1, "the child made no second call");
    assert_eq!(outcome.stop, Stop::TimeLimit);
}

#[tokio::test(start_paused = true)]
async fn cancelling_the_parent_stops_the_child() {
    let child_model = model([Turn::new().delay(Duration::from_hours(1)), Turn::text("never")]);
    let child = agent(&child_model, Policy::auto(), ToolRegistry::new())
        .build()
        .unwrap();
    let parent = parent_model();
    let lead = agent(&parent, Policy::auto(), registry([child_tool(child)]))
        .build()
        .unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        stopper.cancel();
    });
    let started = tokio::time::Instant::now();
    let outcome = lead.run(vec![Message::user("go")], cancel).await.unwrap();
    assert_eq!(outcome.stop, Stop::Cancelled);
    assert!(
        started.elapsed() < Duration::from_mins(1),
        "the child did not wait its hour"
    );
}

#[tokio::test]
async fn an_agent_tool_needs_an_agent_run() {
    let child = agent(&model([Turn::text("never")]), Policy::auto(), ToolRegistry::new())
        .build()
        .unwrap();
    let tools = registry([child_tool(child)]);
    let output = tools
        .call(
            "child",
            json!({"task": "x"}),
            &ToolContext::new(".", CancellationToken::new()),
        )
        .await;
    assert!(output.is_error);
    assert!(output.text_content().contains("runs only inside an agent run"));
}

/// A turn answering `text` that used `tokens` input tokens and as many output tokens.
fn priced_turn(text: &str, tokens: u64) -> Turn {
    let usage = Usage {
        input_tokens: tokens,
        output_tokens: tokens,
        ..Usage::default()
    };
    Turn::new().event(Event::MessageFinished {
        message: Message::assistant(text),
        stop_reason: StopReason::EndTurn,
        usage,
    })
}

#[tokio::test]
async fn a_child_s_cost_counts_in_its_parent_s() {
    let price = seshat_core_types::Price::new(1.0, 2.0);
    let spent = |tokens: u64| {
        price.cost(&Usage {
            input_tokens: tokens,
            output_tokens: tokens,
            ..Usage::default()
        })
    };
    // A parent with no price: its cost is its child's.
    let child = agent(
        &model([priced_turn("child done", 100_000)]),
        Policy::auto(),
        registry([]),
    )
    .price(price)
    .build()
    .unwrap();
    let outcome = run_parent(agent(&parent_model(), Policy::auto(), registry([child_tool(child)]))).await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(outcome.cost, Some(spent(100_000)));

    // A parent with a price: its own calls plus its child's.
    let child = agent(
        &model([priced_turn("child done", 100_000)]),
        Policy::auto(),
        registry([]),
    )
    .price(price)
    .build()
    .unwrap();
    let parent = model([
        Turn::new().event(Event::MessageFinished {
            message: Message::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "c1".into(),
                    name: "child".into(),
                    input: json!({"task": "do it"}),
                    provider_data: None,
                }],
            ),
            stop_reason: StopReason::ToolUse,
            usage: Usage {
                input_tokens: 10_000,
                output_tokens: 10_000,
                ..Usage::default()
            },
        }),
        priced_turn("done", 10_000),
    ]);
    let outcome = run_parent(agent(&parent, Policy::auto(), registry([child_tool(child)])).price(price)).await;
    assert_eq!(outcome.cost, Some(spent(100_000) + spent(20_000)));

    // No price anywhere: no cost.
    let child = agent(&model([Turn::text("child done")]), Policy::auto(), registry([]))
        .build()
        .unwrap();
    let outcome = run_parent(agent(&parent_model(), Policy::auto(), registry([child_tool(child)]))).await;
    assert_eq!(outcome.cost, None);
}
