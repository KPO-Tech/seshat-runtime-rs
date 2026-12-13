//! Human approval: the run shows the request, waits for the answer, acts on it, and stops waiting when cancelled.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_loop::approval::{
    Approval, ApprovalFuture, ApprovalRequest, Approver, ScriptedApprover, approval_channel,
};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, NOT_RUN_CANCELLED, Stop};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, ScriptedModel, Turn};

/// Arguments of the counting tools.
#[derive(Deserialize, JsonSchema)]
struct Args {
    /// What the call is about.
    path: Option<String>,
}

/// A tool that counts its runs; `change` is not read-only, `look` is.
struct Counted {
    name: &'static str,
    read_only: bool,
    ran: Arc<AtomicUsize>,
}

impl TypedTool for Counted {
    type Args = Args;

    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &'static str {
        "Counts."
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn run(&self, args: Args, _ctx: &ToolContext) -> ToolOutput {
        self.ran.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text(format!("ran {}", args.path.unwrap_or_default()))
    }
}

/// An approver that never answers.
struct Silent;

impl Approver for Silent {
    fn approve<'a>(&'a self, _request: &'a ApprovalRequest) -> ApprovalFuture<'a> {
        Box::pin(std::future::pending())
    }
}

fn calls(list: &[(&str, Value)]) -> Turn {
    let content = list
        .iter()
        .enumerate()
        .map(|(index, (name, input))| ContentBlock::ToolUse {
            id: format!("c{index}").into(),
            name: (*name).to_owned(),
            input: input.clone(),
            provider_data: None,
        })
        .collect();
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

fn agent(turns: Vec<Turn>, policy: Policy, approver: Arc<dyn Approver>) -> (Agent, Arc<AtomicUsize>) {
    let ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    tools
        .register_typed(Counted {
            name: "change",
            read_only: false,
            ran: Arc::clone(&ran),
        })
        .unwrap();
    tools
        .register_typed(Counted {
            name: "look",
            read_only: true,
            ran: Arc::clone(&ran),
        })
        .unwrap();
    let agent = Agent::builder()
        .model(ScriptedModel::new(turns))
        .tools(tools)
        .permissions(policy)
        .shared_approver(approver)
        .build()
        .unwrap();
    (agent, ran)
}

async fn run(agent: &Agent, cancel: CancellationToken) -> (Vec<AgentEvent>, AgentOutcome) {
    let mut stream = agent.stream(vec![Message::user("go")], cancel);
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Done(outcome) => return (events, outcome),
            other => events.push(other),
        }
    }
    panic!("no Done");
}

fn texts(message: &Message) -> Vec<String> {
    message
        .tool_results()
        .map(|result| {
            result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn the_request_is_shown_before_the_run_waits_and_once_runs_the_call() {
    let approver = Arc::new(ScriptedApprover::new([Approval::Once]));
    let (agent, ran) = agent(
        vec![calls(&[("change", json!({"path": "a.txt"}))]), Turn::text("done")],
        Policy::default(),
        Arc::clone(&approver) as Arc<dyn Approver>,
    );
    let mut stream = agent.stream(vec![Message::user("go")], CancellationToken::new());
    let mut outcome = None;
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::ApprovalRequested(request) => {
                assert!(
                    approver.requests().is_empty(),
                    "the host sees the request before the approver is asked"
                );
                assert_eq!(
                    (request.name.as_str(), &request.input),
                    ("change", &json!({"path": "a.txt"}))
                );
                assert_eq!(request.reason, "the mode asks before tools that change things");
                assert_eq!(ran.load(Ordering::SeqCst), 0);
            }
            AgentEvent::Done(done) => outcome = Some(done),
            _ => {}
        }
    }
    let outcome = outcome.unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert_eq!(texts(&outcome.messages[1]), ["ran a.txt"]);
    assert_eq!(approver.requests().len(), 1);
    assert_eq!(outcome.stop, Stop::Finished);
}

#[tokio::test]
async fn always_approves_the_tool_for_the_rest_of_the_run_but_a_deny_rule_still_wins() {
    let approver = Arc::new(ScriptedApprover::new([Approval::Always]));
    let (agent, ran) = agent(
        vec![
            calls(&[("change", json!({"path": "notes/a"}))]),
            calls(&[
                ("change", json!({"path": "notes/b"})),
                ("change", json!({"path": "secret.txt"})),
            ]),
            Turn::text("done"),
        ],
        Policy::default().deny("change(secret*)"),
        Arc::clone(&approver) as Arc<dyn Approver>,
    );
    let (events, outcome) = run(&agent, CancellationToken::new()).await;
    assert_eq!(approver.requests().len(), 1, "asked once");
    assert_eq!(ran.load(Ordering::SeqCst), 2);
    assert_eq!(
        texts(&outcome.messages[3]),
        [
            "ran notes/b",
            "denied by the permission policy: the rule `change(secret*)`"
        ]
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, AgentEvent::ApprovalRequested(_)))
            .count(),
        1
    );
    assert_eq!(outcome.denials, 1);
}

