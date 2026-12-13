//! The two traits a kind of place implements: a factory, and one environment.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use seshat_tools_process::process::Executor;
use tokio_util::sync::CancellationToken;

use crate::class::{BackendKind, Capabilities, Enforcement};
use crate::error::{EnvError, Result};
use crate::spec::EnvSpec;
use crate::state::EnvState;

/// The future of an operation of this crate.
pub type EnvFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

/// A kind of place: it says what it can do here and makes environments.
pub trait EnvBackend: Send + Sync {
    /// Which kind of place it is.
    fn kind(&self) -> BackendKind;

    /// What it can do on this machine.
    fn capabilities(&self) -> Capabilities;

    /// What this place holds that no environment of it accounts for (a container a crash left behind): ids to show, nothing
    /// removed. The default is none, for a place that leaves nothing outside the process.
    ///
    /// # Errors
    /// The place cannot be reached.
    fn leftovers(&self) -> EnvFuture<'_, Vec<String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Makes an environment, in the state `Created`. It refuses a `spec` the place cannot be (see [`EnvSpec::check`]).
    fn create<'a>(&'a self, spec: &'a EnvSpec, cancel: &'a CancellationToken) -> EnvFuture<'a, Arc<dyn Environment>>;
}

/// One environment, for one session. The tools only ever see its [`executor`](Self::executor); what a place has beyond
/// it is optional, and a place that lacks it says so with [`EnvError::Unsupported`].
pub trait Environment: Send + Sync {
    /// Its id, unique among the environments of its backend.
    fn id(&self) -> &str;

    /// The kind of place it is.
    fn kind(&self) -> BackendKind;

    /// Where it is in its life.
    fn state(&self) -> EnvState;

    /// What it really applies.
    fn enforcement(&self) -> Enforcement;

    /// Starts it (or starts it again after a stop, or resumes it).
    fn start<'a>(&'a self, cancel: &'a CancellationToken) -> EnvFuture<'a, ()>;

    /// Stops it; what it holds stays, to be started again.
    fn stop(&self) -> EnvFuture<'_, ()>;

    /// Deletes it, with what it holds.
    fn delete(&self) -> EnvFuture<'_, ()>;

    /// Where the commands of the session run. It is the existing seam, so no tool changes.
    ///
    /// # Errors
    /// The environment is not running.
    fn executor(&self) -> Result<Arc<dyn Executor>>;

    /// Freezes it, to be resumed with [`start`](Self::start).
    fn pause(&self) -> EnvFuture<'_, ()> {
        let backend = self.kind().to_string();
        Box::pin(async move {
            Err(EnvError::Unsupported {
                operation: "pause",
                backend,
            })
        })
    }

    /// Keeps a restore point, and returns its id.
    fn snapshot<'a>(&'a self, _label: &'a str) -> EnvFuture<'a, String> {
        let backend = self.kind().to_string();
        Box::pin(async move {
            Err(EnvError::Unsupported {
                operation: "snapshot",
                backend,
            })
        })
    }

    /// Puts the environment back as it was at a restore point of [`snapshot`](Self::snapshot): what it holds returns to that
    /// state, and the state it is in (running, stopped) stays. A place that keeps no disk of its own has nothing to put back.
    ///
    /// # Errors
    /// [`EnvError::Unsupported`] by default, and [`EnvError::InvalidSpec`] for an id this environment never gave.
    fn restore<'a>(&'a self, _id: &'a str) -> EnvFuture<'a, ()> {
        let backend = self.kind().to_string();
        Box::pin(async move {
            Err(EnvError::Unsupported {
                operation: "restore",
                backend,
            })
        })
    }
}
