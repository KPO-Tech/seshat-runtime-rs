//! A small coding helper: an agent with the file tools and `grep`, working in a directory, against a real provider.
//!
//! ```sh
//! # An OpenAI-compatible host (OpenAI, z.ai, DeepSeek, OpenRouter, a local server...):
//! SESHAT_PROVIDER=openai SESHAT_BASE_URL=https://api.z.ai/api/paas/v4 SESHAT_API_KEY=... SESHAT_MODEL=glm-4.7 \
//!   cargo run -p seshat-agent-loop --example agent -- "What does this crate do?"
//!
//! # The Anthropic Messages API:
//! SESHAT_PROVIDER=anthropic SESHAT_BASE_URL=https://api.anthropic.com/v1 SESHAT_API_KEY=... \
//!   SESHAT_MODEL=claude-sonnet-5-5 cargo run -p seshat-agent-loop --example agent -- "Summarize README.md"
//!
//! # No network: a scripted model lists the directory and answers (a smoke test of the whole path):
//! SESHAT_PROVIDER=scripted cargo run -p seshat-agent-loop --example agent -- "anything"
//! ```
//!
//! It works in `SESHAT_WORKDIR` (default: the current directory). Its policy is the default one: reading runs, and
//! each `write_file` or `edit_file` is asked in the terminal (`o` once, `t` for the rest of the run, anything else
//! refuses); `SESHAT_AUTO=1` lets it change files without asking. There is no shell tool. Ctrl-C cancels.

// An example program: printing is its job, and a missing variable may stop it.
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic
)]

use std::io::Write as _;
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt;
use serde_json::json;
use seshat_agent_loop::approval::{ChannelApprover, approval_channel};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentEvent, Limits};
use seshat_agent_tools::ToolRegistry;
use seshat_core_types::{Event, Message, ToolResultContent};
use seshat_model_api::anthropic::{AnthropicConfig, AnthropicModel};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
use seshat_model_api::{CancellationToken, Model, ScriptedModel, Turn};
use seshat_tools_files::fs::{self, Grep};

const INSTRUCTIONS: &str = "You help with the files of the working directory. Look before you answer: list, search \
and read files with your tools. Change a file only when the user asks for it. Answer briefly.";

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name} (see the top of examples/agent.rs)"))
}

fn model() -> Arc<dyn Model> {
    match std::env::var("SESHAT_PROVIDER").as_deref() {
        Ok("openai") => {
            let config =
                OpenAiConfig::new(var("SESHAT_BASE_URL"), var("SESHAT_MODEL")).with_api_key(var("SESHAT_API_KEY"));
            Arc::new(OpenAiModel::new(config).expect("the OpenAI configuration"))
        }
        Ok("anthropic") => {
            let config =
                AnthropicConfig::new(var("SESHAT_BASE_URL"), var("SESHAT_MODEL")).with_api_key(var("SESHAT_API_KEY"));
            Arc::new(AnthropicModel::new(config).expect("the Anthropic configuration"))
        }
        Ok("scripted") => Arc::new(ScriptedModel::new([
            Turn::tool_call("call_1", "list_dir", json!({})),
            Turn::text("That is what this directory holds (a scripted answer: no model was called)."),
        ])),
        _ => panic!("set SESHAT_PROVIDER to openai, anthropic or scripted"),
    }
}

/// Asks each approval in the terminal, one at a time.
fn terminal_approver() -> ChannelApprover {
    let (approver, mut pending) = approval_channel(1);
    tokio::spawn(async move {
        while let Some(approval) = pending.recv().await {
            let request = approval.request();
            eprint!(
                "\n?? run {} {}? [o]nce, [t]his tool for the run, anything else refuses: ",
                request.name, request.input
            );
            let answer = tokio::task::spawn_blocking(|| {
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .map(|_| line.trim().to_lowercase())
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            match answer.as_str() {
                "o" | "y" => approval.approve(),
                "t" | "a" => approval.approve_always(),
                _ => approval.deny("the user refused"),
            }
        }
    });
    approver
}

#[tokio::main]
async fn main() {
    let task: Vec<String> = std::env::args().skip(1).collect();
    let task = if task.is_empty() {
        "What is in this directory?".to_owned()
    } else {
        task.join(" ")
    };
    let workdir = std::env::var("SESHAT_WORKDIR").unwrap_or_else(|_| ".".to_owned());

    let mut tools = ToolRegistry::new();
    fs::register_all(&mut tools).unwrap();
    tools.register_typed(Grep::default()).unwrap();
    let agent = Agent::builder()
        .shared_model(model())
        .instructions(INSTRUCTIONS)
        .tools(tools)
        .limits(Limits::default().with_max_turns(30))
        .permissions(if std::env::var("SESHAT_AUTO").as_deref() == Ok("1") {
            Policy::auto()
        } else {
            Policy::default()
        })
        .working_dir(&workdir)
        .approver(terminal_approver())
        .build()
        .unwrap();

    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                eprintln!("\n[cancelling]");
                cancel.cancel();
            }
        }
    });

    let started = Instant::now();
    let mut stream = agent.stream(vec![Message::user(task)], cancel);
    let mut stdout = std::io::stdout();
    while let Some(event) = stream.next().await {
        match event {
            Ok(AgentEvent::Step(Event::TextDelta { text })) => {
                print!("{text}");
                let _ = stdout.flush();
            }
            Ok(AgentEvent::Step(Event::ToolCallReady { name, input, .. })) => eprintln!("\n-> {name} {input}"),
            Ok(AgentEvent::Step(Event::ToolResult { content, is_error, .. })) => {
                let text: String = content
                    .iter()
                    .filter_map(|part| match part {
                        ToolResultContent::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let first = text.lines().next().unwrap_or("");
                let lines = text.lines().count();
                eprintln!(
                    "<- {}{first}{}",
                    if is_error { "error: " } else { "" },
                    if lines > 1 { " [...]" } else { "" }
                );
            }
            Ok(AgentEvent::Denied { name, reason, .. }) => eprintln!("<- {name} denied: {reason}"),
            Ok(AgentEvent::Done(outcome)) => {
                println!();
                eprintln!(
                    "[{:?} after {} model calls, {} tokens in, {} out, {:.1} s{}]",
                    outcome.stop,
                    outcome.turns,
                    outcome.usage.total_input_tokens(),
                    outcome.usage.output_tokens,
                    started.elapsed().as_secs_f64(),
                    outcome.error.map(|error| format!(": {error}")).unwrap_or_default()
                );
            }
            Ok(_) => {}
            Err(error) => eprintln!("\n[error: {error}]"),
        }
    }
}
