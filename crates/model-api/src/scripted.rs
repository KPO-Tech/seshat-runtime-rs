//! A model that plays a script: the model of every offline test.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::stream;
use serde_json::Value;
use seshat_core_types::{ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolUseId, Usage};

use crate::{CancellationToken, EventStream, Model, ModelRequest};

/// One step of a scripted turn.
#[derive(Clone, Debug)]
enum Step {
    Event(Event),
    Delay(Duration),
    Error(ErrorKind, String),
    /// An error the transport already retried (see `Error::already_retried`).
    ErrorRetried(ErrorKind, String),
}

/// What the scripted model does for one call: events, pauses and errors, in order.
///
/// ```
/// use std::time::Duration;
/// use seshat_core_types::{ErrorKind, Event};
/// use seshat_model_api::Turn;
///
/// // Starts answering, waits, then fails.
/// let turn = Turn::new()
///     .event(Event::TextDelta { text: "Let me".into() })
///     .delay(Duration::from_millis(50))
///     .error(ErrorKind::Provider, "connection reset");
/// ```
#[derive(Clone, Debug, Default)]
pub struct Turn {
    steps: Vec<Step>,
}

impl Turn {
    /// An empty turn. A call that plays it ends without a finished message.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An answer made of `text`: one delta, then a finished message that ends the turn.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self::new()
            .event(Event::TextDelta { text: text.clone() })
            .event(Event::MessageFinished {
                message: Message::assistant(text),
                stop_reason: StopReason::EndTurn,
                usage: Usage::default(),
            })
    }

    /// One tool call: started, its arguments as one fragment, ready, then a finished message asking for tools.
    #[must_use]
    pub fn tool_call(id: impl Into<ToolUseId>, name: impl Into<String>, input: Value) -> Self {
        let id = id.into();
        let name = name.into();
        Self::new()
            .event(Event::ToolCallStarted {
                id: id.clone(),
                name: name.clone(),
            })
            .event(Event::ToolCallInputDelta {
                id: id.clone(),
                json: input.to_string(),
            })
            .event(Event::ToolCallReady {
                id: id.clone(),
                name: name.clone(),
                input: input.clone(),
            })
            .event(Event::MessageFinished {
                message: Message::new(
                    Role::Assistant,
                    vec![ContentBlock::ToolUse {
                        id,
                        name,
                        input,
                        provider_data: None,
                    }],
                ),
                stop_reason: StopReason::ToolUse,
                usage: Usage::default(),
            })
    }

    /// Yields `event`.
    #[must_use]
    pub fn event(mut self, event: Event) -> Self {
        self.steps.push(Step::Event(event));
        self
    }

    /// Waits for `duration` (with `tokio::time`, so paused test time skips it). Cancellation interrupts the wait.
    #[must_use]
    pub fn delay(mut self, duration: Duration) -> Self {
        self.steps.push(Step::Delay(duration));
        self
    }

    /// Yields an error of `kind` that the transport is said to have retried already, and ends the stream: a failure of the
    /// connection that kept failing, as opposed to a stream that broke after it started.
    #[must_use]
    pub fn error_after_retries(mut self, kind: ErrorKind, message: impl Into<String>) -> Self {
        self.steps.push(Step::ErrorRetried(kind, message.into()));
        self
    }

    /// Yields an error of `kind` and ends the stream; later steps never run.
    #[must_use]
    pub fn error(mut self, kind: ErrorKind, message: impl Into<String>) -> Self {
        self.steps.push(Step::Error(kind, message.into()));
        self
    }
}

/// A [`Model`] that plays one [`Turn`] per call, in order, and records the requests it receives.
///
/// A call made after the last turn yields an [`ErrorKind::InvalidInput`] error.
///
/// ```
/// use seshat_core_types::Message;
/// use seshat_model_api::{CancellationToken, ModelRequest, ScriptedModel, Turn, complete};
///
/// # tokio_test_runtime(async {
/// let model = ScriptedModel::new([Turn::text("Hi!")]);
/// let request = ModelRequest::new(vec![Message::user("Hello")]);
/// let answer = complete(&model, &request, CancellationToken::new()).await.unwrap();
/// assert_eq!(answer.message.text(), "Hi!");
/// assert_eq!(model.requests(), [request]);
/// # });
/// # fn tokio_test_runtime(f: impl std::future::Future<Output = ()>) {
/// #     tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(f)
/// # }
/// ```
#[derive(Debug, Default)]
pub struct ScriptedModel {
    turns: Mutex<VecDeque<Turn>>,
    requests: Mutex<Vec<ModelRequest>>,
}

impl ScriptedModel {
    /// A model that plays `turns`, one per call.
    #[must_use]
    pub fn new(turns: impl IntoIterator<Item = Turn>) -> Self {
        Self {
            turns: Mutex::new(turns.into_iter().collect()),
            requests: Mutex::default(),
        }
    }

    /// The requests received so far, oldest first.
    #[must_use]
    pub fn requests(&self) -> Vec<ModelRequest> {
        lock(&self.requests).clone()
    }

    /// How many turns are left to play.
    #[must_use]
    pub fn remaining(&self) -> usize {
        lock(&self.turns).len()
    }
}

impl Model for ScriptedModel {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        lock(&self.requests).push(request.clone());
        let Some(turn) = lock(&self.turns).pop_front() else {
            let error = Error::new(ErrorKind::InvalidInput, "the scripted model has no turn left");
            return Box::pin(stream::iter([Err(error)]));
        };
        Box::pin(stream::unfold(
            Some((turn.steps.into_iter(), cancel)),
            |state| async move {
                let (mut steps, cancel) = state?;
                loop {
                    if cancel.is_cancelled() {
                        return Some((Err(Error::cancelled()), None));
                    }
                    match steps.next()? {
                        Step::Event(event) => return Some((Ok(event), Some((steps, cancel)))),
                        Step::Error(kind, message) => return Some((Err(Error::new(kind, message)), None)),
                        Step::ErrorRetried(kind, message) => {
                            return Some((Err(Error::new(kind, message).already_retried()), None));
                        }
                        Step::Delay(duration) => {
                            tokio::select! {
                                () = cancel.cancelled() => return Some((Err(Error::cancelled()), None)),
                                () = tokio::time::sleep(duration) => {}
                            }
                        }
                    }
                }
            },
        ))
    }
}

// A panic while holding the lock cannot leave the data half-written (every update is one push or pop), so a poisoned
// lock is still safe to use.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
