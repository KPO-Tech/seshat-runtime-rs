//! Tools whose arguments are a Rust type: the schema is generated, the arguments decoded.

use std::future::Future;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use seshat_core_types::ToolSpec;

use crate::{Tool, ToolContext, ToolFuture, ToolOutput};

/// A tool whose arguments are the Rust type `Args`. [`Typed`] turns it into a [`Tool`].
///
/// The doc comments of `Args` and its fields become the descriptions in the schema the model reads.
///
/// ```
/// use schemars::JsonSchema;
/// use serde::Deserialize;
/// use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
///
/// /// Arguments of `greet`.
/// #[derive(Deserialize, JsonSchema)]
/// struct GreetArgs {
///     /// Who to greet.
///     name: String,
/// }
///
/// struct Greet;
///
/// impl TypedTool for Greet {
///     type Args = GreetArgs;
///
///     fn name(&self) -> &'static str {
///         "greet"
///     }
///
///     fn description(&self) -> &'static str {
///         "Greets someone by name."
///     }
///
///     async fn run(&self, args: GreetArgs, _ctx: &ToolContext) -> ToolOutput {
///         ToolOutput::text(format!("Hello, {}!", args.name))
///     }
/// }
/// ```
pub trait TypedTool: Send + Sync + 'static {
    /// The arguments, decoded from the model's JSON.
    type Args: DeserializeOwned + JsonSchema + Send;

    /// The name the model calls the tool by.
    fn name(&self) -> &str;

    /// What the tool does and when to use it, written for the model.
    fn description(&self) -> &str;

    /// Runs one call with decoded arguments.
    fn run(&self, args: Self::Args, ctx: &ToolContext) -> impl Future<Output = ToolOutput> + Send;

    /// Whether the tool changes nothing; see [`Tool::read_only`]. Default: `false`.
    fn read_only(&self) -> bool {
        false
    }
}

/// A [`TypedTool`] as a [`Tool`]: its spec, generated once, and the decoding of its arguments.
#[derive(Debug)]
pub struct Typed<T> {
    tool: T,
    spec: ToolSpec,
}

impl<T: TypedTool> Typed<T> {
    /// Wraps `tool`, generating its schema from `T::Args`.
    #[must_use]
    pub fn new(tool: T) -> Self {
        let spec = ToolSpec::new(tool.name(), tool.description(), schema_of::<T::Args>());
        Self { tool, spec }
    }

    /// The wrapped tool.
    #[must_use]
    pub fn inner(&self) -> &T {
        &self.tool
    }
}

impl<T: TypedTool> Tool for Typed<T> {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn read_only(&self) -> bool {
        self.tool.read_only()
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match serde_json::from_value::<T::Args>(input) {
                Ok(args) => self.tool.run(args, ctx).await,
                Err(error) => ToolOutput::error(format!("invalid arguments for `{}`: {error}", self.spec.name)),
            }
        })
    }
}

/// The JSON schema of `T`, cleaned for model providers: no `$schema` or `title` (noise to the model), and an object
/// schema always has `properties` (some providers require it, even when empty).
pub(crate) fn schema_of<T: JsonSchema>() -> Value {
    let mut schema = schemars::schema_for!(T).to_value();
    if let Value::Object(fields) = &mut schema {
        fields.remove("$schema");
        fields.remove("title");
        if fields.get("type").and_then(Value::as_str) == Some("object") && !fields.contains_key("properties") {
            fields.insert("properties".to_owned(), Value::Object(Map::new()));
        }
    }
    schema
}
