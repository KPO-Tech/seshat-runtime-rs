//! The agent loop against the scripted model: what it sends, what it runs, when it stops.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, Limits, Stop};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, ErrorKind, Event, Message, Role, StopReason, ToolResultContent, Usage};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};

/// Arguments of `add`.
#[derive(Deserialize, JsonSchema)]
struct AddArgs {
    a: i64,
    b: i64,
}

/// Adds two numbers, and counts its calls.
#[derive(Default)]
struct Add {
    calls: Arc<AtomicUsize>,
}

impl TypedTool for Add {
    type Args = AddArgs;

    fn name(&self) -> &'static str {
        "add"
    }

    fn description(&self) -> &'static str {
        "Adds two integers."
    }

    async fn run(&self, args: AddArgs, _ctx: &ToolContext) -> ToolOutput {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text((args.a + args.b).to_string())
    }
}

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// Always fails.
struct Fail;

impl TypedTool for Fail {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "fail"
    }

    fn description(&self) -> &'static str {
        "Always fails."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        ToolOutput::error("the disk is full")
    }
}

struct Setup {
    model: Arc<ScriptedModel>,
    agent: Agent,
    add_calls: Arc<AtomicUsize>,
}

fn setup(turns: Vec<Turn>, limits: Limits) -> Setup {
    let model = Arc::new(ScriptedModel::new(turns));
    let add = Add::default();
    let add_calls = Arc::clone(&add.calls);
    let mut tools = ToolRegistry::new();
    tools.register_typed(add).unwrap();
    tools.register_typed(Fail).unwrap();
    let agent = Agent::builder()
        .shared_model(Arc::clone(&model) as Arc<dyn Model>)
        .instructions("You add numbers.")
        .tools(tools)
        .limits(limits)
        .permissions(Policy::auto())
        .build()
        .unwrap();
    Setup {
        model,
        agent,
        add_calls,
    }
}

fn ask() -> Vec<Message> {
    vec![Message::user("What is 2 + 3?")]
}

/// Every event of a run, and its outcome.
/// How many times the run said it made a model call again.
async fn retries_of(agent: &Agent) -> (usize, AgentOutcome) {
    let mut stream = agent.stream(ask(), CancellationToken::new());
    let mut retries = 0;
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Retrying { attempt, .. } => {
                retries += 1;
                assert_eq!(attempt as usize, retries);
            }
            AgentEvent::Done(outcome) => return (retries, outcome),
            _ => {}
        }
    }
    panic!("the run ended without Done");
}

async fn collect(agent: &Agent) -> (Vec<Event>, AgentOutcome) {
    let mut stream = agent.stream(ask(), CancellationToken::new());
    let mut steps = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Step(step) => steps.push(step),
            AgentEvent::Done(outcome) => {
                assert!(stream.next().await.is_none(), "Done is the last event");
                return (steps, outcome);
            }
            // The size of each request: checked by its own test below.
            AgentEvent::ModelCall { .. } | AgentEvent::Retrying { .. } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
    panic!("the run ended without Done");
}

/// Each model call is announced with its request's size, before its first event: the whole request estimated before
/// any call has answered, then the size the provider reported for the last call plus the messages added since.
#[tokio::test]
async fn each_model_call_is_announced_with_its_size_first() {
    let reported = Usage {
        input_tokens: 1_000,
        output_tokens: 50,
        cache_read_tokens: 200,
        cache_write_tokens: 0,
    };
    let Setup { model, agent, .. } = setup(
        vec![
            calls(&[("c1", "add", json!({"a": 2, "b": 3}))], reported),
            Turn::text("5"),
        ],
        Limits::default(),
    );
    let mut stream = agent.stream(ask(), CancellationToken::new());
    let mut seen = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::ModelCall { estimated_tokens } => seen.push(format!("call {estimated_tokens}")),
            AgentEvent::Step(Event::MessageFinished { .. }) => seen.push("finished".to_owned()),
            AgentEvent::Done(_) => break,
            _ => {}
        }
    }
    let requests = model.requests();
    let first = seshat_agent_loop::context::estimate_request(&requests[0]);
    // The second request is the first's messages, the call (its size reported: 1,250) and the tool's result.
    let added = seshat_agent_loop::context::estimate_tokens(requests[1].messages.last().unwrap());
    assert_eq!(
        seen,
        [
            format!("call {first}"),
            "finished".to_owned(),
            format!("call {}", 1_250 + added),
            "finished".to_owned()
        ]
    );
}

