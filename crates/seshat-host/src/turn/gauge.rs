//! `get_context_remaining` (18.11): how full the conversation's context is, so a long job can decide to summarise, save its
//! findings to a file or ask the person to continue in a new conversation before the host compacts it.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

/// The name of the tool, for a host that defers it behind `tool_search`.
pub const CONTEXT_TOOL: &str = "get_context_remaining";

#[derive(Clone, Copy, Default)]
struct Reading {
    /// The context budget of the turn, in tokens.
    window: u64,
    /// The size at which the conversation is compacted.
    compact_at: u64,
    /// The size of the last model call, in tokens (measured when the provider said it, else estimated).
    used: u64,
}

/// What a session's turns know of their context: the turn sets the budget when it starts and the events of its model calls
/// set the size. Cloning gives another handle on the same reading.
#[derive(Clone, Default)]
pub(crate) struct Gauge {
    reading: Arc<Mutex<Reading>>,
}

impl Gauge {
    /// A turn starts with this budget and compaction threshold.
    pub(crate) fn begin(&self, window: u64, compact_at: u64) {
        let mut reading = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        reading.window = window;
        reading.compact_at = compact_at;
    }

    /// A model call had this size.
    pub(crate) fn used(&self, tokens: u64) {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner).used = tokens;
    }

    /// The tool.
    pub(crate) fn tool(&self) -> Arc<dyn Tool> {
        Arc::new(ContextTool {
            spec: ToolSpec::new(
                CONTEXT_TOOL,
                "How much of the context window this conversation uses: tokens used, the window, how much is left before the \
                 host compacts (summarises) the older part of the conversation, and the share used. Use it during a long job to \
                 decide when to save findings to a file or to tell the person to continue in a new conversation.",
                json!({"type": "object", "properties": {}}),
            ),
            gauge: self.clone(),
        })
    }

    fn describe(&self) -> String {
        let reading = *self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        if reading.window == 0 {
            return "The context size is not known yet.".to_owned();
        }
        let percent = reading.used.saturating_mul(100) / reading.window;
        let before = reading.compact_at.saturating_sub(reading.used);
        let mut text = format!(
            "Context used: about {} of {} tokens ({percent}%).\n",
            reading.used, reading.window
        );
        if reading.used >= reading.compact_at {
            text.push_str("The conversation is past the point where the host compacts it: older turns are summarised.");
        } else {
            let _ = write!(
                text,
                "About {before} tokens remain before the host compacts the older part of the conversation (at {} tokens).",
                reading.compact_at
            );
        }
        text
    }
}

struct ContextTool {
    spec: ToolSpec,
    gauge: Gauge,
}

impl Tool for ContextTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, _input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(std::future::ready(ToolOutput::text(self.gauge.describe())))
    }

    fn read_only(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_is_left_before_compaction() {
        let gauge = Gauge::default();
        assert!(gauge.describe().contains("not known"));
        gauge.begin(100_000, 80_000);
        gauge.used(20_000);
        let text = gauge.describe();
        assert!(
            text.contains("20000 of 100000 tokens (20%)") && text.contains("60000 tokens remain"),
            "{text}"
        );
        gauge.used(90_000);
        assert!(gauge.describe().contains("past the point"));
    }
}
