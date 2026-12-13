//! Built-in file tools (feature `fs`): [`ReadFile`], [`WriteFile`], [`EditFile`], [`ApplyPatch`], [`ListDir`] and
//! [`Glob`]; with the feature `search`, `Grep` too. The tools that read and write share a [`FileStates`], so a file
//! that changed since the model read it is not overwritten.
//!
//! Every path the model gives is resolved by [`crate::paths::resolve`] against the call's working directory and
//! refused if it leaves it, through `..` or through a link. That guards against mistakes; it is not a sandbox.
//!
//! ```
//! use seshat_agent_tools::ToolRegistry;
//! use seshat_tools_files::fs;
//!
//! let mut registry = ToolRegistry::new();
//! fs::register_all(&mut registry).unwrap();
//! assert_eq!(registry.names().collect::<Vec<_>>(), ["read_file", "write_file", "edit_file", "apply_patch", "list_dir", "glob"]);
//! ```

mod dirs;
mod files;
#[cfg(feature = "search")]
mod grep;
mod matching;
#[doc(hidden)]
pub mod office;
mod patch;
mod read;
mod text;

use seshat_agent_tools::ToolRegistry;

pub use dirs::{Glob, GlobArgs, ListDir, ListDirArgs};
pub use files::{Edit, EditFile, EditFileArgs, WriteFile, WriteFileArgs};
#[cfg(feature = "search")]
pub use grep::{Grep, GrepArgs};
pub use patch::{ApplyPatch, ApplyPatchArgs};
#[cfg(feature = "pdf")]
pub use read::{PdfPages, pdf_markdown};
pub use read::{ReadFile, ReadFileArgs};
#[doc(hidden)]
pub use text::OutOfReach;
#[doc(hidden)]
pub use text::write_atomic;
pub use text::{Access, AfterWrite, FileStates, Needed, runs_later};

/// Registers the six file tools with their default limits, sharing one [`FileStates`].
///
/// # Errors
///
/// As [`ToolRegistry::register`]: a tool of the same name is already there.
pub fn register_all(registry: &mut ToolRegistry) -> seshat_core_types::Result<()> {
    register_all_with(registry, &FileStates::default())
}

/// Registers the six file tools with their default limits, sharing `states` (and the folders it keeps out of reach).
///
/// # Errors
///
/// As [`ToolRegistry::register`]: a tool of the same name is already there.
pub fn register_all_with(registry: &mut ToolRegistry, states: &FileStates) -> seshat_core_types::Result<()> {
    let states = states.clone();
    registry.register_typed(ReadFile::with_states(states.clone()))?;
    registry.register_typed(WriteFile::with_states(states.clone()))?;
    registry.register_typed(EditFile::with_states(states.clone()))?;
    registry.register_typed(ApplyPatch::with_states(states.clone()))?;
    registry.register_typed(ListDir::default().with_states(states.clone()))?;
    registry.register_typed(Glob::default().with_states(states))?;
    Ok(())
}
