//! Context management: a long run stays under its token budget, and every request it sends stays valid.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use futures_util::{StreamExt, stream};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, json};
use seshat_agent_loop::context::{ContextPolicy, SUMMARY_HEADER, SUMMARY_INSTRUCTIONS, compact, estimate_request};
use seshat_agent_loop::hooks::{Hook, HookFuture, TurnStart};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::session::{MemoryStore, SessionId, SessionStore};
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, Stop, repair_transcript};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, Usage};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, Reasoning};

/// No arguments.
#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A tool whose output is large.
struct Big;

impl TypedTool for Big {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "big"
    }

    fn description(&self) -> &'static str {
        "Returns a lot."
    }

    async fn run(&self, _args: NoArgs, _ctx: &ToolContext) -> ToolOutput {
        ToolOutput::text("line of output\n".repeat(300))
    }
}

/// What the model saw.
#[derive(Default)]
struct Seen {
    /// The estimate and the validity of each work request (not the summary ones).
    work: Vec<(u64, bool)>,
    summaries: usize,
    /// How many work calls fail with "context too long" before working.
    fail_first: usize,
    /// Whether each work request still held the person's task, word for word, somewhere in its messages.
    kept_task: Vec<bool>,
}

/// What the person asked for at the start of the long runs below.
const TASK: &str = "TASK: write the market study of the five countries, with a table for each strategy";

/// Calls `big` for `turns` turns, then answers; writes short summaries when asked. Keeps no copy of the requests.
struct Worker {
    turns: usize,
    summary: &'static str,
    /// The summary calls fail (the provider is down for them).
    summary_fails: bool,
    seen: Mutex<Seen>,
}

impl Worker {
    fn new(turns: usize) -> Arc<Self> {
        Arc::new(Self {
            turns,
            summary: "The user wants big output; it was fetched several times.",
            summary_fails: false,
            seen: Mutex::default(),
        })
    }
}

fn finished(message: Message, stop_reason: StopReason) -> EventStream {
    let usage = Usage {
        input_tokens: 10,
        output_tokens: 5,
        ..Usage::default()
    };
    Box::pin(stream::iter([Ok(Event::MessageFinished {
        message,
        stop_reason,
        usage,
    })]))
}

impl Model for Worker {
    fn stream(&self, request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        let mut seen = self.seen.lock().unwrap();
        if request.system.as_deref() == Some(SUMMARY_INSTRUCTIONS) {
            seen.summaries += 1;
            if self.summary_fails {
                return Box::pin(stream::iter([Err(Error::new(
                    ErrorKind::Unavailable,
                    "the provider is down",
                ))]));
            }
            return finished(Message::assistant(self.summary), StopReason::EndTurn);
        }
        if seen.fail_first > 0 {
            seen.fail_first -= 1;
            return Box::pin(stream::iter([Err(Error::new(
                ErrorKind::ContextTooLong,
                "prompt is too long",
            ))]));
        }
        let valid = repair_transcript(request.messages.clone()) == request.messages;
        seen.kept_task
            .push(request.messages.iter().any(|message| message.text().contains(TASK)));
        seen.work.push((estimate_request(request), valid));
        let call = seen.work.len();
        if call <= self.turns {
            let content = vec![ContentBlock::ToolUse {
                id: format!("c{call}").into(),
                name: "big".into(),
                input: json!({}),
                provider_data: None,
            }];
            finished(Message::new(Role::Assistant, content), StopReason::ToolUse)
        } else {
            finished(Message::assistant("done"), StopReason::EndTurn)
        }
    }
}

fn agent(model: &Arc<Worker>, policy: Option<ContextPolicy>) -> Agent {
    let mut tools = ToolRegistry::new();
    tools.register_typed(Big).unwrap();
    let mut builder = Agent::builder()
        .shared_model(Arc::clone(model) as Arc<dyn Model>)
        .tools(tools)
        .permissions(Policy::auto())
        .limits(seshat_agent_loop::Limits::default().with_max_turns(200));
    if let Some(policy) = policy {
        builder = builder.context(policy);
    }
    builder.build().unwrap()
}

