//! The typed errors of this crate.

use crate::state::EnvState;

/// Why an environment could not be described, changed or used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EnvError {
    /// A change of state the state machine does not allow.
    #[error("an environment cannot go from {from} to {to}")]
    IllegalTransition {
        /// The state it was in.
        from: EnvState,
        /// The state asked for.
        to: EnvState,
    },
    /// A mount of a place no environment may see.
    #[error("{path} cannot be mounted: {reason}")]
    ProtectedMount {
        /// The host path asked for.
        path: String,
        /// Which protected place it is, or is under.
        reason: String,
    },
    /// A limit or a policy the place cannot enforce. It is refused, never weakened.
    #[error("this place cannot enforce {what}")]
    Unenforceable {
        /// What was asked for.
        what: String,
    },
    /// An operation this kind of place does not have (a snapshot, a pause).
    #[error("{operation} is not supported by the {backend} place")]
    Unsupported {
        /// The operation.
        operation: &'static str,
        /// The kind of place.
        backend: String,
    },
    /// A specification that is wrong in itself.
    #[error("invalid environment: {0}")]
    InvalidSpec(String),
    /// More environments of a place of its own than the host allows at once.
    #[error("{max} environments are running already, which is as many as this host allows: end one first")]
    TooMany {
        /// The cap.
        max: usize,
    },
    /// Full access asked in a place that does not hold it in (see [`check_full_access`](crate::check_full_access)).
    #[error("full access is refused: {0}")]
    FullAccessRefused(String),
    /// The place cannot be used on this machine (no daemon, no virtualization).
    #[error("the place is unavailable: {0}")]
    Unavailable(String),
}

/// A result of this crate.
pub type Result<T> = std::result::Result<T, EnvError>;
