//! Messages: who speaks, and the blocks they say.
//!
//! JSON shape: `{"role": "user", "content": [ ...blocks... ]}`. See [`crate::content`] for the blocks.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::{ContentBlock, ToolResultContent, ToolUseId};

/// Who a message is from.
///
/// There is no system role: instructions are a field of the model request. Tool results are sent in a `User` message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The person, or the host speaking for them (tool results included).
    User,
    /// The model.
    Assistant,
}

/// A message of a conversation.
///
/// ```
/// use seshat_core_types::{ContentBlock, Message, Role};
///
/// let question = Message::user("What is in README.md?");
/// assert_eq!(question.role, Role::User);
/// assert_eq!(question.text(), "What is in README.md?");
///
/// let result = Message::new(Role::User, vec![ContentBlock::tool_result("call_1", "# Seshat")]);
/// assert_eq!(result.tool_results().count(), 1);
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Who the message is from.
    pub role: Role,
    /// What it says, in order.
    pub content: Vec<ContentBlock>,
}

/// A tool call read from a message: borrowed parts of a [`ContentBlock::ToolUse`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolUse<'a> {
    /// The id its result must carry.
    pub id: &'a ToolUseId,
    /// The name of the tool.
    pub name: &'a str,
    /// The arguments.
    pub input: &'a Value,
}

/// A tool result read from a message: borrowed parts of a [`ContentBlock::ToolResult`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolResult<'a> {
    /// The id of the call it answers.
    pub tool_use_id: &'a ToolUseId,
    /// What the tool returned.
    pub content: &'a [ToolResultContent],
    /// Whether the call failed.
    pub is_error: bool,
}

impl Message {
    /// A message from `role` made of `content`.
    #[must_use]
    pub fn new(role: Role, content: Vec<ContentBlock>) -> Self {
        Self { role, content }
    }

    /// A user message made of one text block.
    #[must_use]
    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User, vec![ContentBlock::text(text)])
    }

    /// An assistant message made of one text block.
    #[must_use]
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::Assistant, vec![ContentBlock::text(text)])
    }

    /// All text blocks, joined in order with no separator. Other blocks are skipped.
    #[must_use]
    pub fn text(&self) -> String {
        self.content.iter().filter_map(ContentBlock::as_text).collect()
    }

    /// The tool calls of the message, in order.
    pub fn tool_uses(&self) -> impl Iterator<Item = ToolUse<'_>> {
        self.content.iter().filter_map(|block| match block {
            ContentBlock::ToolUse { id, name, input, .. } => Some(ToolUse { id, name, input }),
            _ => None,
        })
    }

    /// The tool results of the message, in order.
    pub fn tool_results(&self) -> impl Iterator<Item = ToolResult<'_>> {
        self.content.iter().filter_map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => Some(ToolResult {
                tool_use_id,
                content,
                is_error: *is_error,
            }),
            _ => None,
        })
    }
}
