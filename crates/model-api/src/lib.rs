//! Models for the Seshat agent library: the [`Model`] trait, its [`ModelRequest`], the non-streaming [`complete`]
//! call, and [`ScriptedModel`], the model every offline test uses.

#[cfg(feature = "anthropic")]
pub mod anthropic;
mod breaker;
#[cfg(feature = "codex")]
pub mod codex;
mod complete;
#[cfg(feature = "gemini")]
pub mod gemini;
#[cfg(any(feature = "openai", feature = "anthropic", feature = "codex", feature = "gemini"))]
mod http;
#[cfg(feature = "openai")]
pub mod openai;
mod request;
mod scripted;
#[cfg(feature = "openai")]
mod think;

use std::pin::Pin;

use futures_core::Stream;
use seshat_core_types::Event;

pub use breaker::CircuitBreaker;
pub use complete::{Completion, complete};
#[cfg(any(feature = "openai", feature = "anthropic", feature = "codex", feature = "gemini"))]
pub use http::RetryPolicy;
pub use request::{ModelOptions, ModelRequest, Reasoning};
pub use scripted::{ScriptedModel, Turn};
pub use tokio_util::sync::CancellationToken;

/// The stream a model call returns. It owns everything it needs, so it outlives the request.
pub type EventStream = Pin<Box<dyn Stream<Item = seshat_core_types::Result<Event>> + Send + 'static>>;

/// A language model that streams its answer.
///
/// The stream yields text and thinking deltas and tool call events, and ends with one
/// [`Event::MessageFinished`], or with an error. When `cancel` is cancelled, it yields
/// [`seshat_core_types::Error::cancelled`] and ends.
///
/// The request is only borrowed: an implementation turns it into what it sends when `stream` is called, so a call
/// never copies the conversation history.
pub trait Model: Send + Sync {
    /// Starts one call.
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream;
}