async fn run(agent: &Agent, history: Vec<Message>) -> (Vec<AgentEvent>, AgentOutcome) {
    let mut stream = agent.stream(history, CancellationToken::new());
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Done(outcome) => return (events, outcome),
            other => events.push(other),
        }
    }
    panic!("no Done");
}

fn compactions(events: &[AgentEvent]) -> Vec<(usize, usize, u64, u64)> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Compacted {
                trimmed,
                summarized,
                tokens_before,
                tokens_after,
            } => Some((*trimmed, *summarized, *tokens_before, *tokens_after)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_long_run_stays_under_budget_and_every_request_is_valid() {
    let model = Worker::new(40);
    let budget = 6_000;
    let (events, outcome) = run(
        &agent(&model, Some(ContextPolicy::new(budget))),
        vec![Message::user("fetch it all")],
    )
    .await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 41));

    let seen = model.seen.lock().unwrap();
    assert_eq!(seen.work.len(), 41);
    for (index, (tokens, valid)) in seen.work.iter().enumerate() {
        assert!(*tokens <= budget, "request {index}: {tokens} tokens");
        assert!(*valid, "request {index} pairs every call with its result");
    }
    assert!(
        seen.summaries > 0,
        "trimming alone could not keep 40 turns under the budget"
    );
    let done = compactions(&events);
    assert!(done.iter().all(|(_, _, before, after)| after < before), "{done:?}");
    assert!(
        outcome.usage.output_tokens > 41 * 5,
        "the summary calls count in the usage"
    );
}

#[tokio::test]
async fn without_a_policy_requests_grow() {
    let model = Worker::new(10);
    run(&agent(&model, None), vec![Message::user("fetch")]).await;
    let seen = model.seen.lock().unwrap();
    assert_eq!(seen.summaries, 0);
    assert!(seen.work.last().unwrap().0 > 10_000, "{}", seen.work.last().unwrap().0);
}

#[tokio::test]
async fn trimming_old_results_comes_before_any_summary() {
    let model = Worker::new(6);
    let mut policy = ContextPolicy::new(6_000);
    policy.keep_recent = 2;
    policy.trimmed_result_chars = 200;
    let (events, outcome) = run(&agent(&model, Some(policy)), vec![Message::user("fetch")]).await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(model.seen.lock().unwrap().summaries, 0, "trimming was enough");
    let done = compactions(&events);
    assert!(
        !done.is_empty()
            && done
                .iter()
                .all(|(trimmed, summarized, ..)| *trimmed > 0 && *summarized == 0),
        "{done:?}"
    );
}

#[tokio::test]
async fn context_too_long_is_answered_by_one_compaction_and_the_same_call_again() {
    let model = Worker::new(0);
    model.seen.lock().unwrap().fail_first = 1;
    let mut history = Vec::new();
    for n in 0..5 {
        history.push(Message::user(format!("question {n}")));
        history.push(Message::assistant(format!("answer {n}")));
    }
    history.push(Message::user("and now?"));
    let mut policy = ContextPolicy::new(1_000_000);
    policy.keep_recent = 2;
    let (events, outcome) = run(&agent(&model, Some(policy)), history).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 1));
    let seen = model.seen.lock().unwrap();
    assert_eq!(seen.summaries, 1);
    assert_eq!(seen.work.len(), 1, "the call that failed is made again once");
    assert_eq!(compactions(&events).len(), 1);
}

#[tokio::test]
async fn a_session_continues_from_its_summary() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = store.create(Map::new()).await.unwrap().id;
    let model = Worker::new(30);
    let agent = agent(&model, Some(ContextPolicy::new(6_000)));
    agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("fetch it all"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let stored = store.load(&id).await.unwrap().unwrap().messages;
    assert!(stored[0].text().starts_with(SUMMARY_HEADER), "{}", stored[0].text());
    assert_eq!(repair_transcript(stored.clone()), stored, "valid");
    assert_eq!(stored.last().unwrap().text(), "done");
}

/// A worker whose summaries `fail` the way a provider that is down does, or come back empty.
fn without_summaries(turns: usize, fail: bool) -> Arc<Worker> {
    Arc::new(Worker {
        turns,
        summary: "  ",
        summary_fails: fail,
        seen: Mutex::default(),
    })
}

