//! The life of an environment as a state machine.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{EnvError, Result};

/// Where an environment is in its life.
///
/// `Created -> Running <-> Paused`, `Running -> Stopped -> Running`, any state `-> Broken`, any state `-> Deleted`.
/// `Deleted` is final; a `Broken` environment can only be deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvState {
    /// Made, never started.
    Created,
    /// Commands can run.
    Running,
    /// Frozen, to be resumed.
    Paused,
    /// Ended, to be started again.
    Stopped,
    /// It failed in a way that cannot be mended.
    Broken,
    /// Gone.
    Deleted,
}

impl fmt::Display for EnvState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Created => "created",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
            Self::Broken => "broken",
            Self::Deleted => "deleted",
        })
    }
}

impl EnvState {
    /// Whether a change from `self` to `to` is allowed.
    #[must_use]
    #[allow(clippy::match_same_arms)] // the order of the arms is the rule: `Broken` can still be deleted
    pub fn can_become(self, to: Self) -> bool {
        use EnvState::{Broken, Created, Deleted, Paused, Running, Stopped};
        match (self, to) {
            (Deleted, _) | (_, Created) => false,
            (_, Deleted) => true,
            (Broken, _) => false,
            (_, Broken) | (Created | Stopped | Paused, Running) | (Running, Paused | Stopped) => true,
            _ => false,
        }
    }

    /// The new state, or [`EnvError::IllegalTransition`].
    ///
    /// # Errors
    /// The change is not allowed.
    pub fn become_(self, to: Self) -> Result<Self> {
        if self.can_become(to) {
            Ok(to)
        } else {
            Err(EnvError::IllegalTransition { from: self, to })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EnvState::{Broken, Created, Deleted, Paused, Running, Stopped};
    use crate::error::EnvError;

    #[test]
    fn the_allowed_changes_are_the_documented_ones() {
        assert!(Created.can_become(Running));
        assert!(Running.can_become(Paused) && Paused.can_become(Running));
        assert!(Running.can_become(Stopped) && Stopped.can_become(Running));
        for state in [Created, Running, Paused, Stopped] {
            assert!(state.can_become(Broken) && state.can_become(Deleted));
        }
    }

    #[test]
    fn an_illegal_change_is_refused_with_both_states() {
        assert_eq!(
            Created.become_(Paused),
            Err(EnvError::IllegalTransition {
                from: Created,
                to: Paused
            })
        );
        assert!(Stopped.become_(Paused).is_err());
        assert!(Running.become_(Created).is_err());
        assert!(Broken.become_(Running).is_err());
        assert!(Deleted.become_(Running).is_err());
        assert!(Deleted.become_(Deleted).is_err());
        assert!(Broken.become_(Deleted).is_ok());
    }
}
