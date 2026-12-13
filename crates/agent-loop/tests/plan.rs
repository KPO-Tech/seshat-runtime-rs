//! Plan mode in a real run: the model enters it, is refused a change, submits a plan and stops; the host approves; the next
//! run leaves plan mode and the change runs.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::permissions::{Decision, Policy};
use seshat_agent_loop::{Agent, AgentOutcome, Stop};
use seshat_agent_tools::{Switch, ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_human::{Answer, Reply, ScriptedHuman};
use seshat_core_types::{Message, ToolResultContent};
use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
use seshat_tools_work::plan::{PlanEvent, PlanMode, PlanStatus};

/// Arguments of `change`.
#[derive(Deserialize, JsonSchema)]
struct Args {
    /// What the call is about.
    path: Option<String>,
}

/// A tool that changes something and counts its runs.
struct Change(Arc<AtomicUsize>);

impl TypedTool for Change {
    type Args = Args;

    fn name(&self) -> &'static str {
        "change"
    }

    fn description(&self) -> &'static str {
        "Changes."
    }

    async fn run(&self, args: Args, _ctx: &ToolContext) -> ToolOutput {
        self.0.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text(format!("changed {}", args.path.unwrap_or_default()))
    }
}

fn results(outcome: &AgentOutcome) -> Vec<(String, bool)> {
    outcome
        .messages
        .iter()
        .flat_map(Message::tool_results)
        .map(|result| {
            let text = result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            (text, result.is_error)
        })
        .collect()
}

async fn run(agent: &Agent, prompt: &str) -> AgentOutcome {
    agent
        .run(vec![Message::user(prompt)], CancellationToken::new())
        .await
        .unwrap()
}

#[test]
fn a_policy_that_reads_a_switch_denies_what_changes_things_only_while_it_is_on() {
    let switch = Switch::new();
    // Auto mode and an allow rule: everything runs, until the switch is on.
    let policy = Policy::auto().allow("change").read_only_while(&switch);
    assert_eq!(policy.decide("change", &json!({}), false).0, Decision::Allow);
    switch.set(true);
    let (decision, why) = policy.decide("change", &json!({}), false);
    assert_eq!(
        decision,
        Decision::Deny,
        "even an allow rule does not hold in plan mode"
    );
    assert!(why.contains("plan mode"), "{why}");
    assert_eq!(
        policy.decide("look", &json!({}), true).0,
        Decision::Allow,
        "reading still runs"
    );
    switch.set(false);
    assert_eq!(policy.decide("change", &json!({}), false).0, Decision::Allow);
    assert_eq!(
        Policy::auto().read_only_while(&switch),
        Policy::auto().read_only_while(&switch),
        "the same flag"
    );
    assert_ne!(
        Policy::auto().read_only_while(&switch),
        Policy::auto().read_only_while(&Switch::new())
    );
}

