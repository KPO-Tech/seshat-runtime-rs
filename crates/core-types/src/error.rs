//! The error type shared by every crate.

use std::fmt;

/// What kind of failure an [`Error`] is. Callers branch on this, not on the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The model provider failed in a way none of the kinds below names: a malformed stream, a request it rejected.
    Provider,
    /// The provider refused the credentials: a missing, wrong or unauthorized key.
    Auth,
    /// The request is longer than the model's context window: shorten the conversation before trying again.
    ContextTooLong,
    /// The provider is rate limited, overloaded or unreachable, even after retries: trying again later may work.
    Unavailable,
    /// The provider blocked the request, for example under a content policy.
    Refused,
    /// A tool could not be run at all (as opposed to a tool that ran and reported a failure).
    Tool,
    /// The run was cancelled.
    Cancelled,
    /// A limit was reached: turns, tokens, time or budget.
    Limit,
    /// The caller passed something invalid.
    InvalidInput,
    /// A store (sessions, checkpoints) failed to read or write.
    Storage,
    /// A graph node paused the run to wait for an answer (a human's, usually); the run resumes with it.
    Interrupted,
    /// A policy blocked it (an outbound request to a host the egress policy does not allow); not worth retrying.
    Denied,
    /// The provider failed several times in a row and calls to it are paused for a while: trying again now would only add to
    /// the wait. A fallback model is worth trying; so is waiting.
    CircuitOpen,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Provider => "provider error",
            Self::Auth => "authentication failed",
            Self::ContextTooLong => "context too long",
            Self::Unavailable => "provider unavailable",
            Self::Refused => "refused by the provider",
            Self::Tool => "tool error",
            Self::Cancelled => "cancelled",
            Self::Limit => "limit reached",
            Self::InvalidInput => "invalid input",
            Self::Storage => "storage error",
            Self::Interrupted => "interrupted for an answer",
            Self::Denied => "denied by a policy",
            Self::CircuitOpen => "provider paused after repeated failures",
        })
    }
}

type Source = Box<dyn std::error::Error + Send + Sync + 'static>;

/// An error of the library: a kind, a message, and the error that caused it, if any.
///
/// ```
/// use seshat_core_types::{Error, ErrorKind};
///
/// let io = std::io::Error::other("connection reset");
/// let error = Error::new(ErrorKind::Provider, "the stream broke").with_source(io);
/// assert_eq!(error.kind(), ErrorKind::Provider);
/// assert_eq!(error.to_string(), "provider error: the stream broke");
/// assert!(std::error::Error::source(&error).is_some());
/// ```
#[derive(Debug, thiserror::Error)]
#[error("{kind}: {message}")]
pub struct Error {
    kind: ErrorKind,
    message: String,
    #[source]
    source: Option<Source>,
    /// A lower layer already tried again before giving up (see [`Error::already_retried`]).
    retried: bool,
}

impl Error {
    /// An error of `kind`, described by `message`.
    #[must_use]
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            source: None,
            retried: false,
        }
    }

    /// Says that the layer that raised this error already tried again, waiting between its attempts, before it gave up: a
    /// caller that retries on top would only add its waits to those. Set by the model transport for a request that kept failing.
    #[must_use]
    pub fn already_retried(mut self) -> Self {
        self.retried = true;
        self
    }

    /// Whether a lower layer already tried again before this error was raised.
    #[must_use]
    pub fn was_retried(&self) -> bool {
        self.retried
    }

    /// The run was cancelled.
    #[must_use]
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "the run was cancelled")
    }

    /// Keeps the error that caused this one.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<Source>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// What kind of failure this is.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Whether trying again later may succeed: true for [`ErrorKind::Unavailable`] only.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        self.kind == ErrorKind::Unavailable
    }

    /// The description, without the kind.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// A result whose error is [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;