/// A model message asking for several tool calls at once.
fn calls(calls: &[(&str, &str, Value)], usage: Usage) -> Turn {
    let content = calls
        .iter()
        .map(|(id, name, input)| ContentBlock::ToolUse {
            id: (*id).into(),
            name: (*name).to_owned(),
            input: input.clone(),
            provider_data: None,
        })
        .collect();
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage,
    })
}

/// The tool results of a user message: (id, text, `is_error`).
fn results(message: &Message) -> Vec<(String, String, bool)> {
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
            (result.tool_use_id.to_string(), text, result.is_error)
        })
        .collect()
}

/// Every tool call of `messages` has exactly one result, in the next message.
fn assert_paired(messages: &[Message]) {
    for (index, message) in messages.iter().enumerate() {
        let asked: Vec<String> = message.tool_uses().map(|call| call.id.to_string()).collect();
        if asked.is_empty() {
            continue;
        }
        let answered: Vec<String> = messages
            .get(index + 1)
            .map(results)
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.0)
            .collect();
        assert_eq!(asked, answered, "the calls of message {index} and their results");
    }
}

#[tokio::test]
async fn no_tool_one_turn() {
    let s = setup(vec![Turn::text("Hello!")], Limits::default());
    let (steps, outcome) = collect(&s.agent).await;
    assert_eq!(steps[0], Event::TextDelta { text: "Hello!".into() });
    assert!(matches!(steps[1], Event::MessageFinished { .. }));
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 1));
    assert_eq!(outcome.messages, [Message::assistant("Hello!")]);
    assert_eq!(outcome.final_text(), "Hello!");

    let request = &s.model.requests()[0];
    assert_eq!(request.system.as_deref(), Some("You add numbers."));
    assert_eq!(
        request.tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(),
        ["add", "fail"]
    );
    assert_eq!(request.messages, ask());
}

#[tokio::test]
async fn one_tool_then_the_answer() {
    let s = setup(
        vec![
            Turn::tool_call("c1", "add", json!({"a": 2, "b": 3})),
            Turn::text("It is 5."),
        ],
        Limits::default(),
    );
    let (steps, outcome) = collect(&s.agent).await;
    assert!(steps.contains(&Event::ToolResult {
        tool_use_id: "c1".into(),
        content: vec![ToolResultContent::Text { text: "5".into() }],
        is_error: false,
    }));
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 2));
    assert_eq!(outcome.messages.len(), 3, "the call, its result, the answer");
    assert_eq!(
        results(&outcome.messages[1]),
        [("c1".to_owned(), "5".to_owned(), false)]
    );
    assert_eq!(outcome.final_text(), "It is 5.");
    assert_eq!(s.add_calls.load(Ordering::SeqCst), 1);

    // The second call carries the whole conversation, the tool result last.
    let second = &s.model.requests()[1];
    assert_eq!(second.messages.len(), 3);
    assert_eq!(second.messages[2], outcome.messages[1]);
}

#[tokio::test]
async fn several_tools_in_one_message_are_answered_in_order() {
    let turn = calls(
        &[
            ("c1", "add", json!({"a": 1, "b": 1})),
            ("c2", "add", json!({"a": 10, "b": 5})),
            ("c3", "add", json!({"a": 0, "b": 0})),
        ],
        Usage::default(),
    );
    let s = setup(vec![turn, Turn::text("Done.")], Limits::default());
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!(
        results(&outcome.messages[1]),
        [
            ("c1".into(), "2".into(), false),
            ("c2".into(), "15".into(), false),
            ("c3".into(), "0".into(), false)
        ]
    );
    assert_paired(&outcome.messages);
}

