//! Why a GitHub operation did not happen.

use std::fmt;

use crate::util::now;

/// Why a GitHub operation did not happen. No variant holds a token.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GitHubError {
    /// No account is connected.
    SignedOut,
    /// The connection could not be renewed: the account was forgotten.
    ConnectionEnded,
    /// The program gave no GitHub App to sign in with.
    NotConfigured,
    /// The sign-in did not end: the code expired, was refused, or GitHub would not start it.
    SignIn(String),
    /// GitHub refused the token.
    TokenRefused,
    /// The account has no right to do this.
    Forbidden(String),
    /// There is no such thing, or the account cannot see it.
    NotFound(String),
    /// The project has no GitHub repository to read.
    NoRepository(String),
    /// A rate limit is reached; no request is sent before `until` (seconds since 1970).
    RateLimited {
        /// When requests may be sent again.
        until: u64,
    },
    /// GitHub could not be reached.
    Network(String),
    /// The egress policy does not let the request leave.
    Blocked(String),
    /// GitHub answered something else.
    Unexpected {
        /// The HTTP status of the answer.
        status: u16,
        /// What was wrong with it.
        message: String,
    },
    /// What was given cannot be used.
    Invalid(String),
    /// The operation was cancelled.
    Cancelled,
    /// What the host keeps could not be read or written.
    Storage(String),
}

impl GitHubError {
    /// A stable word for the failure, for a program.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SignedOut => "signed_out",
            Self::ConnectionEnded => "connection_ended",
            Self::NotConfigured => "not_configured",
            Self::SignIn(_) => "sign_in",
            Self::TokenRefused => "token_refused",
            Self::Forbidden(_) => "forbidden",
            Self::NotFound(_) => "not_found",
            Self::NoRepository(_) => "no_repository",
            Self::RateLimited { .. } => "rate_limited",
            Self::Network(_) => "network",
            Self::Blocked(_) => "blocked",
            Self::Unexpected { .. } => "unexpected",
            Self::Invalid(_) => "invalid",
            Self::Cancelled => "cancelled",
            Self::Storage(_) => "storage",
        }
    }
}

impl fmt::Display for GitHubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignedOut => f.write_str("no GitHub account is connected: connect GitHub first"),
            Self::ConnectionEnded => f.write_str("the GitHub connection ended: connect GitHub again"),
            Self::NotConfigured => f.write_str("this program has no GitHub App to sign in with: use a token"),
            Self::TokenRefused => f.write_str("GitHub refused the token: connect GitHub again"),
            Self::Forbidden(message) => write!(f, "GitHub does not allow it: {message}"),
            Self::NotFound(message) => write!(f, "not found: {message}"),
            Self::RateLimited { until } => write!(
                f,
                "GitHub's rate limit is reached: try again in {} s",
                until.saturating_sub(now()).max(1)
            ),
            Self::Unexpected { status, message } => write!(f, "GitHub answered {status}: {message}"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::SignIn(message)
            | Self::NoRepository(message)
            | Self::Network(message)
            | Self::Blocked(message)
            | Self::Invalid(message)
            | Self::Storage(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for GitHubError {}

/// A failure of the host's own storage (its secrets, its projects).
impl From<seshat_core_types::Error> for GitHubError {
    fn from(error: seshat_core_types::Error) -> Self {
        Self::Storage(error.message().to_owned())
    }
}
