//! The blocks a message is made of: text, images, tool calls, tool results and thinking.
//!
//! The JSON shape is part of the contract (sessions are saved in it). Every block is an object tagged by `"type"`:
//!
//! ```json
//! {"type": "text", "text": "Hello"}
//! {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0..."}}
//! {"type": "tool_use", "id": "call_1", "name": "read_file", "input": {"path": "README.md"}}
//! {"type": "tool_result", "tool_use_id": "call_1", "content": [{"type": "text", "text": "..."}]}
//! {"type": "tool_result", "tool_use_id": "call_2", "content": [{"type": "text", "text": "not found"}], "is_error": true}
//! {"type": "thinking", "thinking": "The user wants...", "provider_data": {"signature": "..."}}
//! ```

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The id that ties a tool call to its result. Providers choose it; it is kept as given.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolUseId(String);

impl ToolUseId {
    /// Wraps an id given by a provider.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ToolUseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ToolUseId {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}

impl From<String> for ToolUseId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

/// Where the bytes of an image come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ImageSource {
    /// The image itself, base64-encoded (standard alphabet, no `data:` prefix).
    Base64 {
        /// The image's media type, for example `image/png`.
        media_type: String,
        /// The base64 text.
        data: String,
    },
    /// An image the provider fetches from a URL.
    Url {
        /// The address of the image.
        url: String,
    },
}

/// One part of a tool result: tools may return text, images, or both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolResultContent {
    /// Text returned by the tool.
    Text {
        /// The text.
        text: String,
    },
    /// An image returned by the tool, such as a screenshot.
    Image {
        /// Where the image's bytes are.
        source: ImageSource,
    },
}

/// One block of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ContentBlock {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// An image, in a user message.
    Image {
        /// Where the image's bytes are.
        source: ImageSource,
    },
    /// A call the model asks the host to run.
    ToolUse {
        /// The id the result must carry.
        id: ToolUseId,
        /// The name of the tool.
        name: String,
        /// The tool's arguments, as the model wrote them.
        input: Value,
        /// What the provider needs back with this block on the next turn, kept untouched.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_data: Option<Value>,
    },
    /// The result of a tool call, sent back to the model in a user message.
    ToolResult {
        /// The id of the call this answers.
        tool_use_id: ToolUseId,
        /// What the tool returned.
        content: Vec<ToolResultContent>,
        /// Whether the call failed; the content then says why.
        #[serde(default, skip_serializing_if = "is_false")]
        is_error: bool,
    },
    /// The model's visible reasoning.
    Thinking {
        /// The reasoning text.
        thinking: String,
        /// What the provider needs back with this block on the next turn (a signature), kept untouched.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_data: Option<Value>,
    },
}

// serde's `skip_serializing_if` passes a reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

impl ContentBlock {
    /// A text block.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// A successful tool result made of text.
    #[must_use]
    pub fn tool_result(tool_use_id: impl Into<ToolUseId>, text: impl Into<String>) -> Self {
        Self::ToolResult {
            tool_use_id: tool_use_id.into(),
            content: vec![ToolResultContent::Text { text: text.into() }],
            is_error: false,
        }
    }

    /// A failed tool result: `text` tells the model what went wrong.
    #[must_use]
    pub fn tool_error(tool_use_id: impl Into<ToolUseId>, text: impl Into<String>) -> Self {
        Self::ToolResult {
            tool_use_id: tool_use_id.into(),
            content: vec![ToolResultContent::Text { text: text.into() }],
            is_error: true,
        }
    }

    /// The block's text, if it is a text block.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            _ => None,
        }
    }
}