#[tokio::test]
async fn a_failing_tool_is_reported_to_the_model_and_the_run_goes_on() {
    let turn = calls(
        &[
            ("c1", "fail", json!({})),
            ("c2", "missing_tool", json!({})),
            ("c3", "add", json!({"a": "x"})),
        ],
        Usage::default(),
    );
    let s = setup(vec![turn, Turn::text("Sorry, it failed.")], Limits::default());
    let (_, outcome) = collect(&s.agent).await;
    let got = results(&outcome.messages[1]);
    assert_eq!(got[0], ("c1".into(), "the disk is full".into(), true));
    assert!(got[1].1.starts_with("there is no tool named `missing_tool`") && got[1].2);
    assert!(got[2].1.starts_with("invalid arguments for `add`") && got[2].2);
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(
        s.model.requests()[1].messages[2],
        outcome.messages[1],
        "the model saw the errors"
    );
}

#[tokio::test]
async fn a_run_at_its_limit_goes_on_with_a_note_of_the_host_as_often_as_allowed_then_wraps_up() {
    let mut turns: Vec<Turn> = (0..4)
        .map(|n| Turn::tool_call(format!("c{n}"), "add", json!({"a": n, "b": 1})))
        .collect();
    turns.push(Turn::text("Here is where I got."));
    turns.push(Turn::text("never"));
    let s = setup(turns, Limits::default().with_max_turns(2).with_continuations(1));
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!(
        (outcome.stop, outcome.turns),
        (Stop::MaxTurns, 4),
        "twice the limit, then the wrap-up"
    );
    assert_eq!(s.add_calls.load(Ordering::SeqCst), 4, "the work went on");
    assert_eq!(outcome.final_text(), "Here is where I got.");
    // What the host added is its own: the page draws none of it as the person's.
    let added: Vec<_> = outcome
        .messages
        .iter()
        .filter(|m| m.text().contains("many model calls") || m.text().contains("limit on model calls"))
        .collect();
    assert_eq!(added.len(), 2);
    assert!(added.iter().all(|m| seshat_agent_loop::is_host_note(m)));
}

#[tokio::test]
async fn the_turn_limit_stops_a_model_that_keeps_calling_tools_but_lets_it_say_what_it_did() {
    let mut turns: Vec<Turn> = (0..3)
        .map(|n| Turn::tool_call(format!("c{n}"), "add", json!({"a": n, "b": 1})))
        .collect();
    turns.push(Turn::text("I added three pairs; the rest is for next time."));
    turns.push(Turn::text("never"));
    let s = setup(turns, Limits::default().with_max_turns(3));
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::MaxTurns, 3));
    assert_eq!(s.model.remaining(), 1, "one more call, to answer, and no other");
    assert_eq!(s.add_calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        outcome.final_text(),
        "I added three pairs; the rest is for next time.",
        "the person is told something"
    );
    let last = s.model.requests().pop().unwrap();
    assert!(last.tools.is_empty(), "that call has no tools to call");
    assert!(
        last.messages.last().unwrap().text().contains("limit on model calls"),
        "and is told why"
    );
    assert_eq!(outcome.messages.last().unwrap().role, Role::Assistant);
}

#[tokio::test]
async fn a_model_that_calls_a_tool_anyway_in_its_last_call_ends_with_every_call_answered() {
    let turns: Vec<Turn> = (0..4)
        .map(|n| Turn::tool_call(format!("c{n}"), "add", json!({"a": n, "b": 1})))
        .collect();
    let s = setup(turns, Limits::default().with_max_turns(3));
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!(outcome.stop, Stop::MaxTurns);
    assert_eq!(s.add_calls.load(Ordering::SeqCst), 3, "the fourth call is not run");
    let last = outcome.messages.last().unwrap();
    assert_eq!(
        last.role,
        Role::User,
        "its result is in the transcript, so the transcript is valid"
    );
    assert!(
        last.content.iter().any(|block| matches!(
            block,
            ContentBlock::ToolResult { content, is_error: true, .. } if format!("{content:?}").contains("limit on model calls")
        )),
        "{last:?}"
    );
}

