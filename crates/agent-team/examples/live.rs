//! A supervisor team on a real provider: a lead hands the question to a researcher and a critic, then answers.
//! Opt-in: it does nothing until `SESHAT_PROVIDER` is set.
//!
//! ```sh
//! # An OpenAI-compatible host (OpenAI, z.ai, DeepSeek, OpenRouter, a local server...):
//! SESHAT_PROVIDER=openai SESHAT_BASE_URL=https://api.z.ai/api/paas/v4 SESHAT_API_KEY=... SESHAT_MODEL=glm-4.7 \
//!   cargo run -p seshat-agent-team --example live -- "Is Rust a good first language?"
//!
//! # The Anthropic Messages API:
//! SESHAT_PROVIDER=anthropic SESHAT_BASE_URL=https://api.anthropic.com/v1 SESHAT_API_KEY=... \
//!   SESHAT_MODEL=claude-sonnet-5-5 cargo run -p seshat-agent-team --example live -- "Is Rust a good first language?"
//! ```
//!
//! The members have no tools: the lead picks them with its `transfer_to_*` tools only. At most 9 steps.

// An example program: printing is its job, and a missing variable may stop it.
#![allow(clippy::print_stdout, clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use seshat_agent_graph::CancellationToken;
use seshat_agent_loop::{Agent, Limits};
use seshat_agent_team::{Member, TeamState, supervisor};
use seshat_model_api::Model;
use seshat_model_api::anthropic::{AnthropicConfig, AnthropicModel};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name} (see the top of examples/live.rs)"))
}

fn model(provider: &str) -> Arc<dyn Model> {
    match provider {
        "openai" => {
            let config =
                OpenAiConfig::new(var("SESHAT_BASE_URL"), var("SESHAT_MODEL")).with_api_key(var("SESHAT_API_KEY"));
            Arc::new(OpenAiModel::new(config).expect("the OpenAI configuration"))
        }
        "anthropic" => {
            let config =
                AnthropicConfig::new(var("SESHAT_BASE_URL"), var("SESHAT_MODEL")).with_api_key(var("SESHAT_API_KEY"));
            Arc::new(AnthropicModel::new(config).expect("the Anthropic configuration"))
        }
        _ => panic!("set SESHAT_PROVIDER to openai or anthropic"),
    }
}

fn member(model: &Arc<dyn Model>, name: &str, description: &str, instructions: &str) -> Member {
    let agent = Agent::builder()
        .shared_model(Arc::clone(model))
        .instructions(instructions)
        .limits(Limits::default().with_max_turns(4))
        .build()
        .unwrap();
    Member::new(name, description, agent)
}

#[tokio::main]
async fn main() {
    let Ok(provider) = std::env::var("SESHAT_PROVIDER") else {
        println!(
            "Opt-in: set SESHAT_PROVIDER, SESHAT_BASE_URL, SESHAT_API_KEY and SESHAT_MODEL (see examples/live.rs)."
        );
        return;
    };
    let model = model(&provider);
    let task = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "Is Rust a good first language?".to_owned());
    let lead = member(
        &model,
        "lead",
        "Leads the team.",
        "You lead a small team. First hand the question to the researcher, then to the critic, each with a short \
         note of what to do. Once both have answered, answer the question yourself in three sentences, without \
         handing it to anyone.",
    );
    let researcher = member(
        &model,
        "researcher",
        "Gathers the facts for a question.",
        "List the facts that matter for the question, briefly.",
    );
    let critic = member(
        &model,
        "critic",
        "Points out what the work so far misses or gets wrong.",
        "Say what the work so far misses or gets wrong, briefly.",
    );
    let graph = supervisor(lead, [researcher, critic])
        .unwrap()
        .with_max_steps(9)
        .compile()
        .unwrap();
    let outcome = graph
        .invoke(TeamState::new(&task), CancellationToken::new())
        .await
        .unwrap();
    println!("path: {}", outcome.path.join(" -> "));
    for piece in &outcome.state.work {
        println!("\n[{}]\n{}", piece.member, piece.text);
    }
}
