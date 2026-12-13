//! The events every level streams: a model call, an agent, a graph, a team.
//!
//! A stream yields `Result<Event, Error>` and ends after an error. A failed tool is not a stream error: it is a
//! [`Event::ToolResult`] with `is_error` set.
//!
//! JSON shape, one object per event, tagged by `"type"`:
//!
//! ```json
//! {"type": "text_delta", "text": "Hel"}
//! {"type": "tool_call_started", "id": "call_1", "name": "read_file"}
//! {"type": "tool_call_input_delta", "id": "call_1", "json": "{\"pa"}
//! {"type": "tool_call_ready", "id": "call_1", "name": "read_file", "input": {"path": "a"}}
//! {"type": "message_finished", "message": {"role": "assistant", "content": []}, "stop_reason": "tool_use",
//!  "usage": {"input_tokens": 12, "output_tokens": 3}}
//! ```
//!
//! [`Error`]: crate::Error

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::{ToolResultContent, ToolUseId};
use crate::message::Message;
use crate::usage::{StopReason, Usage};

/// One step of a run, as it happens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Event {
    /// More answer text.
    TextDelta {
        /// The new text.
        text: String,
    },
    /// More visible reasoning.
    ThinkingDelta {
        /// The new reasoning text.
        thinking: String,
    },
    /// The model began a tool call; its arguments follow.
    ToolCallStarted {
        /// The id of the call.
        id: ToolUseId,
        /// The name of the tool.
        name: String,
    },
    /// More of a tool call's argument JSON, as streamed: a fragment, not valid JSON on its own.
    ToolCallInputDelta {
        /// The id of the call.
        id: ToolUseId,
        /// The fragment.
        json: String,
    },
    /// A tool call's arguments are complete and parsed.
    ToolCallReady {
        /// The id of the call.
        id: ToolUseId,
        /// The name of the tool.
        name: String,
        /// The arguments.
        input: Value,
    },
    /// A tool call ran.
    ToolResult {
        /// The id of the call it answers.
        tool_use_id: ToolUseId,
        /// What the tool returned.
        content: Vec<ToolResultContent>,
        /// Whether the call failed; the content then says why.
        #[serde(default, skip_serializing_if = "crate::content::is_false")]
        is_error: bool,
    },
    /// A model message is complete: the assembled message, why it stopped, and what it used.
    MessageFinished {
        /// The whole assistant message, `provider_data` included.
        message: Message,
        /// Why the provider stopped.
        stop_reason: StopReason,
        /// Tokens used by this call.
        usage: Usage,
    },
}