#[tokio::test]
async fn a_summary_that_cannot_be_written_does_not_end_the_run_and_the_requests_still_fit() {
    for fail in [false, true] {
        // Empty, or an error: the run goes on, shrunk without a model, and stops asking after three failures.
        let model = without_summaries(40, fail);
        let budget = 6_000;
        let (events, outcome) = run(
            &agent(&model, Some(ContextPolicy::new(budget))),
            vec![Message::user("fetch")],
        )
        .await;
        assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 41), "fail: {fail}");
        let seen = model.seen.lock().unwrap();
        assert_eq!(
            seen.summaries, 3,
            "it stops asking after three failures in a row (fail: {fail})"
        );
        for (index, (tokens, valid)) in seen.work.iter().enumerate() {
            assert!(*tokens <= budget, "request {index}: {tokens} tokens (fail: {fail})");
            assert!(
                *valid,
                "request {index} pairs every call with its result (fail: {fail})"
            );
        }
        assert!(!compactions(&events).is_empty());
    }
}

#[tokio::test]
async fn when_the_model_says_too_long_and_the_summary_fails_the_conversation_is_shrunk_without_one() {
    let model = without_summaries(0, true);
    model.seen.lock().unwrap().fail_first = 1;
    let mut history = Vec::new();
    for n in 0..8 {
        history.push(Message::user(format!("question {n} {}", "padding ".repeat(200))));
        history.push(Message::assistant(format!("answer {n} {}", "padding ".repeat(200))));
    }
    history.push(Message::user("and now?"));
    let mut policy = ContextPolicy::new(1_000_000);
    policy.keep_recent = 2;
    let (events, outcome) = run(&agent(&model, Some(policy)), history).await;
    assert_eq!((outcome.stop, outcome.turns), (Stop::Finished, 1));
    let seen = model.seen.lock().unwrap();
    assert_eq!(seen.work.len(), 1, "the call that failed is made again once");
    let done = compactions(&events);
    assert_eq!(done.len(), 1);
    assert!(
        done[0].1 > 0 && done[0].3 < done[0].2,
        "older messages dropped: {done:?}"
    );
    assert!(
        outcome
            .messages
            .iter()
            .all(|m| m.role == Role::Assistant || m.role == Role::User)
    );
}

#[tokio::test]
async fn what_a_compaction_takes_out_is_kept_in_the_session_for_the_person() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = store.create(Map::new()).await.unwrap().id;
    let model = Worker::new(30);
    agent(&model, Some(ContextPolicy::new(6_000)))
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("fetch it all"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let stored = store.load(&id).await.unwrap().unwrap();
    assert!(stored.messages[0].text().starts_with(SUMMARY_HEADER));
    // The model reads the summary; the person can still read what it replaced, from the first question on, in order,
    // without the summaries a later compaction folded.
    assert_eq!(stored.archived[0].text(), "fetch it all");
    assert!(stored.archived.len() > 10, "{}", stored.archived.len());
    assert!(stored.archived.iter().all(|m| !m.text().starts_with(SUMMARY_HEADER)));
}

/// Writes a title when the first turn starts, as the person or a title model may while a run goes on.
struct TitledMeanwhile {
    store: Arc<dyn SessionStore>,
    id: SessionId,
}

impl Hook for TitledMeanwhile {
    fn turn_start(&self, turn: u32) -> HookFuture<'_, TurnStart> {
        Box::pin(async move {
            if turn == 1 {
                let title = Map::from_iter([("title".to_owned(), json!("written meanwhile"))]);
                assert!(self.store.update_metadata(&self.id, title).await.unwrap());
            }
            TurnStart::Continue
        })
    }
}

