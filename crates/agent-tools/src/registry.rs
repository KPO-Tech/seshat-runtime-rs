//! The set of tools an agent offers, and the one place calls go through.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use futures_util::FutureExt;
use serde_json::Value;
use seshat_core_types::{Error, ErrorKind, ToolSpec};

use crate::{Tool, ToolContext, ToolOutput, Typed, TypedTool};

/// The tools an agent offers, by name, in the order they were registered.
///
/// [`ToolRegistry::call`] always returns a [`ToolOutput`]: an unknown tool, unreadable arguments, a panic or a
/// cancellation become an error output the model reads.
///
/// ```
/// use serde_json::json;
/// use seshat_agent_tools::{CancellationToken, ToolContext, ToolRegistry};
///
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// let registry = ToolRegistry::new();
/// let ctx = ToolContext::new(".", CancellationToken::new());
/// let output = registry.call("missing", json!({}), &ctx).await;
/// assert!(output.is_error);
/// assert_eq!(output.text_content(), "there is no tool named `missing`; there are no tools");
/// # });
/// ```
#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
    specs: Vec<ToolSpec>,
    by_name: HashMap<String, usize>,
}

impl ToolRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `tool`.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`] error when a tool of that name exists, when the name is one providers reject
    /// (they accept 1 to 64 ASCII letters, digits, `_` and `-`), or when the input schema is not an object schema.
    pub fn register(&mut self, tool: Arc<dyn Tool>) -> seshat_core_types::Result<()> {
        let spec = tool.spec();
        check_name(&spec.name)?;
        if self.by_name.contains_key(&spec.name) {
            return Err(invalid(format!("a tool named `{}` is already registered", spec.name)));
        }
        if spec.input_schema.get("type").and_then(Value::as_str) != Some("object") {
            return Err(invalid(format!(
                "the input schema of `{}` must be an object schema",
                spec.name
            )));
        }
        self.by_name.insert(spec.name.clone(), self.tools.len());
        self.specs.push(spec.clone());
        self.tools.push(tool);
        Ok(())
    }

    /// Adds a typed tool; see [`ToolRegistry::register`].
    ///
    /// # Errors
    ///
    /// As [`ToolRegistry::register`].
    pub fn register_typed<T: TypedTool>(&mut self, tool: T) -> seshat_core_types::Result<()> {
        self.register(Arc::new(Typed::new(tool)))
    }

    /// The specs of every tool, in registration order: what the model request carries.
    #[must_use]
    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }

    /// The tool named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.by_name.get(name).map(|&index| &self.tools[index])
    }

    /// Whether the tool named `name` exists and is read-only.
    #[must_use]
    pub fn is_read_only(&self, name: &str) -> bool {
        self.get(name).is_some_and(|tool| tool.read_only())
    }

    /// Whether the tool named `name` exists and only starts another agent; see [`Tool::delegates`].
    #[must_use]
    pub fn delegates(&self, name: &str) -> bool {
        self.get(name).is_some_and(|tool| tool.delegates())
    }

    /// The names of every tool, in registration order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.specs.iter().map(|spec| spec.name.as_str())
    }

    /// How many tools there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Whether there is no tool.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Runs the tool `name` with `input`, which must be a JSON object (`null` counts as `{}`). Never fails: every
    /// problem is an error output.
    pub async fn call(&self, name: &str, input: Value, ctx: &ToolContext) -> ToolOutput {
        let Some(tool) = self.get(name) else {
            return ToolOutput::error(self.unknown(name));
        };
        // When the model's JSON had plain mistakes, it is read anyway and told how (so it writes valid JSON next time).
        let mut repaired = None;
        let input = match input {
            Value::Object(_) => input,
            // Some models send `null` for a tool without arguments.
            Value::Null => Value::Object(serde_json::Map::new()),
            // What the providers keep when the model's argument JSON does not parse.
            Value::String(raw) => {
                if let Some(object) = crate::repair::repair(&raw) {
                    let read = Value::Object(object);
                    repaired = Some(format!(
                        "(Your arguments were not valid JSON: {}. They were read as {read}. The call ran: do not send it again. Write valid JSON next time.)",
                        preview(&raw)
                    ));
                    read
                } else {
                    return ToolOutput::error(format!(
                        "the arguments for `{name}` are not valid JSON: {}. Send them again as a JSON object, every text \
                     value in double quotes{}",
                        preview(&raw),
                        example(tool.spec())
                    ));
                }
            }
            // Every schema is an object schema (`register` checks it). Without this, serde would read an array as
            // the fields in order.
            other => {
                return ToolOutput::error(format!(
                    "the arguments for `{name}` must be a JSON object, not {}",
                    kind_of(&other)
                ));
            }
        };
        if ctx.cancel.is_cancelled() {
            return cancelled(name);
        }
        let call = AssertUnwindSafe(tool.call(input, ctx)).catch_unwind();
        let mut output = tokio::select! {
            () = ctx.cancel.cancelled() => cancelled(name),
            output = call => output.unwrap_or_else(|_| ToolOutput::error(format!("the tool `{name}` failed unexpectedly"))),
        };
        if let Some(note) = repaired {
            output.content.push(seshat_core_types::ToolResultContent::Text {
                text: format!("\n\n{note}"),
            });
        }
        output
    }

    fn unknown(&self, name: &str) -> String {
        if self.is_empty() {
            return format!("there is no tool named `{name}`; there are no tools");
        }
        let names: Vec<_> = self.names().map(|name| format!("`{name}`")).collect();
        format!("there is no tool named `{name}`; the tools are {}", names.join(", "))
    }
}

impl std::fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolRegistry")
            .field("tools", &self.names().collect::<Vec<_>>())
            .finish()
    }
}

fn check_name(name: &str) -> seshat_core_types::Result<()> {
    let valid = (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(invalid(format!(
            "`{name}` is not a valid tool name: use 1 to 64 ASCII letters, digits, `_` or `-`"
        )))
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// `, for example {...}`: the shape of valid arguments for a tool, its required fields (or its first one when none is
/// required) filled with a placeholder of their type; nothing when the schema names no field.
fn example(spec: &ToolSpec) -> String {
    let Some(properties) = spec.input_schema["properties"].as_object() else {
        return String::new();
    };
    let required: Vec<&str> = spec.input_schema["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let names: Vec<&String> = if required.is_empty() {
        properties.keys().take(1).collect()
    } else {
        properties
            .keys()
            .filter(|name| required.contains(&name.as_str()))
            .collect()
    };
    if names.is_empty() {
        return String::new();
    }
    let mut shown = serde_json::Map::new();
    for name in names {
        let schema = &properties[name.as_str()];
        // `["string", "null"]` for an optional field: the first type that is not null.
        let kind = match &schema["type"] {
            Value::String(kind) => kind.as_str(),
            Value::Array(kinds) => kinds
                .iter()
                .filter_map(Value::as_str)
                .find(|kind| *kind != "null")
                .unwrap_or(""),
            _ => "",
        };
        let placeholder = match kind {
            "integer" | "number" => Value::from(1),
            "boolean" => Value::Bool(true),
            "array" => Value::Array(Vec::new()),
            "object" => Value::Object(serde_json::Map::new()),
            _ => Value::String("...".to_owned()),
        };
        shown.insert(name.clone(), placeholder);
    }
    format!(", for example {}", Value::Object(shown))
}

fn cancelled(name: &str) -> ToolOutput {
    ToolOutput::error(format!("the call to `{name}` was cancelled"))
}

/// The start of a long text, so an error message stays short.
fn preview(text: &str) -> String {
    const LIMIT: usize = 200;
    match text.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidInput, message)
}