#[tokio::test]
async fn a_spent_token_budget_stops_without_running_the_asked_tools() {
    let usage = Usage {
        input_tokens: 80,
        output_tokens: 30,
        ..Usage::default()
    };
    let s = setup(
        vec![calls(&[("c1", "add", json!({"a": 1, "b": 2}))], usage)],
        Limits::default().with_max_tokens(100),
    );
    let (steps, outcome) = collect(&s.agent).await;
    assert_eq!(outcome.stop, Stop::TokenBudget);
    assert_eq!(outcome.usage.total_tokens(), 110);
    assert_eq!(s.add_calls.load(Ordering::SeqCst), 0, "the tool was not run");
    assert_eq!(
        results(&outcome.messages[1]),
        [("c1".into(), "not run: the run's token budget is spent".into(), true)]
    );
    assert!(
        steps
            .iter()
            .any(|step| matches!(step, Event::ToolResult { is_error: true, .. }))
    );
    assert_paired(&outcome.messages);
}

#[tokio::test(start_paused = true)]
async fn the_time_limit_is_checked_before_each_model_call() {
    let slow = Turn::new()
        .delay(Duration::from_secs(10))
        .event(Event::MessageFinished {
            message: Message::new(
                Role::Assistant,
                vec![ContentBlock::ToolUse {
                    id: "c1".into(),
                    name: "add".into(),
                    input: json!({"a": 1, "b": 1}),
                    provider_data: None,
                }],
            ),
            stop_reason: StopReason::ToolUse,
            usage: Usage::default(),
        });
    let s = setup(
        vec![slow, Turn::text("never")],
        Limits::default().with_max_duration(Duration::from_secs(5)),
    );
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::TimeLimit, 1));
    assert_eq!(s.model.remaining(), 1);
    assert_paired(&outcome.messages);
}

#[tokio::test]
async fn stop_reasons_without_tools_say_why_the_run_ended() {
    for (reason, stop) in [
        (StopReason::EndTurn, Stop::Finished),
        (StopReason::StopSequence, Stop::Finished),
        (StopReason::MaxTokens, Stop::OutputLimit),
        (StopReason::Refusal, Stop::Refused),
    ] {
        let turn = Turn::new().event(Event::MessageFinished {
            message: Message::assistant("..."),
            stop_reason: reason,
            usage: Usage::default(),
        });
        // No recovery here: a cut answer stops the run when the run may not resume.
        let s = setup(vec![turn], Limits::default().with_output_recoveries(0));
        assert_eq!(collect(&s.agent).await.1.stop, stop, "{reason:?}");
    }
}

fn cut(text: &str) -> Turn {
    Turn::new().event(Event::MessageFinished {
        message: Message::assistant(text),
        stop_reason: StopReason::MaxTokens,
        usage: Usage::default(),
    })
}

#[tokio::test]
async fn an_answer_cut_at_the_output_limit_is_resumed_and_the_run_goes_on() {
    let s = setup(
        vec![cut("The first half, "), cut("then more, "), Turn::text("and the end.")],
        Limits::default(),
    );
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 3));
    // Each cut answer is followed by the instruction to resume, so the turns alternate and the model knows where it was.
    let roles: Vec<Role> = outcome.messages.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [
            Role::Assistant,
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant
        ]
    );
    assert!(outcome.messages[1].text().contains("Resume directly"));
    assert_eq!(s.model.remaining(), 0);
}

#[tokio::test]
async fn a_run_that_keeps_being_cut_stops_after_its_recoveries() {
    let s = setup(
        vec![cut("a"), cut("b"), cut("c"), cut("d"), Turn::text("never")],
        Limits::default().with_output_recoveries(3),
    );
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::OutputLimit, 4));
    assert_eq!(s.model.remaining(), 1);
}

#[tokio::test]
async fn a_run_may_make_more_than_fifty_model_calls() {
    assert_eq!(Limits::default().max_turns, 100);
}

