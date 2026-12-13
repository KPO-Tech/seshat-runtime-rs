//! Reducers and agents as nodes: the draft, review, revise graph of `examples/review.rs`, run on scripted models.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use seshat_agent_graph::{CancellationToken, CompiledGraph, END, START, State, StateGraph, reduce};
use seshat_agent_loop::Agent;
use seshat_core_types::{ErrorKind, Message};
use seshat_model_api::{Model, ScriptedModel, Turn};

#[derive(Clone, Debug, Default, PartialEq)]
struct Review {
    topic: String,
    draft: String,
    notes: Vec<String>,
    approved: bool,
    rounds: u32,
}

#[derive(Default)]
struct ReviewUpdate {
    draft: Option<String>,
    note: Option<String>,
    approved: Option<bool>,
    new_round: bool,
}

impl State for Review {
    type Update = ReviewUpdate;

    fn apply(&mut self, update: ReviewUpdate) {
        reduce::replace(&mut self.draft, update.draft);
        reduce::append(&mut self.notes, update.note);
        reduce::replace(&mut self.approved, update.approved);
        self.rounds += u32::from(update.new_round);
    }
}

fn review_graph(writer: Agent, reviewer: Agent, max_rounds: u32) -> CompiledGraph<Review> {
    let written = |_: &Review, outcome: seshat_agent_loop::AgentOutcome| {
        Ok(ReviewUpdate {
            draft: Some(outcome.final_text()),
            new_round: true,
            ..ReviewUpdate::default()
        })
    };
    StateGraph::new()
        .agent_node(
            "draft",
            writer.clone(),
            |review: &Review| vec![Message::user(format!("Write about {}.", review.topic))],
            written,
        )
        .agent_node(
            "review",
            reviewer,
            |review: &Review| vec![Message::user(format!("Review:\n{}", review.draft))],
            |_, outcome| {
                let answer = outcome.final_text();
                Ok(if answer.starts_with("APPROVED") {
                    ReviewUpdate {
                        approved: Some(true),
                        ..ReviewUpdate::default()
                    }
                } else {
                    ReviewUpdate {
                        note: Some(answer),
                        ..ReviewUpdate::default()
                    }
                })
            },
        )
        .agent_node(
            "revise",
            writer,
            |review: &Review| {
                let note = review.notes.last().cloned().unwrap_or_default();
                vec![Message::user(format!("Revise:\n{}\nNote: {note}", review.draft))]
            },
            written,
        )
        .edge(START, "draft")
        .edge("draft", "review")
        .conditional_edge("review", ["revise", END], move |review: &Review| {
            if review.approved || review.rounds >= max_rounds {
                END
            } else {
                "revise"
            }
        })
        .edge("revise", "review")
        .compile()
        .unwrap()
}

fn agent(model: &Arc<ScriptedModel>) -> Agent {
    Agent::builder()
        .shared_model(Arc::clone(model) as Arc<dyn Model>)
        .build()
        .unwrap()
}

fn topic() -> Review {
    Review {
        topic: "Rust".into(),
        ..Review::default()
    }
}

#[tokio::test]
async fn draft_review_revise_until_approved() {
    let writer = Arc::new(ScriptedModel::new([
        Turn::text("v1 long and repeated"),
        Turn::text("v2 short"),
    ]));
    let reviewer = Arc::new(ScriptedModel::new([Turn::text("Too long."), Turn::text("APPROVED")]));
    let graph = review_graph(agent(&writer), agent(&reviewer), 3);
    let outcome = graph.invoke(topic(), CancellationToken::new()).await.unwrap();

    assert_eq!(outcome.path, ["draft", "review", "revise", "review"]);
    assert_eq!(
        outcome.state,
        Review {
            topic: "Rust".into(),
            draft: "v2 short".into(),
            notes: vec!["Too long.".into()],
            approved: true,
            rounds: 2
        }
    );
    // Each agent got what its node prepared from the state at that point.
    let sent = writer.requests();
    assert_eq!(sent[0].messages, [Message::user("Write about Rust.")]);
    assert_eq!(
        sent[1].messages,
        [Message::user("Revise:\nv1 long and repeated\nNote: Too long.")]
    );
    assert_eq!(reviewer.requests()[1].messages, [Message::user("Review:\nv2 short")]);
}

#[tokio::test]
async fn the_round_limit_ends_a_review_that_never_approves() {
    let writer = Arc::new(ScriptedModel::new((1..=5).map(|n| Turn::text(format!("v{n}")))));
    let reviewer = Arc::new(ScriptedModel::new((1..=5).map(|n| Turn::text(format!("note {n}")))));
    let outcome = review_graph(agent(&writer), agent(&reviewer), 2)
        .invoke(topic(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.path, ["draft", "review", "revise", "review"]);
    assert!(!outcome.state.approved);
    assert_eq!(
        (outcome.state.rounds, outcome.state.notes.len()),
        (2, 2),
        "the notes append, round after round"
    );
    assert_eq!(outcome.state.draft, "v2");
}

#[tokio::test]
async fn an_agent_that_fails_fails_its_node() {
    let writer = Arc::new(ScriptedModel::new([
        Turn::new().error(ErrorKind::Provider, "overloaded")
    ]));
    let reviewer = Arc::new(ScriptedModel::new([]));
    let error = review_graph(agent(&writer), agent(&reviewer), 3)
        .invoke(topic(), CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!((error.kind(), error.message()), (ErrorKind::Provider, "overloaded"));
    assert!(reviewer.requests().is_empty(), "the graph stopped at the failing node");
}

#[tokio::test]
async fn whole_state_nodes_and_update_nodes_mix() {
    let graph = StateGraph::new()
        .node("whole", |mut review: Review, _ctx| async move {
            review.draft = "set whole".into();
            Ok(review)
        })
        .update_node("partial", |review: Review, _ctx| async move {
            assert_eq!(review.draft, "set whole", "an update node sees the state so far");
            Ok(ReviewUpdate {
                note: Some("added".into()),
                ..ReviewUpdate::default()
            })
        })
        .edge(START, "whole")
        .edge("whole", "partial")
        .edge("partial", END)
        .compile()
        .unwrap();
    let state = graph.invoke(topic(), CancellationToken::new()).await.unwrap().state;
    assert_eq!(
        (state.draft.as_str(), state.notes.as_slice()),
        ("set whole", ["added".to_owned()].as_slice())
    );
    assert_eq!(state.topic, "Rust", "fields the update does not carry are kept");
}
