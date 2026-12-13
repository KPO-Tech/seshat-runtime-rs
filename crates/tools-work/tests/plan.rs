//! The plan mode tools through the registry, as a model calls them, with the host's side played by the test.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_core_human::{Answer, Ask, Human, Reply, ScriptedHuman};
use seshat_tools_work::plan::{PlanEvent, PlanMode, PlanStatus};

struct Run {
    plan: PlanMode,
    registry: ToolRegistry,
}

impl Run {
    fn new() -> Self {
        let plan = PlanMode::new();
        let mut registry = ToolRegistry::new();
        for tool in plan.tools() {
            registry.register(tool).unwrap();
        }
        Self { plan, registry }
    }

    async fn call_with(&self, name: &str, input: Value, human: Option<Arc<dyn Human>>) -> ToolOutput {
        let mut ctx = ToolContext::new(".", CancellationToken::new());
        if let Some(human) = human {
            ctx = ctx.with_extension(human);
        }
        self.registry.call(name, input, &ctx).await
    }

    async fn ok(&self, name: &str, input: Value) -> String {
        let output = self.call_with(name, input, None).await;
        assert!(!output.is_error, "{name} failed: {}", output.text_content());
        output.text_content()
    }

    async fn err(&self, name: &str, input: Value) -> String {
        let output = self.call_with(name, input, None).await;
        assert!(output.is_error, "{name} should have failed: {}", output.text_content());
        output.text_content()
    }
}

fn plan_input() -> Value {
    json!({"slug": "Refactor Auth_Flow!!", "content": "# Plan\n\n1. Split the module\n2. Add tests"})
}

#[tokio::test]
async fn the_tools_have_the_go_names_and_run_in_plan_mode() {
    let run = Run::new();
    for name in ["enter_plan_mode", "submit_plan", "exit_plan_mode"] {
        assert!(run.registry.get(name).is_some(), "{name}");
        assert!(
            run.registry.is_read_only(name),
            "{name} changes only the plan state, so plan mode lets it through"
        );
    }
    let submit = run.registry.specs().iter().find(|s| s.name == "submit_plan").unwrap();
    let schema = submit.input_schema.to_string();
    assert!(
        schema.contains("slug") && schema.contains("content") && schema.contains("plan_id"),
        "{schema}"
    );
    assert!(submit.description.contains("Never write a plan as plain text"));
}

#[tokio::test]
async fn entering_plan_mode_turns_the_switch_on_once_and_tells_the_host() {
    let run = Run::new();
    let mut events = run.plan.subscribe();
    assert!(!run.plan.is_planning() && !run.plan.switch().is_on());
    let text = run.ok("enter_plan_mode", json!({})).await;
    assert!(
        text.starts_with("Entered plan mode.") && text.contains("submit_plan"),
        "{text}"
    );
    assert!(
        run.plan.is_planning() && run.plan.switch().is_on(),
        "the policy's switch follows"
    );
    assert_eq!(run.ok("enter_plan_mode", json!({})).await, "Plan mode is already on.");
    assert_eq!(events.try_recv().unwrap(), PlanEvent::Mode { planning: true });
    assert!(events.try_recv().is_err(), "nothing changed the second time");
}

#[tokio::test]
async fn a_plan_is_stored_named_and_the_model_is_told_to_wait() {
    let run = Run::new();
    let mut events = run.plan.subscribe();
    let text = run.ok("submit_plan", plan_input()).await;
    assert!(
        text.contains("Plan ID: plan-1\nFilename: refactor-auth-flow.md\nVersion: 1"),
        "{text}"
    );
    assert!(
        text.contains("Stop here and wait: do not start the work yet."),
        "{text}"
    );
    assert!(!text.contains("Plan mode is on"), "not in plan mode: no note");
    let plan = run.plan.current().unwrap();
    assert_eq!(
        (plan.status, plan.version, plan.slug.as_str()),
        (PlanStatus::Pending, 1, "refactor-auth-flow")
    );
    assert!(plan.content.contains("Split the module"));
    let PlanEvent::Submitted(event) = events.try_recv().unwrap() else {
        panic!("a submitted event")
    };
    assert_eq!(event, plan, "the host gets the plan to show");

    run.ok("enter_plan_mode", json!({})).await;
    let in_plan_mode = run.ok("submit_plan", json!({"slug": "second", "content": "x"})).await;
    assert!(
        in_plan_mode.contains("Plan ID: plan-2")
            && in_plan_mode.contains("do NOT call exit_plan_mode before the approval"),
        "{in_plan_mode}"
    );
}

