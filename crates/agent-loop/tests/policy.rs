//! How tool calls run: read-only ones side by side, the others alone and in order; every call answered once, even
//! when the run is cancelled; transcripts repaired before they are sent.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{
    Agent, AgentOutcome, CANCELLED_WHILE_RUNNING, INTERRUPTED, NOT_RUN_CANCELLED, Stop, repair_transcript,
};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};
use tokio::time::Instant;

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// When each call started and ended, by tool name.
type Log = Arc<Mutex<Vec<(&'static str, &'static str, Instant)>>>;

/// A tool that takes `delay` and writes down when it starts and ends.
struct Probe {
    name: &'static str,
    read_only: bool,
    delay: Duration,
    log: Log,
}

impl TypedTool for Probe {
    type Args = NoArgs;

    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &'static str {
        "A probe."
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        self.log.lock().unwrap().push((self.name, "start", Instant::now()));
        tokio::time::sleep(self.delay).await;
        self.log.lock().unwrap().push((self.name, "end", Instant::now()));
        ToolOutput::text(format!("{} done", self.name))
    }
}

struct Setup {
    model: Arc<ScriptedModel>,
    agent: Agent,
    log: Log,
}

/// Tools `r1`, `r2`, `r3` (read-only) and `w` (not), each taking `delay`.
fn setup(turns: Vec<Turn>, delay: Duration, parallel: usize) -> Setup {
    let model = Arc::new(ScriptedModel::new(turns));
    let log = Log::default();
    let mut tools = ToolRegistry::new();
    for (name, read_only) in [("r1", true), ("r2", true), ("r3", true), ("w", false)] {
        tools
            .register_typed(Probe {
                name,
                read_only,
                delay,
                log: Arc::clone(&log),
            })
            .unwrap();
    }
    let agent = Agent::builder()
        .shared_model(Arc::clone(&model) as Arc<dyn Model>)
        .tools(tools)
        .parallel_tools(parallel)
        .permissions(Policy::auto())
        .build()
        .unwrap();
    Setup { model, agent, log }
}

/// A model message calling the named tools, with ids `c1`, `c2`...
fn calls(names: &[&str]) -> Turn {
    let content = names
        .iter()
        .enumerate()
        .map(|(index, name)| ContentBlock::ToolUse {
            id: format!("c{}", index + 1).into(),
            name: (*name).to_owned(),
            input: json!({}),
            provider_data: None,
        })
        .collect();
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

fn results(message: &Message) -> Vec<(String, String)> {
    message
        .tool_results()
        .map(|result| {
            let text = result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            (result.tool_use_id.to_string(), text)
        })
        .collect()
}

fn when(log: &Log, name: &str, what: &str) -> Instant {
    log.lock()
        .unwrap()
        .iter()
        .find(|(tool, event, _)| *tool == name && *event == what)
        .map(|entry| entry.2)
        .unwrap()
}

async fn run(agent: &Agent, cancel: CancellationToken) -> AgentOutcome {
    agent.run(vec![Message::user("go")], cancel).await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn read_only_calls_run_together_and_the_others_alone_in_order() {
    let s = setup(
        vec![calls(&["r1", "r2", "w", "r3"]), Turn::text("done")],
        Duration::from_secs(1),
        8,
    );
    let started = Instant::now();
    let outcome = run(&s.agent, CancellationToken::new()).await;
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(3),
        "r1 and r2 together, then w, then r3"
    );

    assert!(
        when(&s.log, "r2", "start") < when(&s.log, "r1", "end"),
        "r1 and r2 overlap"
    );
    assert!(when(&s.log, "w", "start") >= when(&s.log, "r1", "end").max(when(&s.log, "r2", "end")));
    assert!(when(&s.log, "r3", "start") >= when(&s.log, "w", "end"));
    assert_eq!(
        results(&outcome.messages[1]),
        [
            ("c1".into(), "r1 done".into()),
            ("c2".into(), "r2 done".into()),
            ("c3".into(), "w done".into()),
            ("c4".into(), "r3 done".into())
        ],
        "results keep the calls' order"
    );
}

#[tokio::test(start_paused = true)]
async fn one_call_at_a_time_when_asked() {
    let s = setup(
        vec![calls(&["r1", "r2", "w", "r3"]), Turn::text("done")],
        Duration::from_secs(1),
        1,
    );
    let started = Instant::now();
    run(&s.agent, CancellationToken::new()).await;
    assert_eq!(started.elapsed(), Duration::from_secs(4));
}

#[tokio::test(start_paused = true)]
async fn cancelled_while_tools_run_every_call_still_has_a_result() {
    let s = setup(
        vec![calls(&["r1", "r2", "w"]), Turn::text("never")],
        Duration::from_secs(10),
        8,
    );
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancel.cancel();
        }
    });
    let started = Instant::now();
    let outcome = run(&s.agent, cancel).await;
    assert_eq!(outcome.stop, Stop::Cancelled);
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(1),
        "the running calls stop at once"
    );
    assert_eq!(
        results(&outcome.messages[1]),
        [
            ("c1".into(), CANCELLED_WHILE_RUNNING.into()),
            ("c2".into(), CANCELLED_WHILE_RUNNING.into()),
            ("c3".into(), NOT_RUN_CANCELLED.into()),
        ]
    );
    assert_eq!(
        outcome.messages.len(),
        2,
        "the call and its results: a valid transcript"
    );
    assert_eq!(s.model.remaining(), 1, "the model is not called again");
}

