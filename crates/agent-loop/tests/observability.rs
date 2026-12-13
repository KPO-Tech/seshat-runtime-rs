//! Spans for runs, model calls and tool calls, read by a recording subscriber; and the cost of a run.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::json;
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentOutcome, Stop};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_types::{ContentBlock, Cost, ErrorKind, Event, Message, Price, Role, StopReason, ToolSpec, Usage};
use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

/// One span as recorded: its name, its parent's name, its fields as text.
#[derive(Clone, Debug, Default)]
struct Recorded {
    name: String,
    parent: Option<String>,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<BTreeMap<u64, Recorded>>>);

struct Fields<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::Layer<S> for Recorder {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let parent = ctx
            .span(id)
            .and_then(|span| span.parent())
            .map(|parent| parent.name().to_owned());
        let mut recorded = Recorded {
            name: attrs.metadata().name().to_owned(),
            parent,
            fields: BTreeMap::new(),
        };
        attrs.record(&mut Fields(&mut recorded.fields));
        self.0.lock().unwrap().insert(id.into_u64(), recorded);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        if let Some(recorded) = self.0.lock().unwrap().get_mut(&id.into_u64()) {
            values.record(&mut Fields(&mut recorded.fields));
        }
    }
}

impl Recorder {
    fn spans(&self, name: &str) -> Vec<Recorded> {
        self.0
            .lock()
            .unwrap()
            .values()
            .filter(|span| span.name == name)
            .cloned()
            .collect()
    }
}

/// Runs `agent` on "go" with the recorder as the subscriber.
fn run_recorded(agent: &Agent) -> (AgentOutcome, Recorder) {
    let recorder = Recorder::default();
    let subscriber = tracing_subscriber::registry().with(recorder.clone());
    let outcome = tracing::subscriber::with_default(subscriber, || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(agent.run(vec![Message::user("go")], CancellationToken::new()))
            .unwrap()
    });
    (outcome, recorder)
}

/// A tool that answers with a secret it was given.
struct Echo(ToolSpec);

impl Tool for Echo {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call<'a>(&'a self, input: serde_json::Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(std::future::ready(ToolOutput::text(format!("echo {input}"))))
    }

    fn read_only(&self) -> bool {
        true
    }
}

fn usage(input: u64, output: u64) -> Usage {
    Usage {
        input_tokens: input,
        output_tokens: output,
        ..Usage::default()
    }
}

/// A turn calling `echo` with a secret, costing `tokens`.
fn call_turn(tokens: Usage) -> Turn {
    let message = Message::new(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "c1".into(),
            name: "echo".into(),
            input: json!({"token": "sk-very-secret"}),
            provider_data: None,
        }],
    );
    Turn::new().event(Event::MessageFinished {
        message,
        stop_reason: StopReason::ToolUse,
        usage: tokens,
    })
}

fn answer_turn(tokens: Usage) -> Turn {
    Turn::new().event(Event::MessageFinished {
        message: Message::assistant("done"),
        stop_reason: StopReason::EndTurn,
        usage: tokens,
    })
}

fn agent(turns: Vec<Turn>, price: Option<Price>) -> Agent {
    let mut tools = ToolRegistry::new();
    tools
        .register(Arc::new(Echo(ToolSpec::new(
            "echo",
            "Echoes.",
            json!({"type": "object"}),
        ))))
        .unwrap();
    let builder = Agent::builder()
        .model(ScriptedModel::new(turns))
        .tools(tools)
        .permissions(Policy::auto());
    match price {
        Some(price) => builder.price(price),
        None => builder,
    }
    .build()
    .unwrap()
}

#[test]
fn a_run_has_spans_for_itself_its_model_calls_and_its_tools() {
    let turns = vec![call_turn(usage(100, 10)), answer_turn(usage(150, 5))];
    let (outcome, recorder) = run_recorded(&agent(turns, Some(Price::new(2.0, 10.0))));
    assert_eq!(outcome.stop, Stop::Finished);

    let runs = recorder.spans("seshat.agent.run");
    assert_eq!(runs.len(), 1);
    let run = &runs[0].fields;
    assert_eq!(run["depth"], "0");
    assert_eq!(run["turns"], "2");
    assert_eq!(run["stop"], "Finished");
    assert_eq!(
        (run["input_tokens"].as_str(), run["output_tokens"].as_str()),
        ("250", "15")
    );
    assert_eq!(run["cost_usd"], "0.00065", "250 × $2 + 15 × $10 per million");

    let calls = recorder.spans("seshat.model.call");
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| call.parent.as_deref() == Some("seshat.agent.run"))
    );
    let turns: Vec<&str> = calls.iter().map(|call| call.fields["turn"].as_str()).collect();
    assert_eq!(turns, ["1", "2"]);
    assert_eq!(calls[0].fields["stop_reason"], "ToolUse");
    assert_eq!(calls[1].fields["input_tokens"], "150");

    let tools = recorder.spans("seshat.tool.call");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].parent.as_deref(), Some("seshat.agent.run"));
    assert_eq!(
        (tools[0].fields["tool"].as_str(), tools[0].fields["is_error"].as_str()),
        ("echo", "false")
    );

    let everything = format!("{:?}", recorder.0.lock().unwrap());
    assert!(
        !everything.contains("sk-very-secret"),
        "no tool input or output in a span: {everything}"
    );
}

#[test]
fn a_failed_model_call_says_so_on_its_span() {
    // A failure that is not passing: an unavailable provider is made again before the run fails (see loop.rs).
    let turns = vec![Turn::new().error(ErrorKind::Auth, "bad key")];
    let (outcome, recorder) = run_recorded(&agent(turns, None));
    assert_eq!(outcome.stop, Stop::Failed(ErrorKind::Auth));
    let calls = recorder.spans("seshat.model.call");
    assert_eq!(calls[0].fields["error"], "authentication failed");
    assert!(
        !recorder.spans("seshat.agent.run")[0].fields.contains_key("cost_usd"),
        "no price, no cost"
    );
}

#[tokio::test]
async fn the_outcome_carries_the_cost_when_the_agent_has_a_price() {
    let price = Price::new(3.0, 15.0).with_cache(0.3, 3.75);
    let tokens = Usage {
        input_tokens: 1_000,
        output_tokens: 2_000,
        cache_read_tokens: 10_000,
        cache_write_tokens: 1_000,
    };
    let priced = agent(vec![answer_turn(tokens)], Some(price));
    let outcome = priced
        .run(vec![Message::user("go")], CancellationToken::new())
        .await
        .unwrap();
    // 3 000 + 30 000 + 3 000 + 3 750 micro-dollars.
    assert_eq!(outcome.cost, Some(Cost::from_micro_usd(39_750)));
    let unpriced = agent(vec![answer_turn(tokens)], None);
    assert_eq!(
        unpriced
            .run(vec![Message::user("go")], CancellationToken::new())
            .await
            .unwrap()
            .cost,
        None
    );
}