#[tokio::test]
async fn a_run_cut_short_leaves_a_note_for_the_model_and_one_that_ended_by_itself_does_not() {
    // An error after some work: the note comes last, in the user message that holds the results (no two user messages in a row).
    let s = setup(
        vec![
            Turn::tool_call("c1", "add", json!({"a": 1, "b": 1})),
            Turn::new().error(
                ErrorKind::Provider,
                "overloaded
second line",
            ),
        ],
        Limits::default(),
    );
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!(outcome.stop, Stop::Failed(ErrorKind::Provider));
    let last = outcome.messages.last().unwrap();
    assert_eq!(last.role, Role::User);
    let text = last.text();
    assert!(
        text.starts_with("[The previous turn stopped because of an error: overloaded before"),
        "{text}"
    );
    assert!(!text.contains("second line"));
    assert_paired(&outcome.messages);
    assert!(seshat_agent_loop::is_host_note(&Message::user(text)));
    assert!(!seshat_agent_loop::is_host_note(&Message::user("Continue the work.")));
    // The other notes of the host: a reminder, and the request to resume after a cut answer.
    assert!(seshat_agent_loop::is_host_note(&Message::user(format!(
        "{}You ended your turn",
        seshat_agent_loop::HOST_NOTE
    ))));

    // Nothing done, nothing said.
    let s = setup(vec![Turn::new().error(ErrorKind::Provider, "down")], Limits::default());
    let (_, outcome) = collect(&s.agent).await;
    assert!(
        outcome
            .messages
            .iter()
            .all(|m| !m.text().contains("[The previous turn")),
        "{:?}",
        outcome.messages
    );

    // A run that finishes, or runs into a limit, says nothing of the kind.
    let s = setup(vec![Turn::text("done")], Limits::default());
    let (_, outcome) = collect(&s.agent).await;
    assert!(
        outcome
            .messages
            .iter()
            .all(|m| !m.text().contains("[The previous turn"))
    );
}

#[tokio::test]
async fn a_model_call_that_fails_in_passing_is_made_again_and_the_run_goes_on() {
    let tick = Duration::from_millis(1);
    // The stream breaks after some text, then the provider answers: the partial message is dropped, the call made again.
    let broken = Turn::new()
        .event(Event::TextDelta { text: "A half".into() })
        .error(ErrorKind::Unavailable, "the stream broke");
    let s = setup(
        vec![broken, Turn::text("The whole answer.")],
        Limits::default().with_stream_retries(3, tick),
    );
    let (retries, outcome) = retries_of(&s.agent).await;
    assert_eq!(
        (outcome.stop, outcome.turns, retries),
        (Stop::Finished, 1, 1),
        "a retry is no new turn"
    );
    assert_eq!(outcome.messages.len(), 1);
    assert_eq!(outcome.messages[0].text(), "The whole answer.");
    assert_eq!(s.model.remaining(), 0);
}

#[tokio::test]
async fn a_model_that_keeps_failing_in_passing_fails_the_run_after_its_retries() {
    let tick = Duration::from_millis(1);
    let down = || Turn::new().error(ErrorKind::Unavailable, "overloaded");
    let s = setup(
        vec![down(), down(), down(), down(), Turn::text("never")],
        Limits::default().with_stream_retries(3, tick),
    );
    let (retries, outcome) = retries_of(&s.agent).await;
    assert_eq!(outcome.stop, Stop::Failed(ErrorKind::Unavailable));
    assert_eq!(retries, 3);
    assert_eq!(s.model.remaining(), 1);

    // Other failures are not retried, and neither is anything when retries are off.
    let s = setup(
        vec![Turn::new().error(ErrorKind::Auth, "bad key"), Turn::text("never")],
        Limits::default(),
    );
    assert_eq!(collect(&s.agent).await.1.stop, Stop::Failed(ErrorKind::Auth));
    let s = setup(
        vec![down(), Turn::text("never")],
        Limits::default().with_stream_retries(0, tick),
    );
    assert_eq!(collect(&s.agent).await.1.stop, Stop::Failed(ErrorKind::Unavailable));
}

/// An agent on `first`, falling back to `second`, with no wait between retries; the events it sent.
async fn with_fallback(
    first: Vec<Turn>,
    second: Vec<Turn>,
    retries: u32,
) -> (Arc<ScriptedModel>, Arc<ScriptedModel>, Vec<AgentEvent>, AgentOutcome) {
    let first = Arc::new(ScriptedModel::new(first));
    let second = Arc::new(ScriptedModel::new(second));
    let agent = Agent::builder()
        .shared_model(Arc::clone(&first) as Arc<dyn Model>)
        .fallback(Arc::clone(&second) as Arc<dyn Model>, "backup-model")
        .limits(Limits::default().with_stream_retries(retries, Duration::from_millis(1)))
        .build()
        .unwrap();
    let mut stream = agent.stream(ask(), CancellationToken::new());
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Done(outcome) => return (first, second, events, outcome),
            other => events.push(other),
        }
    }
    panic!("the run ended without Done");
}

