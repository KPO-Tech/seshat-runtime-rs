//! Teams of the Seshat agent library: agents that call other agents, and the usual ways to make them work together.
//!
//! The patterns ([`pipeline`], [`parallel`], [`supervisor`], [`handoff`]) are graphs over a [`TeamState`]: compile
//! one and invoke it with the task. Their examples run on scripted models (`cargo run -p seshat-agent-team --example
//! pipeline`, and `parallel`, `supervisor`, `handoff`); `examples/live.rs` runs a supervisor on a real provider.
//!
//! An [`AgentTool`] lets a parent agent hand a task to a child agent as one tool call. The child runs under the
//! parent's [`Authority`]: it never gets a tool, a permission, a directory, time or tokens its parents lack, and the
//! parent's cancellation stops it.
//!
//! ```
//! use seshat_agent_loop::{Agent, Stop};
//! use seshat_core_types::Message;
//! use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
//! use seshat_agent_team::AgentTool;
//! use seshat_agent_tools::ToolRegistry;
//! use serde_json::json;
//!
//! # tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
//! let researcher = Agent::builder().model(ScriptedModel::new([Turn::text("Rust 1.0 came out in 2015.")])).build().unwrap();
//! let mut tools = ToolRegistry::new();
//! tools.register(AgentTool::new("researcher", "Finds facts.", researcher).into_shared()).unwrap();
//! let lead = Agent::builder()
//!     .model(ScriptedModel::new([
//!         Turn::tool_call("c1", "researcher", json!({"task": "When did Rust 1.0 come out?"})),
//!         Turn::text("In 2015."),
//!     ]))
//!     .permissions(seshat_agent_loop::permissions::Policy::auto())
//!     .tools(tools)
//!     .build()
//!     .unwrap();
//! let outcome = lead.run(vec![Message::user("When?")], CancellationToken::new()).await.unwrap();
//! assert_eq!(outcome.stop, Stop::Finished);
//! assert_eq!(outcome.final_text(), "In 2015.");
//! # });
//! ```

mod patterns;
mod subagents;

use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_loop::authority::Authority;
use seshat_agent_loop::{Agent, Stop};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::{Message, ToolSpec};

pub use patterns::{
    Contribution, FAN_OUT, Member, TRANSFER_PREFIX, TeamState, handoff, parallel, pipeline, supervisor,
};
pub use subagents::{AgentType, ChildEvent, ChildObserver, RunningChildren, SubAgentLimits, SubAgents, ToolAccess};

/// A child agent offered to a parent as a tool taking `{ "task": string }`. It returns the child's final answer, or
/// an error output when the child does not finish.
#[derive(Clone, Debug)]
pub struct AgentTool {
    spec: ToolSpec,
    agent: Agent,
}

impl AgentTool {
    /// `agent` as the tool `name`; `description` tells the parent's model what the agent is for.
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>, agent: Agent) -> Self {
        let schema = json!({
            "type": "object",
            "properties": {
                "task": {"type": "string", "description": "What the agent should do, with everything it needs to know."}
            },
            "required": ["task"],
            "additionalProperties": false
        });
        Self {
            spec: ToolSpec::new(name, description, schema),
            agent,
        }
    }

    /// The tool, ready for [`seshat_agent_tools::ToolRegistry::register`].
    #[must_use]
    pub fn into_shared(self) -> Arc<dyn Tool> {
        Arc::new(self)
    }

    async fn run(&self, input: Value, ctx: &ToolContext) -> ToolOutput {
        let Some(task) = input.get("task").and_then(Value::as_str) else {
            return ToolOutput::error("`task` must be a string");
        };
        let Some(authority) = Authority::of(ctx) else {
            return ToolOutput::error("an agent tool runs only inside an agent run, under its authority");
        };
        let history = vec![Message::user(task)];
        match self.agent.run_under(authority, history, ctx.cancel.child_token()).await {
            Err(error) => ToolOutput::error(format!("the agent did not start: {}", error.message())),
            Ok(outcome) => {
                let text = outcome.final_text();
                let cost = outcome.cost;
                let output = match outcome.stop {
                    Stop::Finished => ToolOutput::text(text),
                    Stop::Failed(_) => {
                        ToolOutput::error(format!("the agent failed: {}", outcome.error.unwrap_or_default()))
                    }
                    stop => ToolOutput::error(format!(
                        "the agent stopped before it finished ({stop:?}); its last answer: {text}"
                    )),
                };
                // What the child spent counts in the parent's cost, finished or not.
                match cost {
                    Some(cost) => output.with_cost(cost),
                    None => output,
                }
            }
        }
    }
}

impl Tool for AgentTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(self.run(input, ctx))
    }

    fn delegates(&self) -> bool {
        true
    }
}
