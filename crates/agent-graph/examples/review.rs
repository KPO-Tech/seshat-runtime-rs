//! A graph of two agents: a writer drafts, a reviewer approves or sends a note, the writer revises, until the
//! reviewer approves or three rounds have passed.
//!
//! ```sh
//! cargo run -p seshat-agent-graph --example review
//! ```
//!
//! It runs offline on scripted models, so the conversation is fixed; with a real provider the same graph works with
//! `Agent::builder().model(...)` given a real model.

// An example program: printing is its job.
#![allow(clippy::print_stdout, clippy::unwrap_used)]

use seshat_agent_graph::{CancellationToken, CompiledGraph, END, GraphEvent, START, State, StateGraph, reduce};
use seshat_agent_loop::Agent;
use seshat_core_types::Message;
use seshat_model_api::{Model, ScriptedModel, Turn};

/// What the graph works on.
#[derive(Clone, Debug, Default)]
struct Review {
    topic: String,
    draft: String,
    notes: Vec<String>,
    approved: bool,
    rounds: u32,
}

/// What a node changes.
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

const MAX_ROUNDS: u32 = 3;

fn review_graph(writer: Agent, reviewer: Agent) -> CompiledGraph<Review> {
    StateGraph::new()
        .agent_node(
            "draft",
            writer.clone(),
            |review: &Review| {
                vec![Message::user(format!(
                    "Write a short paragraph about {}.",
                    review.topic
                ))]
            },
            |_, outcome| {
                Ok(ReviewUpdate {
                    draft: Some(outcome.final_text()),
                    new_round: true,
                    ..ReviewUpdate::default()
                })
            },
        )
        .agent_node(
            "review",
            reviewer,
            |review: &Review| {
                vec![Message::user(format!(
                    "Review this paragraph. Reply APPROVED if it is good; otherwise give one short note.\n\n{}",
                    review.draft
                ))]
            },
            |_, outcome| {
                let answer = outcome.final_text();
                Ok(if answer.trim_start().starts_with("APPROVED") {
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
                vec![Message::user(format!(
                    "Revise this paragraph.\n\nParagraph:\n{}\n\nNote:\n{note}",
                    review.draft
                ))]
            },
            |_, outcome| {
                Ok(ReviewUpdate {
                    draft: Some(outcome.final_text()),
                    new_round: true,
                    ..ReviewUpdate::default()
                })
            },
        )
        .edge(START, "draft")
        .edge("draft", "review")
        .conditional_edge("review", ["revise", END], |review: &Review| {
            if review.approved || review.rounds >= MAX_ROUNDS {
                END
            } else {
                "revise"
            }
        })
        .edge("revise", "review")
        .compile()
        .unwrap()
}

fn agent(model: impl Model + 'static, instructions: &str) -> Agent {
    Agent::builder()
        .model(model)
        .instructions(instructions)
        .build()
        .unwrap()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let writer = agent(
        ScriptedModel::new([
            Turn::text("Rust is a language that is fast and safe and also very fast, and it is safe."),
            Turn::text("Rust is fast and memory-safe without a garbage collector."),
        ]),
        "You write clear, short paragraphs.",
    );
    let reviewer = agent(
        ScriptedModel::new([
            Turn::text("It repeats itself: say each thing once."),
            Turn::text("APPROVED"),
        ]),
        "You review paragraphs strictly.",
    );
    let graph = review_graph(writer, reviewer);

    let start = Review {
        topic: "the Rust language".into(),
        ..Review::default()
    };
    let mut stream = graph.stream(start, CancellationToken::new());
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        match event.unwrap() {
            GraphEvent::NodeFinished { node, step, state } => {
                println!(
                    "{step}. {node}: draft = {:?}, notes = {:?}, approved = {}",
                    state.draft, state.notes, state.approved
                );
            }
            GraphEvent::Done(outcome) => {
                println!(
                    "\nfinal ({} steps, path {:?}):\n{}",
                    outcome.steps, outcome.path, outcome.state.draft
                );
            }
            _ => {}
        }
    }
}