#[tokio::test]
async fn a_first_model_that_keeps_failing_hands_the_run_to_the_fallback_after_its_retries() {
    let down = || Turn::new().error(ErrorKind::Unavailable, "overloaded");
    let (first, second, events, outcome) = with_fallback(
        vec![down(), down(), Turn::text("never")],
        vec![Turn::text("From the backup.")],
        1,
    )
    .await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(outcome.final_text(), "From the backup.");
    // One retry on the first model, then the switch, told to the person with the model's name.
    let kinds: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Retrying { .. } => Some("retry"),
            AgentEvent::FellBack { model, .. } if model == "backup-model" => Some("fell back"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["retry", "fell back"]);
    assert_eq!((first.remaining(), second.remaining()), (1, 0));
}

#[tokio::test]
async fn a_paused_provider_goes_to_the_fallback_at_once_with_no_retry() {
    let (first, second, events, outcome) = with_fallback(
        vec![
            Turn::new().error(ErrorKind::CircuitOpen, "calls are paused"),
            Turn::text("never"),
        ],
        vec![Turn::text("From the backup.")],
        3,
    )
    .await;
    assert_eq!(outcome.final_text(), "From the backup.");
    assert!(
        !events.iter().any(|e| matches!(e, AgentEvent::Retrying { .. })),
        "waiting would not help a paused provider"
    );
    assert!(events.iter().any(|e| matches!(e, AgentEvent::FellBack { .. })));
    assert_eq!((first.remaining(), second.remaining()), (1, 0));
}

#[tokio::test]
async fn a_connection_that_the_transport_already_retried_is_not_retried_again_by_the_loop() {
    let tick = Duration::from_millis(1);
    // A failure of the connection that kept failing: the transport waited between its attempts, the loop adds none.
    let gave_up = || Turn::new().error_after_retries(ErrorKind::Unavailable, "overloaded");
    let s = setup(
        vec![gave_up(), Turn::text("never")],
        Limits::default().with_stream_retries(3, tick),
    );
    let (retries, outcome) = retries_of(&s.agent).await;
    assert_eq!((outcome.stop, retries), (Stop::Failed(ErrorKind::Unavailable), 0));
    assert_eq!(s.model.remaining(), 1);

    // With a fallback it goes there at once.
    let (first, second, events, outcome) =
        with_fallback(vec![gave_up()], vec![Turn::text("From the backup.")], 3).await;
    assert_eq!(outcome.final_text(), "From the backup.");
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Retrying { .. })));
    assert_eq!((first.remaining(), second.remaining()), (0, 0));

    // A stream that broke after it started is still tried again: nothing waited for it yet.
    let broke = Turn::new().error(ErrorKind::Unavailable, "the stream broke");
    let s = setup(
        vec![broke, Turn::text("whole")],
        Limits::default().with_stream_retries(3, tick),
    );
    let (retries, outcome) = retries_of(&s.agent).await;
    assert_eq!((outcome.stop, retries), (Stop::Finished, 1));
}