#[tokio::test]
async fn a_compaction_leaves_what_was_written_in_the_session_during_the_run() {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let id = store.create(Map::new()).await.unwrap().id;
    let mut tools = ToolRegistry::new();
    tools.register_typed(Big).unwrap();
    let agent = Agent::builder()
        .shared_model(Worker::new(30) as Arc<dyn Model>)
        .tools(tools)
        .permissions(Policy::auto())
        .limits(seshat_agent_loop::Limits::default().with_max_turns(200))
        .context(ContextPolicy::new(6_000))
        .hook(TitledMeanwhile {
            store: Arc::clone(&store),
            id: id.clone(),
        })
        .build()
        .unwrap();
    agent
        .run_in(
            Arc::clone(&store),
            id.clone(),
            Message::user("fetch it all"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let stored = store.load(&id).await.unwrap().unwrap();
    assert!(!stored.archived.is_empty(), "the run was compacted");
    assert_eq!(stored.metadata.get("title"), Some(&json!("written meanwhile")));
}

#[tokio::test]
async fn a_conversation_is_compacted_on_demand_and_what_goes_is_returned_for_keeping() {
    let model: Arc<dyn Model> = Worker::new(0);
    let mut history = Vec::new();
    for n in 0..6 {
        history.push(Message::user(format!("question {n} {}", "padding ".repeat(100))));
        history.push(Message::assistant(format!("answer {n} {}", "padding ".repeat(100))));
    }
    history.push(Message::user("and now?"));
    let mut policy = ContextPolicy::new(1_000_000);
    policy.keep_recent = 3;
    let compacted = compact(&model, &policy, history.clone(), &CancellationToken::new())
        .await
        .unwrap();
    assert!(compacted.messages[0].text().starts_with(SUMMARY_HEADER));
    assert_eq!(compacted.messages.last().unwrap().text(), "and now?");
    assert_eq!(compacted.messages.len() + compacted.archived.len(), history.len() + 1);
    assert!(compacted.tokens_after < compacted.tokens_before);
    assert_eq!(compacted.archived[0].text(), history[0].text());

    // Too short, or no smaller: refused, nothing changed.
    let short = vec![Message::user("hi"), Message::assistant("hello")];
    assert_eq!(
        compact(&model, &policy, short, &CancellationToken::new())
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    let tiny = vec![
        Message::user("a"),
        Message::assistant("b"),
        Message::user("c"),
        Message::assistant("d"),
        Message::user("e"),
    ];
    policy.keep_recent = 1;
    assert_eq!(
        compact(&model, &policy, tiny, &CancellationToken::new())
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
}

/// A summarizer that is a reasoning model: with a small budget it spends it all thinking and writes no text.
struct Thinker {
    budgets: Mutex<Vec<Option<u32>>>,
}

impl Model for Thinker {
    fn stream(&self, request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        let budget = request.options.max_tokens;
        self.budgets.lock().unwrap().push(budget);
        if budget.is_some_and(|tokens| tokens <= 2_000) {
            let message = Message::new(
                Role::Assistant,
                vec![ContentBlock::Thinking {
                    thinking: "Let me think about what to keep...".into(),
                    provider_data: None,
                }],
            );
            return finished(message, StopReason::MaxTokens);
        }
        finished(
            Message::assistant("The summary, once there was room."),
            StopReason::EndTurn,
        )
    }
}

#[tokio::test]
async fn a_summary_a_reasoning_model_could_not_write_in_its_budget_is_asked_again_with_more_room() {
    let thinker = Arc::new(Thinker {
        budgets: Mutex::default(),
    });
    let model: Arc<dyn Model> = Arc::clone(&thinker) as _;
    let mut history = Vec::new();
    for n in 0..6 {
        history.push(Message::user(format!("question {n} {}", "padding ".repeat(100))));
        history.push(Message::assistant(format!("answer {n} {}", "padding ".repeat(100))));
    }
    history.push(Message::user("and now?"));
    let mut policy = ContextPolicy::new(1_000_000);
    policy.keep_recent = 3;
    let compacted = compact(&model, &policy, history, &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        compacted.messages[0]
            .text()
            .contains("The summary, once there was room.")
    );
    // The first call had the policy's budget, the second four times as much.
    assert_eq!(*thinker.budgets.lock().unwrap(), vec![Some(2_000), Some(8_000)]);
}

/// A model that refuses the minimal-reasoning switch (a 400, as a provider does for a model that cannot stop thinking) and writes the
/// summary otherwise; it records what each call asked.
struct Picky {
    asked: Mutex<Vec<Reasoning>>,
}

impl Model for Picky {
    fn stream(&self, request: &ModelRequest, _cancel: CancellationToken) -> EventStream {
        self.asked.lock().unwrap().push(request.options.reasoning);
        if request.options.reasoning == Reasoning::Minimal {
            return Box::pin(stream::iter([Err(Error::new(
                ErrorKind::InvalidInput,
                "HTTP 400: this model cannot stop thinking",
            ))]));
        }
        finished(
            Message::assistant("The summary, with the model's own reasoning."),
            StopReason::EndTurn,
        )
    }
}

#[tokio::test]
async fn a_summary_asks_for_minimal_reasoning_and_asks_again_without_when_the_provider_refuses() {
    let picky = Arc::new(Picky {
        asked: Mutex::default(),
    });
    let model: Arc<dyn Model> = Arc::clone(&picky) as _;
    let mut history = Vec::new();
    for n in 0..6 {
        history.push(Message::user(format!("question {n} {}", "padding ".repeat(100))));
        history.push(Message::assistant(format!("answer {n} {}", "padding ".repeat(100))));
    }
    history.push(Message::user("and now?"));
    let mut policy = ContextPolicy::new(1_000_000);
    policy.keep_recent = 3;
    let compacted = compact(&model, &policy, history, &CancellationToken::new())
        .await
        .unwrap();
    assert!(compacted.messages[0].text().contains("with the model's own reasoning"));
    assert_eq!(
        *picky.asked.lock().unwrap(),
        vec![Reasoning::Minimal, Reasoning::Default]
    );
}

/// A conversation of `count` messages of about `chars` characters each, kept in a store.
async fn long_conversation(
    count: usize,
    chars: usize,
) -> (Arc<dyn SessionStore>, seshat_agent_loop::session::SessionId) {
    let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
    let session = store.create(Map::new()).await.unwrap();
    let messages: Vec<Message> = (0..count)
        .map(|i| {
            let text = format!("{i} {}", "words of an earlier part of the study ".repeat(chars / 38));
            if i % 2 == 0 {
                Message::user(text)
            } else {
                Message::assistant(text)
            }
        })
        .collect();
    store.append(&session.id, &messages).await.unwrap();
    (store, session.id)
}

#[tokio::test]
async fn a_conversation_too_long_for_the_fallback_is_compacted_before_the_run_goes_over_to_it() {
    use seshat_model_api::{ScriptedModel, Turn};
    // About 40 messages of 4,000 characters: some 40,000 tokens, far past the 12,000-token window of the fallback.
    let (store, id) = long_conversation(40, 4_000).await;
    let down = || Turn::new().error(ErrorKind::Unavailable, "overloaded");
    // The first model is down for the run; its further turns serve the summary attempts, which fail: the shrinking then goes
    // on without a model.
    let first = Arc::new(ScriptedModel::new(vec![down(), down(), down(), down(), down(), down()]));
    let second = Arc::new(ScriptedModel::new(vec![Turn::text("From the backup.")]));
    let agent = Agent::builder()
        .shared_model(Arc::clone(&first) as Arc<dyn Model>)
        .fallback(Arc::clone(&second) as Arc<dyn Model>, "backup-model")
        .fallback_window(12_000)
        .context(ContextPolicy::new(200_000))
        .limits(seshat_agent_loop::Limits::default().with_stream_retries(0, std::time::Duration::from_millis(1)))
        .build()
        .unwrap();
    let mut stream = agent.stream_in(
        Arc::clone(&store),
        id,
        Message::user("Write the report now."),
        CancellationToken::new(),
    );
    let mut events = Vec::new();
    let outcome = loop {
        match stream.next().await.expect("the run ends with Done").unwrap() {
            AgentEvent::Done(outcome) => break outcome,
            other => events.push(other),
        }
    };
    assert_eq!(outcome.stop, Stop::Finished, "{:?}", outcome.error);
    assert_eq!(outcome.final_text(), "From the backup.");
    let order: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::FellBack { .. } => Some("fell back"),
            AgentEvent::Compacted { .. } => Some("compacted"),
            _ => None,
        })
        .collect();
    assert!(
        order.starts_with(&["fell back", "compacted"]),
        "compacted for the fallback, after the switch is told: {order:?}"
    );
    let sent = second.requests();
    assert_eq!(sent.len(), 1);
    let size = estimate_request(&sent[0]);
    assert!(
        size <= 12_000,
        "what the fallback was sent fits its window: {size} tokens"
    );
}

#[tokio::test]
async fn a_fallback_with_room_gets_the_conversation_as_it_is() {
    use seshat_model_api::{ScriptedModel, Turn};
    let (store, id) = long_conversation(6, 400).await;
    let first = Arc::new(ScriptedModel::new(vec![
        Turn::new().error(ErrorKind::Unavailable, "down"),
    ]));
    let second = Arc::new(ScriptedModel::new(vec![Turn::text("From the backup.")]));
    let agent = Agent::builder()
        .shared_model(Arc::clone(&first) as Arc<dyn Model>)
        .fallback(Arc::clone(&second) as Arc<dyn Model>, "backup-model")
        .fallback_window(128_000)
        .context(ContextPolicy::new(200_000))
        .limits(seshat_agent_loop::Limits::default().with_stream_retries(0, std::time::Duration::from_millis(1)))
        .build()
        .unwrap();
    let mut stream = agent.stream_in(store, id, Message::user("Go on."), CancellationToken::new());
    let mut compacted = false;
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            AgentEvent::Compacted { .. } => compacted = true,
            AgentEvent::Done(outcome) => assert_eq!(outcome.stop, Stop::Finished),
            _ => {}
        }
    }
    assert!(!compacted, "nothing to compact when it fits");
    assert_eq!(
        second.requests()[0].messages.len(),
        7,
        "the six, the question, and no summary"
    );
}