#[tokio::test]
async fn a_denial_tells_the_model_why_and_the_call_does_not_run() {
    let approver = Arc::new(ScriptedApprover::new([Approval::deny("not now, the build is running")]));
    let (agent, ran) = agent(
        vec![calls(&[("change", json!({}))]), Turn::text("ok, I wait")],
        Policy::default(),
        approver as Arc<dyn Approver>,
    );
    let (events, outcome) = run(&agent, CancellationToken::new()).await;
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert_eq!(
        texts(&outcome.messages[1]),
        ["denied by the user: not now, the build is running"]
    );
    assert!(
        events.iter().any(
            |event| matches!(event, AgentEvent::Denied { reason, .. } if reason == "not now, the build is running")
        )
    );
    assert_eq!(outcome.denials, 1);
    assert_eq!(outcome.final_text(), "ok, I wait");
}

#[tokio::test]
async fn an_asked_read_only_call_is_taken_out_of_its_batch() {
    let approver = Arc::new(ScriptedApprover::new([Approval::Once]));
    let (agent, ran) = agent(
        vec![
            calls(&[
                ("look", json!({"path": "a"})),
                ("look", json!({"path": "private/b"})),
                ("look", json!({"path": "c"})),
            ]),
            Turn::text("done"),
        ],
        Policy::default().ask("look(private/*)"),
        Arc::clone(&approver) as Arc<dyn Approver>,
    );
    let (_, outcome) = run(&agent, CancellationToken::new()).await;
    assert_eq!(
        approver
            .requests()
            .iter()
            .map(|request| request.input.clone())
            .collect::<Vec<_>>(),
        [json!({"path": "private/b"})]
    );
    assert_eq!(ran.load(Ordering::SeqCst), 3);
    assert_eq!(
        texts(&outcome.messages[1]),
        ["ran a", "ran private/b", "ran c"],
        "results keep the calls' order"
    );
}

#[tokio::test]
async fn a_run_waiting_for_approval_can_be_cancelled() {
    let (agent, ran) = agent(
        vec![
            calls(&[("change", json!({})), ("look", json!({}))]),
            Turn::text("never"),
        ],
        Policy::default(),
        Arc::new(Silent),
    );
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel.cancel();
        }
    });
    let started = Instant::now();
    let (_, outcome) = tokio::time::timeout(Duration::from_secs(5), run(&agent, cancel))
        .await
        .expect("the cancel stops the wait");
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    assert_eq!(outcome.stop, Stop::Cancelled);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert_eq!(
        texts(&outcome.messages[1]),
        [NOT_RUN_CANCELLED, NOT_RUN_CANCELLED],
        "both calls answered, neither run"
    );
}

#[tokio::test]
async fn a_host_answers_through_the_channel() {
    let (approver, mut pending) = approval_channel(4);
    let host = tokio::spawn(async move {
        let mut seen = Vec::new();
        while let Some(approval) = pending.recv().await {
            let path = approval.request().input["path"].as_str().unwrap_or_default().to_owned();
            match path.as_str() {
                "ok" => approval.approve(),
                "no" => approval.deny("I said no"),
                _ => drop(approval),
            }
            seen.push(path);
        }
        seen
    });
    let (agent, ran) = agent(
        vec![
            calls(&[
                ("change", json!({"path": "ok"})),
                ("change", json!({"path": "no"})),
                ("change", json!({"path": "?"})),
            ]),
            Turn::text("done"),
        ],
        Policy::default(),
        Arc::new(approver),
    );
    let (_, outcome) = run(&agent, CancellationToken::new()).await;
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert_eq!(
        texts(&outcome.messages[1]),
        [
            "ran ok",
            "denied by the user: I said no",
            "denied by the user: the approval was dropped without an answer"
        ]
    );
    drop(agent);
    assert_eq!(host.await.unwrap(), ["ok", "no", "?"]);
}
