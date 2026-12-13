//! State graphs: linear, branching and looping runs, the step limit, the checks `compile` makes, and how a run
//! fails or is cancelled.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use futures_util::StreamExt;
use seshat_agent_graph::{CancellationToken, CompiledGraph, END, GraphEvent, NodeContext, START, StateGraph};
use seshat_core_types::{Error, ErrorKind};

/// The state of the test graphs: what ran, and a counter.
#[derive(Clone, Debug, Default, PartialEq)]
struct Log {
    visited: Vec<String>,
    count: u32,
    flag: bool,
}

/// A node that writes its name down and counts.
fn visit(
    name: &'static str,
) -> impl Fn(Log, NodeContext) -> std::future::Ready<seshat_core_types::Result<Log>> + Send + Sync {
    move |mut log: Log, _ctx| {
        log.visited.push(name.to_owned());
        log.count += 1;
        std::future::ready(Ok(log))
    }
}

async fn names(graph: &CompiledGraph<Log>, state: Log) -> Vec<String> {
    graph
        .invoke(state, CancellationToken::new())
        .await
        .unwrap()
        .state
        .visited
}

fn compile_error(graph: StateGraph<Log>) -> String {
    let error = graph.compile().err().expect("the graph should be refused");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    error.message().to_owned()
}

#[tokio::test]
async fn a_linear_graph_runs_its_nodes_in_order() {
    let graph = StateGraph::new()
        .node("a", visit("a"))
        .node("b", visit("b"))
        .node("c", visit("c"))
        .edge(START, "a")
        .edge("a", "b")
        .edge("b", "c")
        .edge("c", END)
        .compile()
        .unwrap();
    let outcome = graph.invoke(Log::default(), CancellationToken::new()).await.unwrap();
    assert_eq!(outcome.state.visited, ["a", "b", "c"]);
    assert_eq!(
        (outcome.steps, outcome.path),
        (3, vec!["a".to_owned(), "b".to_owned(), "c".to_owned()])
    );
}

#[tokio::test]
async fn a_conditional_edge_branches_on_the_state() {
    let graph = StateGraph::new()
        .node("check", visit("check"))
        .node("yes", visit("yes"))
        .node("no", visit("no"))
        .edge(START, "check")
        .conditional_edge("check", ["yes", "no"], |log: &Log| if log.flag { "yes" } else { "no" })
        .edge("yes", END)
        .edge("no", END)
        .compile()
        .unwrap();
    assert_eq!(
        names(
            &graph,
            Log {
                flag: true,
                ..Log::default()
            }
        )
        .await,
        ["check", "yes"]
    );
    assert_eq!(names(&graph, Log::default()).await, ["check", "no"]);
}

#[tokio::test]
async fn a_loop_runs_until_its_router_sends_it_to_end() {
    let graph = StateGraph::new()
        .node("work", visit("work"))
        .edge(START, "work")
        .conditional_edge(
            "work",
            ["work", END],
            |log: &Log| if log.count < 4 { "work" } else { END },
        )
        .compile()
        .unwrap();
    let outcome = graph.invoke(Log::default(), CancellationToken::new()).await.unwrap();
    assert_eq!((outcome.state.count, outcome.steps), (4, 4));
}

