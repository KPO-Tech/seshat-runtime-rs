//! What a tool call returns.

use serde::Serialize;
use serde_json::Value;
use seshat_core_types::{ContentBlock, Cost, ImageSource, ToolResultContent, ToolUseId};

/// The result of a tool call: what the model reads, optional structured data for programs, and whether it failed.
///
/// ```
/// use seshat_agent_tools::ToolOutput;
/// use serde_json::json;
///
/// let ok = ToolOutput::json(&json!({"files": 3}));
/// assert_eq!(ok.text_content(), r#"{"files":3}"#);
/// assert_eq!(ok.structured, Some(json!({"files": 3})));
///
/// let failed = ToolOutput::error("no such file: a.txt");
/// assert!(failed.is_error);
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToolOutput {
    /// What the model reads: text and images.
    pub content: Vec<ToolResultContent>,
    /// The same result as data, for a program reading it (a graph node, a host). The model does not see it.
    pub structured: Option<Value>,
    /// Whether the call failed; the content then says why.
    pub is_error: bool,
    /// What the call cost, when the tool knows: a child agent's run, a paid service. The agent running the tool adds
    /// it to its own cost. The model does not see it.
    pub cost: Option<Cost>,
}

impl ToolOutput {
    /// A successful result made of `text`.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![ToolResultContent::Text { text: text.into() }],
            structured: None,
            is_error: false,
            cost: None,
        }
    }

    /// A failed call: `message` tells the model what went wrong and, when it can, how to do better.
    #[must_use]
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            is_error: true,
            ..Self::text(message)
        }
    }

    /// A successful result made of `value`: compact JSON text for the model, the value itself as `structured`.
    ///
    /// A value that cannot be represented as JSON (a map with non-string keys) gives an error output instead.
    #[must_use]
    pub fn json(value: &impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(value) => Self {
                structured: Some(value.clone()),
                ..Self::text(value.to_string())
            },
            Err(error) => Self::error(format!("the tool result could not be written as JSON: {error}")),
        }
    }

    /// Says what the call cost.
    #[must_use]
    pub fn with_cost(mut self, cost: Cost) -> Self {
        self.cost = Some(cost);
        self
    }

    /// Adds an image, such as a screenshot, after the text.
    #[must_use]
    pub fn with_image(mut self, source: ImageSource) -> Self {
        self.content.push(ToolResultContent::Image { source });
        self
    }

    /// All the text parts, joined.
    #[must_use]
    pub fn text_content(&self) -> String {
        self.content
            .iter()
            .filter_map(|part| match part {
                ToolResultContent::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The tool result block answering the call `id`, for the next user message.
    #[must_use]
    pub fn into_block(self, id: ToolUseId) -> ContentBlock {
        ContentBlock::ToolResult {
            tool_use_id: id,
            content: self.content,
            is_error: self.is_error,
        }
    }
}
