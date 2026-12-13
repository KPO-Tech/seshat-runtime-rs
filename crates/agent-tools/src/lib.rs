//! Tools for the Seshat agent library: the [`Tool`] trait, [`TypedTool`] for tools whose arguments are a Rust type
//! with a generated JSON schema, and the [`ToolRegistry`] an agent calls them through.
//!
//! A tool call never fails with an error type: whatever goes wrong (bad arguments, an unknown tool, a panic, a
//! cancellation) becomes a [`ToolOutput`] marked as an error, which the model reads and can act on.

mod context;
mod deferred;
mod output;
mod registry;
mod repair;
mod switch;
mod tool_search;
mod typed;

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;
use seshat_core_types::ToolSpec;

pub use context::{CallId, ToolContext, WorkDir};
pub use deferred::Deferred;
pub use output::ToolOutput;
pub use registry::ToolRegistry;
pub use schemars;
pub use switch::Switch;
pub use tokio_util::sync::CancellationToken;
pub use tool_search::{DEFAULT_RESULTS, MAX_RESULTS, ToolSearch, ToolSearchArgs};
pub use typed::{Typed, TypedTool};

/// The future a tool call returns.
pub type ToolFuture<'a> = Pin<Box<dyn Future<Output = ToolOutput> + Send + 'a>>;

/// A tool the model can call.
///
/// Most tools are easier to write as a [`TypedTool`]. Implement this trait directly when the arguments have no fixed
/// Rust type, for example for tools that come from an MCP server.
pub trait Tool: Send + Sync {
    /// What the model is told about the tool.
    fn spec(&self) -> &ToolSpec;

    /// Runs one call with the arguments the model wrote. Failures are outputs marked as errors, not panics.
    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a>;

    /// Whether the tool changes nothing: an agent may then run it alongside other read-only calls. Default: `false`.
    fn read_only(&self) -> bool {
        false
    }

    /// Whether the tool only starts another agent, which runs under the caller's authority. An agent run lets such a
    /// tool through even when an ancestor lacks it, since every call the started agent makes is checked in turn.
    /// Default: `false`; only a tool that holds to this may claim it.
    fn delegates(&self) -> bool {
        false
    }
}
