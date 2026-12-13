//! What every tool call gets from its host.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use seshat_core_types::ToolUseId;
use tokio_util::sync::CancellationToken;

/// The directory a run works in, which a tool may change for the calls after it (`enter_worktree`, `exit_worktree`). The run puts
/// one in the context of every call and reads it again before the next calls, so a change takes hold at once.
#[derive(Clone, Debug)]
pub struct WorkDir(Arc<std::sync::Mutex<PathBuf>>);

impl WorkDir {
    /// A working directory that starts as `dir`.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self(Arc::new(std::sync::Mutex::new(dir.into())))
    }

    /// The directory now.
    #[must_use]
    pub fn get(&self) -> PathBuf {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Changes it: the calls that start after this work there.
    pub fn set(&self, dir: impl Into<PathBuf>) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = dir.into();
    }
}

/// The setting of one tool call: where it works and how it is cancelled. Later steps add to it (permissions, the
/// process helper) without breaking tools, so it is built with [`ToolContext::new`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ToolContext {
    /// The directory the call works in. Tools that touch files stay inside it.
    pub working_dir: PathBuf,
    /// Cancelled when the call must stop. A long tool checks it; the registry also stops waiting for it.
    pub cancel: CancellationToken,
    /// Values the host hands to tools that know their type, such as the authority of an agent run.
    extensions: Extensions,
}

impl ToolContext {
    /// A context for calls working in `working_dir`.
    #[must_use]
    pub fn new(working_dir: impl Into<PathBuf>, cancel: CancellationToken) -> Self {
        Self {
            working_dir: working_dir.into(),
            cancel,
            extensions: Extensions::default(),
        }
    }

    /// The working directory.
    #[must_use]
    pub fn working_dir(&self) -> &Path {
        &self.working_dir
    }

    /// Adds `value`, replacing a value of the same type.
    #[must_use]
    pub fn with_extension<T: Send + Sync + 'static>(mut self, value: T) -> Self {
        Arc::make_mut(&mut self.extensions.0).insert(TypeId::of::<T>(), Arc::new(value));
        self
    }

    /// The value of type `T` the host added, if any.
    #[must_use]
    pub fn extension<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.extensions.0.get(&TypeId::of::<T>())?.downcast_ref()
    }

    /// The id of the call this tool runs for, when the agent loop set it ([`CallId`]).
    #[must_use]
    pub fn call_id(&self) -> Option<&ToolUseId> {
        self.extension::<CallId>().map(|call| &call.0)
    }
}

/// The id of the model's call a tool runs for. The agent loop adds it to the context of each call, so a tool that
/// reports on its work as it goes (a sub-agent) can say which call that work belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallId(pub ToolUseId);

/// Values by type, cheap to clone.
#[derive(Clone, Default)]
struct Extensions(Arc<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>);

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extensions").field("len", &self.0.len()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::ToolContext;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn extensions_are_found_by_type() {
        let ctx = ToolContext::new(".", CancellationToken::new())
            .with_extension(1_u32)
            .with_extension("label")
            .with_extension(2_u32);
        assert_eq!(ctx.extension::<u32>(), Some(&2));
        assert_eq!(ctx.extension::<&str>(), Some(&"label"));
        assert_eq!(ctx.extension::<i64>(), None);
        let copy = ctx.clone().with_extension(3_u32);
        assert_eq!((ctx.extension::<u32>(), copy.extension::<u32>()), (Some(&2), Some(&3)));
    }

    #[test]
    fn the_call_id_is_read_when_set() {
        let ctx = ToolContext::new(".", CancellationToken::new());
        assert_eq!(ctx.call_id(), None);
        let call = ctx.with_extension(super::CallId(seshat_core_types::ToolUseId::new("call-7")));
        assert_eq!(call.call_id().map(seshat_core_types::ToolUseId::as_str), Some("call-7"));
    }
}
