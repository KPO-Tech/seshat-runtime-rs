//! Hooks: host code the run calls before and after tool calls, and at the start and end of turns. A hook can block a
//! call, add context the model reads, or make the run go on after the model stopped.
//!
//! ```
//! use seshat_agent_loop::hooks::{BeforeTool, Hook, HookCall, HookFuture};
//!
//! /// Blocks any call that mentions `.env`.
//! struct NoEnvFiles;
//!
//! impl Hook for NoEnvFiles {
//!     fn before_tool<'a>(&'a self, call: &'a HookCall) -> HookFuture<'a, BeforeTool> {
//!         let blocked = call.input.to_string().contains(".env");
//!         Box::pin(async move {
//!             if blocked { BeforeTool::Block { reason: "secrets stay out of reach".into() } } else { BeforeTool::Continue }
//!         })
//!     }
//! }
//! ```

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;
use seshat_agent_tools::ToolOutput;
use seshat_core_types::{Message, ToolUseId};

/// A future a hook returns.
pub type HookFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The call a hook is asked about.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct HookCall {
    /// The call.
    pub tool_use_id: ToolUseId,
    /// The tool it names.
    pub name: String,
    /// Its arguments.
    pub input: Value,
}

/// What a hook says before a call runs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BeforeTool {
    /// Let it run.
    Continue,
    /// Do not run it; `reason` is told to the model.
    Block {
        /// Why.
        reason: String,
    },
    /// Do not run it, and stop the run once the calls of this message are answered ([`crate::Stop::Halted`]): the call and the
    /// ones after it get a result saying so, so the transcript stays valid. `reason` is told to the model and to the person.
    Halt {
        /// Why.
        reason: String,
    },
    /// Let it run, with a different `input` (later hooks and the tool see the new one) and/or a `context` added to its result.
    Modify {
        /// The arguments to run it with, in place of the model's.
        input: Option<Value>,
        /// A text the model reads with the result.
        context: Option<String>,
    },
}

/// What a hook says after a call ran.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AfterTool {
    /// Nothing to add.
    Continue,
    /// Add this text to the result the model reads.
    AddContext(String),
}

/// What a hook says before a model call.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TurnStart {
    /// Nothing to add.
    Continue,
    /// Add this text to the last user message the model is about to read.
    AddContext(String),
}

/// What a hook says when the model ended its turn without calling a tool.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TurnEnd {
    /// The run is done.
    Done,
    /// Send this text as a user message and call the model again.
    Resume(String),
}

/// Host code the run calls at fixed points. Every method has a default that does nothing.
pub trait Hook: Send + Sync {
    /// Before a call the policy let through runs.
    fn before_tool<'a>(&'a self, _call: &'a HookCall) -> HookFuture<'a, BeforeTool> {
        Box::pin(std::future::ready(BeforeTool::Continue))
    }

    /// After a call ran, with its output.
    fn after_tool<'a>(&'a self, _call: &'a HookCall, _output: &'a ToolOutput) -> HookFuture<'a, AfterTool> {
        Box::pin(std::future::ready(AfterTool::Continue))
    }

    /// Before model call number `turn` (from 1).
    fn turn_start(&self, _turn: u32) -> HookFuture<'_, TurnStart> {
        Box::pin(std::future::ready(TurnStart::Continue))
    }

    /// When the model ended its turn with `message` and asked for no tool.
    fn turn_end<'a>(&'a self, _message: &'a Message) -> HookFuture<'a, TurnEnd> {
        Box::pin(std::future::ready(TurnEnd::Done))
    }
}
