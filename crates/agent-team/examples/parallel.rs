//! A parallel team on scripted models: two reviewers at once, then a merger.
//!
//! ```sh
//! cargo run -p seshat-agent-team --example parallel
//! ```

// An example program: printing is its job.
#![allow(clippy::print_stdout, clippy::unwrap_used)]

use std::sync::Arc;

use serde_json::json;
use seshat_agent_graph::{CancellationToken, StateGraph};
use seshat_agent_loop::Agent;
use seshat_agent_team::{Member, TeamState, parallel};
use seshat_model_api::{ScriptedModel, Turn};

fn member(name: &str, turns: impl IntoIterator<Item = Turn>) -> Member {
    let agent = Agent::builder()
        .shared_model(Arc::new(ScriptedModel::new(turns)))
        .build()
        .unwrap();
    Member::new(name, format!("the {name}"), agent)
}

#[allow(dead_code)]
fn transfer(to: &str) -> Turn {
    Turn::tool_call("t1", format!("transfer_to_{to}"), json!({}))
}

/// Runs `graph` on `task` and prints who worked, in order, and what they said.
async fn show(graph: StateGraph<TeamState>, task: &str) {
    let outcome = graph
        .compile()
        .unwrap()
        .invoke(TeamState::new(task), CancellationToken::new())
        .await
        .unwrap();
    println!("task: {task}");
    println!("path: {}", outcome.path.join(" -> "));
    for piece in &outcome.state.work {
        println!("[{}] {}", piece.member, piece.text);
    }
    println!("answer: {}", outcome.state.answer().unwrap_or_default());
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let team = parallel(
        [
            member("security", [Turn::text("Check who can call the new endpoint.")]),
            member(
                "performance",
                [Turn::text("The loop queries the database once per item.")],
            ),
        ],
        member(
            "merger",
            [Turn::text("Two fixes: restrict the endpoint, batch the queries.")],
        ),
    )
    .unwrap();
    show(team, "Review this change.").await;
}
