//! What the model is told about a tool.
//!
//! JSON shape: `{"name": "read_file", "description": "...", "input_schema": {"type": "object", ...}}`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A tool as the model sees it: a name, what it does, and the JSON schema of its arguments.
///
/// ```
/// use seshat_core_types::ToolSpec;
/// use serde_json::json;
///
/// let spec = ToolSpec::new(
///     "read_file",
///     "Read a text file of the workspace.",
///     json!({
///         "type": "object",
///         "properties": {"path": {"type": "string", "description": "Path relative to the workspace."}},
///         "required": ["path"]
///     }),
/// );
/// assert_eq!(spec.name, "read_file");
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// The name the model calls the tool by.
    pub name: String,
    /// What the tool does and when to use it, written for the model.
    pub description: String,
    /// The JSON schema of the arguments, an object schema.
    pub input_schema: Value,
}

impl ToolSpec {
    /// A tool spec from its three parts.
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>, input_schema: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
        }
    }
}
