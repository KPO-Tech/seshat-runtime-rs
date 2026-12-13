//! Failures and cancellation: model errors become outcomes with their kind and the transcript so far, and a cancel
//! stops a run at once wherever it is. The stop time is measured in real time.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, Stop};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ErrorKind, Event, Message};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn};

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A tool that runs for a minute and ignores its cancel token.
struct Stubborn;

impl TypedTool for Stubborn {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "stubborn"
    }

    fn description(&self) -> &'static str {
        "Takes a minute."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        tokio::time::sleep(Duration::from_mins(1)).await;
        ToolOutput::text("done")
    }
}

/// A model whose stream never yields and never looks at its cancel token.
struct Deaf;

impl Model for Deaf {
    fn stream(&self, _request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        Box::pin(stream::pending())
    }
}

fn agent(model: impl Model + 'static) -> Agent {
    let mut tools = ToolRegistry::new();
    tools.register_typed(Stubborn).unwrap();
    Agent::builder()
        .model(model)
        .tools(tools)
        .permissions(Policy::auto())
        // These tests are about how a failure ends a run: a passing one is not made again here (see loop.rs).
        .limits(seshat_agent_loop::Limits::default().with_stream_retries(0, std::time::Duration::ZERO))
        .build()
        .unwrap()
}

fn ask() -> Vec<Message> {
    vec![Message::user("go")]
}

async fn steps_and_outcome(agent: &Agent, cancel: CancellationToken) -> (Vec<Event>, AgentOutcome) {
    let mut stream = agent.stream(ask(), cancel);
    let mut steps = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Step(step) => steps.push(step),
            AgentEvent::Done(outcome) => return (steps, outcome),
            // The size of each request: what the context tests check.
            AgentEvent::ModelCall { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    panic!("no Done");
}

#[tokio::test]
async fn each_kind_of_model_failure_is_an_outcome() {
    for kind in [
        ErrorKind::Auth,
        ErrorKind::ContextTooLong,
        ErrorKind::Unavailable,
        ErrorKind::Refused,
        ErrorKind::Provider,
    ] {
        let outcome = agent(ScriptedModel::new([Turn::new().error(kind, "it broke")]))
            .run(ask(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(outcome.stop, Stop::Failed(kind));
        assert_eq!(outcome.error.as_deref(), Some("it broke"));
    }
}

#[tokio::test]
async fn a_failure_keeps_the_transcript_so_far_and_drops_the_cut_message() {
    let model = ScriptedModel::new([
        Turn::tool_call("c1", "missing", json!({})),
        Turn::new()
            .event(Event::TextDelta {
                text: "Half an ans".into(),
            })
            .error(ErrorKind::Unavailable, "overloaded"),
    ]);
    let (steps, outcome) = steps_and_outcome(&agent(model), CancellationToken::new()).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Failed(ErrorKind::Unavailable), 2));
    assert_eq!(
        outcome.messages.len(),
        2,
        "the first call and its result; the cut answer is not kept"
    );
    assert_eq!(outcome.messages[1].tool_results().count(), 1);
    assert!(
        steps.contains(&Event::TextDelta {
            text: "Half an ans".into()
        }),
        "but it was streamed"
    );
}

#[tokio::test]
async fn a_model_that_ignores_its_token_is_stopped_anyway() {
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel.cancel();
        }
    });
    let outcome = tokio::time::timeout(Duration::from_secs(5), agent(Deaf).run(ask(), cancel))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((outcome.stop, outcome.turns), (Stop::Cancelled, 1));
}

/// Cancels a run once it is busy, and returns the time from `cancel()` to `Done(Cancelled)`.
async fn stop_time(agent: &Agent) -> Duration {
    let cancel = CancellationToken::new();
    let mut stream = agent.stream(ask(), cancel.clone());
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let at = Instant::now();
        cancel.cancel();
        at
    });
    let mut done = None;
    while let Some(event) = stream.next().await {
        if let AgentEvent::Done(outcome) = event.unwrap() {
            assert_eq!(outcome.stop, Stop::Cancelled);
            done = Some(Instant::now());
        }
    }
    done.unwrap() - canceller.await.unwrap()
}

#[tokio::test]
async fn stop_time_is_bounded_wherever_the_run_is() {
    let busy_model = || {
        agent(ScriptedModel::new([Turn::new()
            .delay(Duration::from_mins(1))
            .event(Event::TextDelta { text: "late".into() })]))
    };
    let busy_tool = || agent(ScriptedModel::new([Turn::tool_call("c1", "stubborn", json!({}))]));
    for (case, make) in [
        ("during a model call", &busy_model as &dyn Fn() -> Agent),
        ("during a tool that ignores its token", &busy_tool),
        ("during a model that ignores its token", &|| agent(Deaf)),
    ] {
        let mut worst = Duration::ZERO;
        for _ in 0..20 {
            worst = worst.max(stop_time(&make()).await);
        }
        eprintln!("stop time {case}: at most {worst:?} over 20 runs");
        assert!(worst < Duration::from_millis(100), "{case}: {worst:?}");
    }
}
