//! Where a command runs: the host, or a sandbox that implements [`Executor`].

use std::future::Future;
use std::pin::Pin;

use tokio_util::sync::CancellationToken;

use super::{ProcessCommand, ProcessOutput, run};

/// The future an executor returns.
pub type ExecFuture<'a> = Pin<Box<dyn Future<Output = seshat_core_types::Result<ProcessOutput>> + Send + 'a>>;

/// Runs commands. Permissions decide before a command reaches it; it only runs, so a policy cannot skip a sandbox and
/// a sandbox cannot skip a policy.
pub trait Executor: Send + Sync {
    /// Runs `command` to its end, as [`run`] does: a non-zero exit and a timeout are outcomes, a cancellation is an
    /// [`seshat_core_types::ErrorKind::Cancelled`] error.
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a>;

    /// Whether the command runs in a guest of its own (a container, a micro-VM): its programs are the guest's, so the host's
    /// shell path means nothing there. A sandbox of the host's own runs the host's programs: the default, `false`.
    fn in_guest(&self) -> bool {
        false
    }
}

/// The host itself: [`run`], with no confinement beyond the timeout, the output limits and the tree kill.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostExecutor;

impl Executor for HostExecutor {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(run(command, cancel))
    }
}
