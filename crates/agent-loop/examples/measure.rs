//! Offline measurements of the agent: start time, memory, the cost of an event and of a tool call. Run it in release:
//!
//! ```sh
//! cargo run --release -p seshat-agent-loop --example measure
//! ```
//!
//! The model is the scripted one, so the numbers are the library's own cost, with no network in them.

// A measuring program: printing is its job.
#![allow(clippy::print_stdout, clippy::unwrap_used, clippy::cast_precision_loss)]

use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, Limits};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Event, Message, Role, StopReason, Usage};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn};
use seshat_tools_files::fs;

const DELTAS: usize = 100_000;
const TOOL_TURNS: usize = 1000;

/// Arguments of `echo`.
#[derive(Deserialize, JsonSchema)]
struct EchoArgs {
    /// The text to give back.
    text: String,
}

/// The cheapest tool there is.
struct Echo;

impl TypedTool for Echo {
    type Args = EchoArgs;

    fn name(&self) -> &'static str {
        "echo"
    }

    fn description(&self) -> &'static str {
        "Gives its text back."
    }

    async fn run(&self, args: EchoArgs, _ctx: &ToolContext) -> ToolOutput {
        ToolOutput::text(args.text)
    }
}

/// A model that calls `echo` for `turns` turns, then answers, and keeps nothing of the requests.
struct ToolLoop {
    turns: usize,
    calls: AtomicUsize,
}

impl Model for ToolLoop {
    fn stream(&self, _request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        let message = if call < self.turns {
            let input = json!({"text": "x"});
            Message::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: format!("c{call}").into(),
                    name: "echo".into(),
                    input,
                    provider_data: None,
                }],
            )
        } else {
            Message::assistant("done")
        };
        let stop_reason = if call < self.turns {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        };
        Box::pin(futures_util::stream::iter([Ok(Event::MessageFinished {
            message,
            stop_reason,
            usage: Usage::default(),
        })]))
    }
}

fn resident_mib() -> f64 {
    memory_stats::memory_stats().map_or(f64::NAN, |stats| stats.physical_mem as f64 / (1024.0 * 1024.0))
}

/// One turn streaming `DELTAS` text deltas of 10 bytes, then its finished message.
fn chatty_turn() -> Turn {
    let mut turn = Turn::new();
    for _ in 0..DELTAS {
        turn = turn.event(Event::TextDelta {
            text: "0123456789".into(),
        });
    }
    turn.event(Event::MessageFinished {
        message: Message::assistant("done"),
        stop_reason: StopReason::EndTurn,
        usage: Usage::default(),
    })
}

fn per_item(total: Duration, count: usize) -> String {
    format!("{:.0} ns", total.as_nanos() as f64 / count as f64)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    println!("resident memory at start: {:.1} MiB", resident_mib());

    // Start: an agent with the five file tools (their schemas are generated here).
    let started = Instant::now();
    let mut tools = ToolRegistry::new();
    fs::register_all(&mut tools).unwrap();
    let agent = Agent::builder()
        .model(ScriptedModel::new([Turn::text("hi")]))
        .tools(tools)
        .build()
        .unwrap();
    let built = started.elapsed();
    let outcome = agent
        .run(vec![Message::user("hi")], CancellationToken::new())
        .await
        .unwrap();
    println!(
        "build an agent with the file tools: {built:?}; first run (one turn): {:?}",
        started.elapsed().saturating_sub(built)
    );
    black_box(outcome);
    println!(
        "resident memory at rest, one agent built and run: {:.1} MiB",
        resident_mib()
    );

    // The bare model stream, as the baseline.
    let model = ScriptedModel::new([chatty_turn()]);
    let request = ModelRequest::new(vec![Message::user("go")]);
    let started = Instant::now();
    let mut stream = model.stream(&request, CancellationToken::new());
    let mut count = 0;
    while let Some(event) = stream.next().await {
        black_box(event.unwrap());
        count += 1;
    }
    let bare = started.elapsed();
    println!(
        "bare model stream: {count} events in {bare:?}, {} per event",
        per_item(bare, count)
    );

    // The same stream through the agent.
    let agent = Agent::builder()
        .model(ScriptedModel::new([chatty_turn()]))
        .build()
        .unwrap();
    let started = Instant::now();
    let mut stream = agent.stream(vec![Message::user("go")], CancellationToken::new());
    let mut count = 0;
    while let Some(event) = stream.next().await {
        black_box(event.unwrap());
        count += 1;
    }
    let through = started.elapsed();
    println!(
        "through the agent: {count} events in {through:?}, {} per event, so {} added per event",
        per_item(through, count),
        per_item(through.saturating_sub(bare), count)
    );
    println!("resident memory after the event runs: {:.1} MiB", resident_mib());

    // Tool calls: every turn calls `echo`, the last one answers. `ScriptedModel` keeps a copy of every request it
    // gets, which grows with the square of the turns, so a model that keeps nothing measures the agent alone.
    let model: Arc<dyn Model> = Arc::new(ToolLoop {
        turns: TOOL_TURNS,
        calls: AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register_typed(Echo).unwrap();
    let max_turns = u32::try_from(TOOL_TURNS + 1).unwrap();
    let agent = Agent::builder()
        .shared_model(model)
        .permissions(Policy::auto())
        .tools(tools)
        .limits(Limits::default().with_max_turns(max_turns))
        .build()
        .unwrap();
    let started = Instant::now();
    let mut stream = agent.stream(vec![Message::user("go")], CancellationToken::new());
    let mut messages = 0;
    while let Some(event) = stream.next().await {
        if let AgentEvent::Done(outcome) = event.unwrap() {
            messages = outcome.messages.len();
        }
    }
    let elapsed = started.elapsed();
    println!(
        "{TOOL_TURNS} turns with one tool call each: {elapsed:?}, {} per turn (model turn, tool call, results), {messages} messages",
        per_item(elapsed, TOOL_TURNS)
    );
    println!("resident memory after the tool run: {:.1} MiB", resident_mib());
}