#[tokio::test]
async fn a_run_plans_is_refused_a_change_stops_and_the_next_run_implements_the_approved_plan() {
    let plan = PlanMode::new();
    let mut events = plan.subscribe();
    let changed = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools.register_typed(Change(Arc::clone(&changed))).unwrap();
    for tool in plan.tools() {
        tools.register(tool).unwrap();
    }
    let agent = Agent::builder()
        .model(ScriptedModel::new([
            // The first run: enter plan mode, try to change something, submit the plan, stop.
            Turn::tool_call("c1", "enter_plan_mode", json!({})),
            Turn::tool_call("c2", "change", json!({"path": "a.txt"})),
            Turn::tool_call(
                "c3",
                "submit_plan",
                json!({"slug": "edit-a", "content": "1. Edit a.txt"}),
            ),
            Turn::text("The plan is submitted; I wait for your answer."),
            // The second run: the host approved, the model leaves plan mode and implements.
            Turn::tool_call("c4", "exit_plan_mode", json!({})),
            Turn::tool_call("c5", "change", json!({"path": "a.txt"})),
            Turn::text("Done."),
        ]))
        .tools(tools)
        .permissions(Policy::auto().read_only_while(&plan.switch()))
        .build()
        .unwrap();

    let first = run(&agent, "plan the edit of a.txt").await;
    assert_eq!(first.stop, Stop::Finished);
    let r = results(&first);
    assert!(r[0].0.starts_with("Entered plan mode.") && !r[0].1, "{r:?}");
    assert!(r[1].1 && r[1].0.contains("plan mode"), "the change is refused: {r:?}");
    assert_eq!(changed.load(Ordering::SeqCst), 0, "nothing changed while planning");
    assert!(
        r[2].0.contains("Plan ID: plan-1") && !r[2].1,
        "submit_plan runs in plan mode: {r:?}"
    );
    assert_eq!(first.final_text(), "The plan is submitted; I wait for your answer.");
    assert_eq!(plan.current().unwrap().status, PlanStatus::Pending);
    assert!(plan.is_planning());

    // The person approves in the host's interface.
    plan.approve(false).unwrap();

    let second = run(&agent, "approved, go ahead").await;
    assert_eq!(second.stop, Stop::Finished);
    let r = results(&second);
    assert!(
        r[0].0.starts_with("User has approved your plan.") && r[0].0.contains("1. Edit a.txt"),
        "{r:?}"
    );
    assert_eq!(
        r[1],
        ("changed a.txt".to_owned(), false),
        "after the exit the change runs"
    );
    assert_eq!(changed.load(Ordering::SeqCst), 1);
    assert!(!plan.is_planning());

    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(match event {
            PlanEvent::Mode { planning } => format!("mode {planning}"),
            PlanEvent::Submitted(p) => format!("submitted {}", p.id),
            PlanEvent::Decided(p) => format!("decided {}", p.status.word()),
            _ => "other".to_owned(),
        });
    }
    assert_eq!(
        seen,
        ["mode true", "submitted plan-1", "decided approved", "mode false"]
    );
}

#[tokio::test]
async fn without_a_plan_and_without_a_person_the_exit_is_refused_and_so_is_the_change() {
    let plan = PlanMode::new();
    plan.enter();
    let changed = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools.register_typed(Change(Arc::clone(&changed))).unwrap();
    for tool in plan.tools() {
        tools.register(tool).unwrap();
    }
    let agent = Agent::builder()
        .model(ScriptedModel::new([
            Turn::tool_call("c1", "exit_plan_mode", json!({})),
            Turn::tool_call("c2", "change", json!({})),
            Turn::text("Still planning."),
        ]))
        .tools(tools)
        .permissions(Policy::auto().read_only_while(&plan.switch()))
        .build()
        .unwrap();
    let r = results(&run(&agent, "go").await);
    assert!(r[0].1 && r[0].0.contains("needs the user's approval"), "{r:?}");
    assert!(r[1].1 && r[1].0.contains("plan mode"), "{r:?}");
    assert_eq!(changed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn once_the_person_confirms_the_exit_the_next_turn_may_change_things() {
    let plan = PlanMode::new();
    plan.enter();
    let changed = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools.register_typed(Change(Arc::clone(&changed))).unwrap();
    for tool in plan.tools() {
        tools.register(tool).unwrap();
    }
    let person = ScriptedHuman::new([Answer::Replies(vec![Reply::selected(["Yes, leave plan mode"])])]);
    let agent = Agent::builder()
        .model(ScriptedModel::new([
            Turn::tool_call("c1", "exit_plan_mode", json!({})),
            Turn::tool_call("c2", "change", json!({"path": "b.txt"})),
            Turn::text("Done."),
        ]))
        .tools(tools)
        .permissions(Policy::auto().read_only_while(&plan.switch()))
        .human(person)
        .build()
        .unwrap();
    let outcome = run(&agent, "go").await;
    let r = results(&outcome);
    assert_eq!(r[0].0, "Plan mode is off. You can now start implementing.");
    assert_eq!(r[1], ("changed b.txt".to_owned(), false));
    assert_eq!(changed.load(Ordering::SeqCst), 1);
    assert!(!plan.is_planning());
}