#[tokio::test]
async fn a_revision_is_a_new_version_of_the_same_plan() {
    let run = Run::new();
    run.ok("submit_plan", plan_input()).await;
    run.plan.request_changes().unwrap();
    let revised = run
        .ok(
            "submit_plan",
            json!({"slug": "refactor-auth-flow", "content": "# Plan v2", "plan_id": "plan-1"}),
        )
        .await;
    assert!(
        revised.contains("Plan ID: plan-1") && revised.contains("Version: 2"),
        "{revised}"
    );
    let plan = run.plan.current().unwrap();
    assert_eq!(
        (plan.version, plan.status, plan.content.as_str()),
        (2, PlanStatus::Pending, "# Plan v2"),
        "waiting again"
    );
    let unknown = run
        .err("submit_plan", json!({"slug": "s", "content": "x", "plan_id": "plan-9"}))
        .await;
    assert!(unknown.contains("no plan `plan-9`"), "{unknown}");
}

#[tokio::test]
async fn a_plan_without_a_name_or_a_body_is_refused() {
    let run = Run::new();
    assert!(
        run.err("submit_plan", json!({"slug": "!!!", "content": "x"}))
            .await
            .contains("slug is required")
    );
    assert!(
        run.err("submit_plan", json!({"slug": "ok", "content": "  \n"}))
            .await
            .contains("content is required")
    );
    assert!(run.err("submit_plan", json!({})).await.contains("slug is required"));
    assert!(run.plan.current().is_none());
    let long = run
        .ok("submit_plan", json!({"slug": "a".repeat(120), "content": "x"}))
        .await;
    assert!(
        long.contains(&format!("Filename: {}.md", "a".repeat(80))),
        "the slug is cut at 80 characters: {long}"
    );
}

#[tokio::test]
async fn leaving_plan_mode_is_refused_until_the_plan_is_decided() {
    let run = Run::new();
    assert!(run.err("exit_plan_mode", json!({})).await.contains("not in plan mode"));
    run.ok("enter_plan_mode", json!({})).await;
    run.ok("submit_plan", plan_input()).await;
    let waiting = run.err("exit_plan_mode", json!({})).await;
    assert!(waiting.contains("still waiting for the user's review"), "{waiting}");
    assert!(run.plan.is_planning(), "still in plan mode");

    run.plan.approve(false).unwrap();
    let left = run.ok("exit_plan_mode", json!({})).await;
    assert!(
        left.starts_with("User has approved your plan. You can now start implementing."),
        "{left}"
    );
    assert!(
        left.contains("## Approved Plan:\n# Plan\n\n1. Split the module"),
        "the approved plan comes back: {left}"
    );
    assert!(!run.plan.is_planning() && !run.plan.switch().is_on());
    assert!(run.plan.current().is_none(), "the review is settled");
}

#[tokio::test]
async fn the_host_can_leave_plan_mode_for_the_model_when_it_approves() {
    let run = Run::new();
    let mut events = run.plan.subscribe();
    run.ok("enter_plan_mode", json!({})).await;
    run.ok("submit_plan", plan_input()).await;
    let approved = run.plan.approve(true).unwrap();
    assert_eq!(approved.status, PlanStatus::Approved);
    assert!(!run.plan.is_planning(), "approve(true) leaves plan mode too");
    assert_eq!(run.plan.current().unwrap().status, PlanStatus::Approved);
    assert!(
        run.err("exit_plan_mode", json!({})).await.contains("not in plan mode"),
        "nothing left to exit"
    );

    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(match event {
            PlanEvent::Mode { planning } => format!("mode {planning}"),
            PlanEvent::Submitted(plan) => format!("submitted {}", plan.id),
            PlanEvent::Decided(plan) => format!("decided {}", plan.status.word()),
            _ => "other".to_owned(),
        });
    }
    assert_eq!(
        seen,
        ["mode true", "submitted plan-1", "decided approved", "mode false"]
    );
    assert!(
        PlanMode::new().approve(true).is_none() && PlanMode::new().request_changes().is_none(),
        "no plan, nothing to decide"
    );
}

#[tokio::test]
async fn feedback_lets_the_model_revise_and_the_exit_stays_possible() {
    let run = Run::new();
    run.ok("enter_plan_mode", json!({})).await;
    run.ok("submit_plan", plan_input()).await;
    let plan = run.plan.request_changes().unwrap();
    assert_eq!(plan.status, PlanStatus::ChangesRequested);
    let left = run.ok("exit_plan_mode", json!({})).await;
    assert!(
        left.contains("## Approved Plan:"),
        "the Go gate only holds back a plan still under review: {left}"
    );
}