#[tokio::test]
async fn a_loop_that_never_ends_stops_at_the_step_limit() {
    let graph = StateGraph::new()
        .node("spin", visit("spin"))
        .edge(START, "spin")
        // END is declared, so the graph compiles; this router just never picks it.
        .conditional_edge("spin", ["spin", END], |_log: &Log| "spin")
        .with_max_steps(10)
        .compile()
        .unwrap();
    let error = graph
        .invoke(Log::default(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Limit);
    assert_eq!(error.message(), "the graph ran 10 steps without reaching END");

    let mut stream = graph.stream(Log::default(), CancellationToken::new());
    let mut finished = 0;
    while let Some(event) = stream.next().await {
        match event {
            Ok(GraphEvent::NodeFinished { .. }) => finished += 1,
            Ok(_) => {}
            Err(error) => {
                assert_eq!(error.kind(), ErrorKind::Limit);
                break;
            }
        }
    }
    assert_eq!(finished, 10, "exactly the limit ran");
}

#[tokio::test]
async fn the_stream_tells_each_step() {
    let graph = StateGraph::new()
        .node("a", visit("a"))
        .node("b", visit("b"))
        .edge(START, "a")
        .edge("a", "b")
        .edge("b", END)
        .compile()
        .unwrap();
    let events: Vec<_> = graph
        .stream(Log::default(), CancellationToken::new())
        .map(Result::unwrap)
        .collect()
        .await;
    let after_a = Log {
        visited: vec!["a".into()],
        count: 1,
        flag: false,
    };
    let after_b = Log {
        visited: vec!["a".into(), "b".into()],
        count: 2,
        flag: false,
    };
    assert_eq!(events.len(), 5);
    assert_eq!(
        events[0],
        GraphEvent::NodeStarted {
            node: "a".into(),
            step: 1
        }
    );
    assert_eq!(
        events[1],
        GraphEvent::NodeFinished {
            node: "a".into(),
            step: 1,
            state: after_a
        }
    );
    assert_eq!(
        events[2],
        GraphEvent::NodeStarted {
            node: "b".into(),
            step: 2
        }
    );
    assert_eq!(
        events[3],
        GraphEvent::NodeFinished {
            node: "b".into(),
            step: 2,
            state: after_b.clone()
        }
    );
    assert!(matches!(&events[4], GraphEvent::Done(outcome) if outcome.state == after_b));
}

#[test]
fn compile_refuses_graphs_that_cannot_run() {
    let base = || StateGraph::new().node("a", visit("a")).node("b", visit("b"));
    assert!(
        compile_error(
            base()
                .node("a", visit("a2"))
                .edge(START, "a")
                .edge("a", "b")
                .edge("b", END)
        )
        .contains("two nodes named `a`")
    );
    assert!(compile_error(StateGraph::new().node(END, visit("x"))).contains("reserved"));
    assert!(compile_error(base().edge(START, "a").edge("a", "zzz").edge("b", END)).contains("goes to `zzz`"));
    assert!(
        compile_error(base().edge(START, "a").edge("ghost", "a").edge("a", "b").edge("b", END))
            .contains("leaves `ghost`")
    );
    assert!(compile_error(base().edge("a", "b").edge("b", END)).contains("no edge leaves START"));
    assert!(compile_error(base().edge(START, "a").edge("a", "b")).contains("`b` has no outgoing edge"));
    assert!(
        compile_error(base().edge(START, "a").edge("a", END).edge("a", "b").edge("b", END))
            .contains("`a` has two outgoing edges")
    );
    assert!(
        compile_error(base().edge(START, "a").edge("a", END).edge("b", END))
            .contains("`b` cannot be reached from START")
    );
    assert!(compile_error(base().edge(START, "a").edge("a", "b").edge("b", "a")).contains("END cannot be reached"));
    let trap = StateGraph::new()
        .node("a", visit("a"))
        .node("b", visit("b"))
        .edge(START, "a")
        .conditional_edge("a", ["b", END], |_log: &Log| END)
        .edge("b", "b");
    assert!(compile_error(trap).contains("`b` can never reach END"));
    assert!(
        compile_error(
            base()
                .edge(START, "a")
                .conditional_edge("a", ["b", "nowhere"], |_log: &Log| "b")
                .edge("b", END)
        )
        .contains("goes to `nowhere`")
    );
}

#[tokio::test]
async fn a_router_that_picks_an_undeclared_target_fails_the_run() {
    let graph = StateGraph::new()
        .node("a", visit("a"))
        .node("b", visit("b"))
        .edge(START, "a")
        .conditional_edge("a", ["b", END], |_log: &Log| "a")
        .edge("b", END)
        .compile()
        .unwrap();
    let error = graph
        .invoke(Log::default(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert!(
        error.message().contains("chose `a`, which it did not declare"),
        "{}",
        error.message()
    );
}

#[tokio::test]
async fn a_failing_node_ends_the_run_with_its_error() {
    let graph = StateGraph::new()
        .node("a", visit("a"))
        .node("broken", |_log: Log, _ctx| async {
            Err(Error::new(ErrorKind::Tool, "the disk is full"))
        })
        .edge(START, "a")
        .edge("a", "broken")
        .edge("broken", END)
        .compile()
        .unwrap();
    let error = graph
        .invoke(Log::default(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!((error.kind(), error.message()), (ErrorKind::Tool, "the disk is full"));
}

#[tokio::test(start_paused = true)]
async fn cancellation_stops_a_running_node() {
    let graph = StateGraph::new()
        .node("slow", |log: Log, _ctx| async move {
            tokio::time::sleep(Duration::from_hours(1)).await;
            Ok(log)
        })
        .edge(START, "slow")
        .edge("slow", END)
        .compile()
        .unwrap();
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancel.cancel();
        }
    });
    let started = tokio::time::Instant::now();
    let error = graph.invoke(Log::default(), cancel).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(started.elapsed(), Duration::from_secs(1));
}

#[tokio::test]
async fn one_compiled_graph_serves_runs_on_other_tasks() {
    let graph = StateGraph::new()
        .node("a", visit("a"))
        .edge(START, "a")
        .edge("a", END)
        .compile()
        .unwrap();
    let other = graph.clone();
    let task = tokio::spawn(async move {
        other
            .invoke(Log::default(), CancellationToken::new())
            .await
            .unwrap()
            .steps
    });
    assert_eq!(
        graph
            .invoke(Log::default(), CancellationToken::new())
            .await
            .unwrap()
            .steps,
        1
    );
    assert_eq!(task.await.unwrap(), 1);
}
