//! The four patterns on scripted models: who runs, in which order, and what each member is given.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_agent_graph::{CancellationToken, GraphOutcome};
use seshat_agent_loop::Agent;
use seshat_agent_team::{Contribution, Member, TeamState, handoff, parallel, pipeline, supervisor};
use seshat_core_types::{ErrorKind, Event, Message, StopReason, Usage};
use seshat_model_api::{Model, ScriptedModel, Turn};

fn model(turns: impl IntoIterator<Item = Turn>) -> Arc<ScriptedModel> {
    Arc::new(ScriptedModel::new(turns))
}

/// A member on `model`, with the default policy and no tool of its own.
fn member(name: &str, model: &Arc<ScriptedModel>) -> Member {
    let agent = Agent::builder()
        .shared_model(Arc::clone(model) as Arc<dyn Model>)
        .build()
        .unwrap();
    Member::new(name, format!("the {name}"), agent)
}

/// What `model` was given on its call `index`: the one user message of the brief.
fn brief(model: &ScriptedModel, index: usize) -> String {
    model.requests()[index].messages[0].text()
}

/// An answer of `text` that takes `secs` seconds to come.
fn slow_text(text: &str, secs: u64) -> Turn {
    Turn::new()
        .delay(Duration::from_secs(secs))
        .event(Event::MessageFinished {
            message: Message::assistant(text),
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        })
}

fn transfer(to: &str) -> Turn {
    Turn::tool_call("t1", format!("transfer_to_{to}"), json!({}))
}

async fn invoke(graph: seshat_agent_graph::StateGraph<TeamState>, task: &str) -> GraphOutcome<TeamState> {
    graph
        .compile()
        .unwrap()
        .invoke(TeamState::new(task), CancellationToken::new())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_pipeline_runs_its_members_in_order_on_the_work_so_far() {
    let (writer, editor) = (model([Turn::text("draft")]), model([Turn::text("final")]));
    let outcome = invoke(
        pipeline([member("writer", &writer), member("editor", &editor)]).unwrap(),
        "Write a haiku.",
    )
    .await;
    assert_eq!(outcome.path, ["writer", "editor"]);
    assert_eq!(brief(&writer, 0), "Write a haiku.");
    assert_eq!(brief(&editor, 0), "Write a haiku.\n\nWork so far:\n\n[writer]\ndraft");
    assert_eq!(outcome.state.answer(), Some("final"));
    assert_eq!(
        outcome.state.work,
        [
            Contribution::new("writer", "draft"),
            Contribution::new("editor", "final")
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_parallel_team_runs_its_members_together_and_keeps_their_order() {
    // The first member is the slower one: the work still lists it first.
    let slow = model([slow_text("slow view", 15)]);
    let fast = model([slow_text("fast view", 5)]);
    let merger = model([Turn::text("merged")]);
    let started = tokio::time::Instant::now();
    let outcome = invoke(
        parallel(
            [member("slow", &slow), member("fast", &fast)],
            member("merger", &merger),
        )
        .unwrap(),
        "Review this plan.",
    )
    .await;
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(15),
        "together, not one after the other"
    );
    assert_eq!(outcome.path, ["fan_out", "merger"]);
    assert_eq!(brief(&fast, 0), "Review this plan.", "each member sees the task alone");
    assert_eq!(
        brief(&merger, 0),
        "Review this plan.\n\nWork so far:\n\n[slow]\nslow view\n\n[fast]\nfast view"
    );
    assert_eq!(outcome.state.answer(), Some("merged"));
}

#[tokio::test]
async fn a_supervisor_picks_members_until_it_answers_itself() {
    // The transfer tool is read-only, so the lead's default policy runs it with no approver.
    let lead = model([
        transfer("researcher"),
        Turn::text("Find the release year."),
        Turn::text("Rust 1.0 came out in 2015."),
    ]);
    let researcher = model([Turn::text("2015")]);
    let writer = model([]);
    let outcome = invoke(
        supervisor(
            member("lead", &lead),
            [member("researcher", &researcher), member("writer", &writer)],
        )
        .unwrap(),
        "When did Rust 1.0 come out?",
    )
    .await;
    assert_eq!(outcome.path, ["lead", "researcher", "lead"]);
    let tools: Vec<String> = lead.requests()[0].tools.iter().map(|tool| tool.name.clone()).collect();
    assert_eq!(tools, ["transfer_to_researcher", "transfer_to_writer"]);
    assert!(
        brief(&researcher, 0).ends_with("[lead]\nFind the release year."),
        "the member reads the lead's note"
    );
    assert!(brief(&lead, 2).ends_with("[researcher]\n2015"));
    assert_eq!(outcome.state.answer(), Some("Rust 1.0 came out in 2015."));
    assert_eq!(outcome.state.next, None);
    assert!(writer.requests().is_empty());
}

#[tokio::test]
async fn a_handoff_passes_control_until_a_member_answers() {
    let triage = model([transfer("billing"), Turn::text("A refund question.")]);
    let billing = model([Turn::text("Your refund is on its way.")]);
    let outcome = invoke(
        handoff([member("triage", &triage), member("billing", &billing)]).unwrap(),
        "Where is my refund?",
    )
    .await;
    assert_eq!(outcome.path, ["triage", "billing"]);
    let tools: Vec<String> = billing.requests()[0]
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(
        tools,
        ["transfer_to_triage"],
        "a member can pass control to the others, not to itself"
    );
    assert_eq!(outcome.state.answer(), Some("Your refund is on its way."));
}

#[tokio::test]
async fn the_step_limit_ends_members_that_keep_passing_control() {
    let a = model((0..5).flat_map(|_| [transfer("b"), Turn::text("yours")]));
    let b = model((0..5).flat_map(|_| [transfer("a"), Turn::text("yours")]));
    let error = handoff([member("a", &a), member("b", &b)])
        .unwrap()
        .with_max_steps(4)
        .compile()
        .unwrap()
        .invoke(TeamState::new("loop"), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Limit);
}

#[tokio::test]
async fn a_failing_member_fails_the_team_and_an_empty_team_is_refused() {
    let writer = model([Turn::new().error(ErrorKind::Provider, "overloaded")]);
    let editor = model([]);
    let error = pipeline([member("writer", &writer), member("editor", &editor)])
        .unwrap()
        .compile()
        .unwrap()
        .invoke(TeamState::new("x"), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!((error.kind(), error.message()), (ErrorKind::Provider, "overloaded"));
    assert!(editor.requests().is_empty());

    assert_eq!(pipeline([]).err().unwrap().kind(), ErrorKind::InvalidInput);
    let lead = model([]);
    assert_eq!(
        supervisor(member("lead", &lead), []).err().unwrap().kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn the_brief_lists_the_work_under_each_member() {
    let mut state = TeamState::new("Task.");
    assert_eq!(state.brief(), "Task.");
    assert_eq!(state.answer(), None);
    state.work.push(Contribution::new("a", "one"));
    state.work.push(Contribution::new("b", "two"));
    assert_eq!(state.brief(), "Task.\n\nWork so far:\n\n[a]\none\n\n[b]\ntwo");
    let json = serde_json::to_value(&state).unwrap();
    assert_eq!(serde_json::from_value::<TeamState>(json).unwrap(), state);
}
