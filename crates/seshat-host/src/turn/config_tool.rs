//! `get_config` (18.21): what the turn is allowed and limited to, as the host set it up, so the agent can check instead of trying a
//! call to find out, and can tell the person why something was refused. Read-only: it changes nothing.

use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

/// The name of the tool, for a host that defers it behind `tool_search`.
pub const CONFIG_TOOL: &str = "get_config";

/// What the host knows of the turn when it starts.
pub(crate) struct TurnConfig {
    /// The permission mode of the turn, as a word.
    pub(crate) mode: &'static str,
    /// Whether the shells run in a sandbox, and whether commands there may use the network.
    pub(crate) sandbox: bool,
    pub(crate) sandbox_network: bool,
    /// Folders the file tools and the sandbox keep unreadable.
    pub(crate) denied_reads: Vec<String>,
    /// The most model calls the turn may make.
    pub(crate) max_turns: u32,
    /// The context budget of the turn, in tokens.
    pub(crate) context_tokens: u64,
}

struct ConfigTool {
    spec: ToolSpec,
    turn: Value,
}

/// The tool, with what the turn was set up with. The working directory is read when it is called, since `enter_worktree` moves it.
pub(crate) fn tool(config: &TurnConfig) -> Arc<dyn Tool> {
    Arc::new(ConfigTool {
        spec: ToolSpec::new(
            CONFIG_TOOL,
            "What this turn is allowed and limited to: the permission mode, the working directory, whether the shell is sandboxed (and \
             whether it has the network), the folders kept unreadable, the limits on calls and context. Read-only. Use it to check \
             before a call you suspect is refused, or to say why one was.",
            json!({"type": "object", "properties": {}}),
        ),
        turn: json!({
            "permission_mode": config.mode,
            "sandbox": {"enabled": config.sandbox, "network": config.sandbox_network},
            "unreadable_folders": config.denied_reads,
            "file_tools": "confined to the working directory (a path outside it is refused); secrets and git's own files ask first in smart mode",
            "limits": {"model_calls_per_turn": config.max_turns, "context_tokens": config.context_tokens},
        }),
    })
}

impl Tool for ConfigTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, _input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        let mut config = self.turn.clone();
        config["working_directory"] = json!(ctx.working_dir.display().to_string());
        let text = serde_json::to_string_pretty(&config).unwrap_or_default();
        Box::pin(std::future::ready(ToolOutput::text(text)))
    }

    fn read_only(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seshat_agent_tools::CancellationToken;

    #[tokio::test]
    async fn it_says_the_mode_the_sandbox_and_the_directory_it_is_called_in() {
        let config = TurnConfig {
            mode: "smart",
            sandbox: true,
            sandbox_network: false,
            denied_reads: vec!["/home/ana/.ssh".to_owned()],
            max_turns: 100,
            context_tokens: 200_000,
        };
        let tool = tool(&config);
        assert!(tool.read_only());
        let out = tool
            .call(json!({}), &ToolContext::new("/work/here", CancellationToken::new()))
            .await;
        let text = out.text_content();
        for needle in [
            "\"permission_mode\": \"smart\"",
            "/home/ana/.ssh",
            "\"model_calls_per_turn\": 100",
            "/work/here",
        ] {
            assert!(text.contains(needle), "{needle}: {text}");
        }
    }
}