#[tokio::test(start_paused = true)]
async fn cancelled_during_a_model_call_the_partial_message_is_dropped() {
    let slow = Turn::new()
        .event(Event::TextDelta { text: "Let me".into() })
        .delay(Duration::from_secs(10))
        .event(Event::MessageFinished {
            message: Message::assistant("Let me think"),
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        });
    let s = setup(vec![slow], Duration::ZERO, 8);
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancel.cancel();
        }
    });
    let outcome = run(&s.agent, cancel).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Cancelled, 1));
    assert!(outcome.messages.is_empty());
}

#[tokio::test]
async fn cancelled_before_it_starts_the_model_is_not_called() {
    let s = setup(vec![Turn::text("unused")], Duration::ZERO, 8);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let outcome = run(&s.agent, cancel).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Cancelled, 0));
    assert!(s.model.requests().is_empty());
}

// ---- Transcript repair ----

fn call(id: &str) -> ContentBlock {
    ContentBlock::ToolUse {
        id: id.into(),
        name: "w".into(),
        input: json!({}),
        provider_data: None,
    }
}

fn assistant(blocks: Vec<ContentBlock>) -> Message {
    Message::new(Role::Assistant, blocks)
}

fn user(blocks: Vec<ContentBlock>) -> Message {
    Message::new(Role::User, blocks)
}

#[test]
fn a_valid_transcript_is_unchanged() {
    let valid = vec![
        Message::user("go"),
        assistant(vec![ContentBlock::text("ok"), call("c1"), call("c2")]),
        user(vec![
            ContentBlock::tool_result("c1", "a"),
            ContentBlock::tool_result("c2", "b"),
        ]),
        Message::assistant("done"),
        Message::user("thanks"),
    ];
    assert_eq!(repair_transcript(valid.clone()), valid);
}

#[test]
fn missing_results_are_added_where_providers_expect_them() {
    // The run stopped right after the model asked for tools.
    let repaired = repair_transcript(vec![Message::user("go"), assistant(vec![call("c1")])]);
    assert_eq!(repaired[2], user(vec![ContentBlock::tool_error("c1", INTERRUPTED)]));

    // One result was saved, the other not, and the user wrote again: the missing one goes first.
    let repaired = repair_transcript(vec![
        assistant(vec![call("c1"), call("c2")]),
        user(vec![
            ContentBlock::tool_result("c2", "b"),
            ContentBlock::text("continue"),
        ]),
    ]);
    assert_eq!(
        repaired[1],
        user(vec![
            ContentBlock::tool_error("c1", INTERRUPTED),
            ContentBlock::tool_result("c2", "b"),
            ContentBlock::text("continue")
        ])
    );

    // Two assistant messages in a row: the first one's calls are answered between them.
    let repaired = repair_transcript(vec![assistant(vec![call("c1")]), assistant(vec![call("c2")])]);
    assert_eq!(repaired.len(), 4);
    assert_eq!(repaired[1], user(vec![ContentBlock::tool_error("c1", INTERRUPTED)]));
    assert_eq!(repaired[3], user(vec![ContentBlock::tool_error("c2", INTERRUPTED)]));
}

#[test]
fn results_that_answer_no_call_are_removed() {
    let repaired = repair_transcript(vec![
        Message::user("go"),
        user(vec![ContentBlock::tool_result("ghost", "x")]),
        assistant(vec![call("c1")]),
        user(vec![
            ContentBlock::tool_result("c1", "a"),
            ContentBlock::tool_result("c1", "again"),
        ]),
        user(vec![ContentBlock::tool_result("c1", "late"), ContentBlock::text("hi")]),
    ]);
    assert_eq!(
        repaired,
        [
            Message::user("go"),
            assistant(vec![call("c1")]),
            user(vec![ContentBlock::tool_result("c1", "a")]),
            user(vec![ContentBlock::text("hi")]),
        ]
    );
}

#[tokio::test]
async fn a_run_sends_the_repaired_history() {
    let s = setup(vec![Turn::text("ok")], Duration::ZERO, 8);
    let history = vec![
        Message::user("go"),
        assistant(vec![call("c0")]),
        Message::user("continue"),
    ];
    s.agent.run(history, CancellationToken::new()).await.unwrap();
    let sent = &s.model.requests()[0].messages;
    assert_eq!(
        sent[2],
        user(vec![
            ContentBlock::tool_error("c0", INTERRUPTED),
            ContentBlock::text("continue")
        ])
    );
}