#[tokio::test]
async fn the_fallback_is_for_the_providers_failures_and_is_used_once() {
    // A refused key falls back at once; the request's own faults and the person's cancel do not.
    let (_, second, _, outcome) = with_fallback(
        vec![Turn::new().error(ErrorKind::Auth, "bad key")],
        vec![Turn::text("ok")],
        0,
    )
    .await;
    assert_eq!((outcome.stop, second.remaining()), (Stop::Finished, 0));
    let (_, second, events, outcome) = with_fallback(
        vec![Turn::new().error(ErrorKind::InvalidInput, "bad request")],
        vec![Turn::text("ok")],
        0,
    )
    .await;
    assert_eq!(
        (outcome.stop, second.remaining()),
        (Stop::Failed(ErrorKind::InvalidInput), 1)
    );
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::FellBack { .. })));
    // The fallback failing too ends the run: no second switch.
    let (_, _, events, outcome) = with_fallback(
        vec![Turn::new().error(ErrorKind::Auth, "bad key")],
        vec![Turn::new().error(ErrorKind::Auth, "bad backup key")],
        0,
    )
    .await;
    assert_eq!(outcome.stop, Stop::Failed(ErrorKind::Auth));
    assert_eq!(outcome.error.as_deref(), Some("bad backup key"));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::FellBack { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn a_model_error_is_an_outcome_and_only_bad_input_an_error() {
    let s = setup(
        vec![Turn::new().error(ErrorKind::Provider, "overloaded")],
        Limits::default(),
    );
    let outcome = s.agent.run(ask(), CancellationToken::new()).await.unwrap();
    assert_eq!(outcome.stop, Stop::Failed(ErrorKind::Provider));
    assert_eq!(outcome.error.as_deref(), Some("overloaded"));

    let s = setup(vec![Turn::text("unused")], Limits::default());
    assert_eq!(
        s.agent.run(vec![], CancellationToken::new()).await.unwrap_err().kind(),
        ErrorKind::InvalidInput
    );

    assert_eq!(Agent::builder().build().unwrap_err().kind(), ErrorKind::InvalidInput);
}

#[tokio::test]
async fn one_agent_serves_runs_on_other_tasks() {
    let s = setup(vec![Turn::text("one"), Turn::text("two")], Limits::default());
    let first = tokio::spawn({
        let agent = s.agent.clone();
        async move { agent.run(ask(), CancellationToken::new()).await.unwrap() }
    });
    let one = first.await.unwrap();
    let two = s.agent.run(ask(), CancellationToken::new()).await.unwrap();
    assert_eq!([one.final_text(), two.final_text()], ["one", "two"]);
}

#[tokio::test]
async fn the_same_failing_call_is_warned_about_then_the_run_stops() {
    // The arguments as a provider keeps them when the model's JSON does not parse; cut short, so not repaired.
    let broken = || Value::String("{\"a\": 1, \"b\":".to_owned());
    let mut turns: Vec<Turn> = (0..6)
        .map(|n| Turn::tool_call(format!("c{n}"), "add", broken()))
        .collect();
    turns.push(Turn::text("never asked"));
    let s = setup(turns, Limits::default());
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!(outcome.stop, Stop::Repeated);
    assert_eq!(
        outcome.turns, 5,
        "stopped after the fifth identical failure, with no sixth model call"
    );
    assert!(
        outcome.error.as_deref().unwrap_or("").contains("`add` call 5 times"),
        "{:?}",
        outcome.error
    );
    let second = results(&outcome.messages[3]);
    assert!(
        !second[0].1.contains("failed 2 times"),
        "no warning before the third: {}",
        second[0].1
    );
    let third = results(&outcome.messages[5]);
    assert!(third[0].1.contains("failed 3 times in a row"), "{}", third[0].1);
    assert!(
        third[0].1.contains("for example"),
        "the error shows valid arguments: {}",
        third[0].1
    );
    assert_paired(&outcome.messages);
}

#[tokio::test]
async fn a_changed_or_working_call_resets_the_count() {
    let turns = vec![
        Turn::tool_call("c1", "fail", json!({})),
        Turn::tool_call("c2", "fail", json!({})),
        Turn::tool_call("c3", "add", json!({"a": 1, "b": 1})),
        Turn::tool_call("c4", "fail", json!({})),
        Turn::tool_call("c5", "fail", json!({})),
        Turn::tool_call("c6", "add", json!({"a": "x"})),
        Turn::tool_call("c7", "fail", json!({})),
        Turn::tool_call("c8", "fail", json!({})),
        Turn::text("I give up."),
    ];
    let s = setup(turns, Limits::default());
    let (_, outcome) = collect(&s.agent).await;
    assert_eq!(outcome.stop, Stop::Finished, "never three of the same failure in a row");
    let warned = outcome
        .messages
        .iter()
        .flat_map(results)
        .any(|(_, text, _)| text.contains("in a row"));
    assert!(!warned);
}
