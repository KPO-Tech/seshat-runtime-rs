//! Threads: checkpoints after each step, going on after a crash, and interrupts answered on resume.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use seshat_agent_graph::checkpoint::{CheckpointStore, Interrupt, MemoryCheckpoints};
use seshat_agent_graph::{CancellationToken, CompiledGraph, END, GraphEvent, START, StateGraph, ThreadInput};
use seshat_core_types::ErrorKind;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Doc {
    log: Vec<String>,
    approved: bool,
}

/// How many times each node ran.
#[derive(Default)]
struct Runs {
    a: AtomicUsize,
    b: AtomicUsize,
    c: AtomicUsize,
}

fn linear(runs: &Arc<Runs>) -> CompiledGraph<Doc> {
    let node = |name: &'static str, counter: fn(&Runs) -> &AtomicUsize| {
        let runs = Arc::clone(runs);
        move |mut doc: Doc, _ctx| {
            counter(&runs).fetch_add(1, Ordering::SeqCst);
            doc.log.push(name.to_owned());
            async move { Ok(doc) }
        }
    };
    StateGraph::new()
        .node("a", node("a", |runs| &runs.a))
        .node("b", node("b", |runs| &runs.b))
        .node("c", node("c", |runs| &runs.c))
        .edge(START, "a")
        .edge("a", "b")
        .edge("b", "c")
        .edge("c", END)
        .compile()
        .unwrap()
}

/// `draft`, then `approve`, which asks for an answer before it does anything.
fn approval() -> CompiledGraph<Doc> {
    StateGraph::new()
        .node("draft", |mut doc: Doc, _ctx| async move {
            doc.log.push("drafted".into());
            Ok(doc)
        })
        .node(
            "approve",
            |mut doc: Doc, ctx: seshat_agent_graph::NodeContext| async move {
                let answer = ctx.interrupt(json!({"question": "publish?", "draft": doc.log.clone()}))?;
                doc.approved = answer == json!("yes");
                doc.log.push(format!("answered {answer}"));
                Ok(doc)
            },
        )
        .edge(START, "draft")
        .edge("draft", "approve")
        .edge("approve", END)
        .compile()
        .unwrap()
}

fn store() -> Arc<dyn CheckpointStore> {
    Arc::new(MemoryCheckpoints::new())
}

#[tokio::test]
async fn a_thread_cut_between_steps_goes_on_from_its_last_checkpoint() {
    let checkpoints = store();
    let runs = Arc::new(Runs::default());

    // The process "dies" right after `a` finished: the stream is dropped there.
    let mut stream = linear(&runs).stream_thread(
        Arc::clone(&checkpoints),
        "t1",
        ThreadInput::Start(Doc::default()),
        CancellationToken::new(),
    );
    while let Some(event) = stream.next().await {
        if matches!(event.unwrap(), GraphEvent::NodeFinished { ref node, .. } if node == "a") {
            break;
        }
    }
    drop(stream);
    let saved = checkpoints.load("t1").await.unwrap().unwrap();
    assert_eq!(
        (saved.next.as_str(), saved.step, saved.path.as_slice()),
        ("b", 1, ["a".to_owned()].as_slice())
    );

    // A new graph value (a restarted process) goes on: `b` and `c` run, `a` does not run again.
    let outcome = linear(&runs)
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t1",
            ThreadInput::Continue,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.state.log, ["a", "b", "c"]);
    assert_eq!((outcome.steps, outcome.path.len()), (3, 3));
    assert_eq!(
        [
            runs.a.load(Ordering::SeqCst),
            runs.b.load(Ordering::SeqCst),
            runs.c.load(Ordering::SeqCst)
        ],
        [1, 1, 1]
    );
    assert_eq!(checkpoints.load("t1").await.unwrap().unwrap().next, END);
}

#[tokio::test]
async fn an_interrupt_stops_the_run_and_the_answer_resumes_it() {
    let checkpoints = store();
    let mut events = Vec::new();
    let mut stream = approval().stream_thread(
        Arc::clone(&checkpoints),
        "t2",
        ThreadInput::Start(Doc::default()),
        CancellationToken::new(),
    );
    while let Some(event) = stream.next().await {
        events.push(event.unwrap());
    }
    let interrupt = Interrupt::new("approve", json!({"question": "publish?", "draft": ["drafted"]}));
    assert_eq!(events[events.len() - 2], GraphEvent::Interrupted(interrupt.clone()));
    let GraphEvent::Done(outcome) = events.last().unwrap() else {
        panic!("Done comes last")
    };
    assert_eq!(outcome.interrupt.as_ref(), Some(&interrupt));
    assert_eq!(
        (outcome.state.log.as_slice(), outcome.steps),
        (["drafted".to_owned()].as_slice(), 1),
        "the state from before `approve`"
    );
    assert_eq!(
        checkpoints.load("t2").await.unwrap().unwrap().interrupt,
        Some(interrupt)
    );

    let waiting = approval()
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t2",
            ThreadInput::Continue,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(waiting.kind(), ErrorKind::InvalidInput);
    assert!(
        waiting.message().contains("waits for an answer to `approve`"),
        "{}",
        waiting.message()
    );

    let done = approval()
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t2",
            ThreadInput::Resume(json!("yes")),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(done.state.approved);
    assert_eq!(done.state.log, ["drafted", "answered \"yes\""]);
    assert_eq!(
        (done.steps, done.path.as_slice()),
        (2, ["draft".to_owned(), "approve".to_owned()].as_slice()),
        "approve counted once"
    );
    assert_eq!(done.interrupt, None);
}

#[tokio::test]
async fn a_thread_must_be_in_the_right_state_for_its_input() {
    let checkpoints = store();
    let runs = Arc::new(Runs::default());
    let graph = linear(&runs);
    let none = graph
        .invoke_thread(
            Arc::clone(&checkpoints),
            "ghost",
            ThreadInput::Continue,
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(none.message().contains("has no checkpoint"));

    graph
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t3",
            ThreadInput::Start(Doc::default()),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let not_waiting = graph
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t3",
            ThreadInput::Resume(json!(1)),
            CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(not_waiting.message().contains("is not waiting for an answer"));

    // A finished thread given Continue ends at once with its state; no node runs.
    let again = graph
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t3",
            ThreadInput::Continue,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(again.state.log, ["a", "b", "c"]);
    assert_eq!(runs.a.load(Ordering::SeqCst), 1);

    // Start begins again, whatever the thread held.
    let fresh = graph
        .invoke_thread(
            Arc::clone(&checkpoints),
            "t3",
            ThreadInput::Start(Doc::default()),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!((fresh.state.log.len(), fresh.steps), (3, 3));
}

#[tokio::test]
async fn without_a_thread_an_interrupt_still_ends_the_run() {
    let outcome = approval()
        .invoke(Doc::default(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        outcome.interrupt.map(|interrupt| interrupt.node),
        Some("approve".to_owned())
    );
    assert!(!outcome.state.approved);
}
