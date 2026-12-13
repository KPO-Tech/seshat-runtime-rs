//! The non-streaming call: a thin wrapper that collects the stream.

use futures_util::StreamExt;
use seshat_core_types::{Error, ErrorKind, Event, Message, StopReason, Usage};

use crate::{CancellationToken, Model, ModelRequest};

/// The whole answer of a model call.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    /// The assistant message.
    pub message: Message,
    /// Why the provider stopped.
    pub stop_reason: StopReason,
    /// Tokens used.
    pub usage: Usage,
}

/// Runs one call and waits for its whole answer.
///
/// # Errors
///
/// The stream's error, if it yields one; a [`ErrorKind::Provider`] error if it ends without a finished message.
pub async fn complete(
    model: &dyn Model,
    request: &ModelRequest,
    cancel: CancellationToken,
) -> seshat_core_types::Result<Completion> {
    let mut stream = model.stream(request, cancel);
    while let Some(event) = stream.next().await {
        if let Event::MessageFinished {
            message,
            stop_reason,
            usage,
        } = event?
        {
            return Ok(Completion {
                message,
                stop_reason,
                usage,
            });
        }
    }
    Err(Error::new(
        ErrorKind::Provider,
        "the model stream ended without a finished message",
    ))
}