#[tokio::test]
async fn leaving_without_a_plan_asks_the_person() {
    let run = Run::new();
    run.ok("enter_plan_mode", json!({})).await;

    let nobody = run.call_with("exit_plan_mode", json!({}), None).await;
    assert!(
        nobody.is_error && nobody.text_content().contains("needs the user's approval"),
        "{}",
        nobody.text_content()
    );
    assert!(run.plan.is_planning());

    let no = Arc::new(ScriptedHuman::new([Answer::Replies(vec![Reply::selected([
        "No, stay in plan mode",
    ])])]));
    let refused = run
        .call_with("exit_plan_mode", json!({}), Some(Arc::clone(&no) as Arc<dyn Human>))
        .await;
    assert!(
        refused.is_error && refused.text_content().contains("stay in plan mode"),
        "{}",
        refused.text_content()
    );
    let silent = Arc::new(ScriptedHuman::new([Answer::Cancelled]));
    let ignored = run
        .call_with("exit_plan_mode", json!({}), Some(silent as Arc<dyn Human>))
        .await;
    assert!(
        ignored.is_error && ignored.text_content().contains("did not answer"),
        "{}",
        ignored.text_content()
    );
    assert!(run.plan.is_planning(), "a no or no answer keeps plan mode");

    let yes = Arc::new(ScriptedHuman::new([Answer::Replies(vec![Reply::selected([
        "Yes, leave plan mode",
    ])])]));
    let left = run
        .call_with(
            "exit_plan_mode",
            json!({"plan": "Do the migration."}),
            Some(Arc::clone(&yes) as Arc<dyn Human>),
        )
        .await;
    assert!(
        !left.is_error && left.text_content().contains("Do the migration."),
        "{}",
        left.text_content()
    );
    assert!(!run.plan.is_planning());
    let Ask::Questions(questions) = &yes.asks()[0] else {
        panic!("a question")
    };
    assert_eq!(questions[0].question, "Leave plan mode and start making changes?");

    let again = Run::new();
    again.ok("enter_plan_mode", json!({})).await;
    let plain = Arc::new(ScriptedHuman::new([Answer::Replies(vec![Reply::selected([
        "Yes, leave plan mode",
    ])])]));
    let text = again
        .call_with("exit_plan_mode", json!({}), Some(plain as Arc<dyn Human>))
        .await
        .text_content();
    assert_eq!(text, "Plan mode is off. You can now start implementing.");
}

#[tokio::test]
async fn the_person_can_revise_the_submitted_plan() {
    let run = Run::new();
    assert!(run.plan.revise("nothing yet").is_none(), "no plan submitted");
    run.ok("submit_plan", plan_input()).await;
    let revised = run.plan.revise("# Better plan").unwrap();
    assert_eq!((revised.content.as_str(), revised.version), ("# Better plan", 2));
    assert_eq!(run.plan.current().unwrap().content, "# Better plan");
    run.plan.approve(false).unwrap();
    assert_eq!(
        run.plan.revise("# Changed after approval").unwrap().status.word(),
        "pending",
        "an edit puts it back to be decided"
    );
}

#[test]
fn a_plan_keeps_its_versions_and_comes_back_from_a_snapshot() {
    // 14.20a: the versions are kept, each with how it was decided, and the whole state can be saved and restored.
    let plan = PlanMode::for_session("session-7");
    let first = plan.snapshot();
    assert!(first.is_empty(), "nothing to keep yet");
    plan.enter();
    let mut registry = ToolRegistry::new();
    for tool in plan.tools() {
        registry.register(tool).unwrap();
    }
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let ctx = ToolContext::new(".", CancellationToken::new());
    let out = rt.block_on(registry.call("submit_plan", json!({"slug": "essay", "content": "1. Intro"}), &ctx));
    assert!(!out.is_error, "{}", out.text_content());
    let id = plan.current().unwrap().id;
    assert_eq!(id, "plan-1-session-7", "named after its session");
    assert!(plan.request_changes().is_some());
    let out = rt.block_on(registry.call(
        "submit_plan",
        json!({"slug": "essay", "content": "1. Intro\n2. End", "plan_id": id}),
        &ctx,
    ));
    assert!(!out.is_error, "{}", out.text_content());
    assert!(plan.approve(false).is_some());
    let versions: Vec<(u32, PlanStatus)> = plan.versions().iter().map(|p| (p.version, p.status)).collect();
    assert_eq!(versions, [(1, PlanStatus::ChangesRequested), (2, PlanStatus::Approved)]);

    let saved = plan.snapshot();
    let back = PlanMode::for_session("session-7");
    back.restore(saved.clone());
    assert_eq!(back.snapshot(), saved);
    assert!(back.is_planning());
    assert_eq!(back.current().unwrap().version, 2);

    // A new plan starts its own history.
    back.exit();
    assert!(back.versions().is_empty() && back.current().is_none());
}