#[tokio::test]
async fn compaction_never_takes_the_persons_request_away_with_a_summary_or_without_one() {
    for summary_fails in [false, true] {
        let model = Arc::new(Worker {
            turns: 40,
            summary: "The user wants a study; pages were fetched.",
            summary_fails,
            seen: Mutex::default(),
        });
        let (events, outcome) = run(
            &agent(&model, Some(ContextPolicy::new(6_000))),
            vec![Message::user(TASK)],
        )
        .await;
        assert_eq!(outcome.stop, Stop::Finished, "summary fails: {summary_fails}");
        assert!(
            !compactions(&events).is_empty(),
            "the run compacted (summary fails: {summary_fails})"
        );
        let seen = model.seen.lock().unwrap();
        let lost: Vec<usize> = seen
            .kept_task
            .iter()
            .enumerate()
            .filter(|(_, kept)| !**kept)
            .map(|(i, _)| i)
            .collect();
        assert!(
            lost.is_empty(),
            "requests that lost the task (summary fails: {summary_fails}): {lost:?}"
        );
    }
}

#[tokio::test]
async fn a_compaction_that_gains_nothing_is_not_tried_again_every_turn() {
    // The instructions alone fill the budget: nothing the compaction does can bring a request under the threshold.
    let model = Worker::new(30);
    let mut tools = ToolRegistry::new();
    tools.register_typed(Big).unwrap();
    let agent = Agent::builder()
        .shared_model(Arc::clone(&model) as Arc<dyn Model>)
        .instructions("A very long set of instructions. ".repeat(250))
        .tools(tools)
        .permissions(Policy::auto())
        .context(ContextPolicy::new(2_000))
        .limits(seshat_agent_loop::Limits::default().with_max_turns(100))
        .build()
        .unwrap();
    let (events, outcome) = run(&agent, vec![Message::user(TASK)]).await;
    assert_eq!(outcome.stop, Stop::Finished);
    let done = compactions(&events).len();
    assert_eq!(
        done, 0,
        "{done} compactions in 31 turns: none can bring a request under the limit, so none is made"
    );
    assert_eq!(model.seen.lock().unwrap().summaries, 0, "and no summary is paid for");
    assert!(
        model.seen.lock().unwrap().kept_task.iter().all(|kept| *kept),
        "and the task stays"
    );
}
