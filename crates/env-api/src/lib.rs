//! Environments: the places a session's commands can run, as data and traits (phase 31, E1).
//!
//! An environment is an execution place behind [`Executor`](seshat_tools_process::process::Executor)
//! ([ADR 0022](../../docs/decisions/0022-an-environment-is-an-execution-place-behind-executor.md)): it hands out an
//! executor and no tool changes to run in it. This crate holds no I/O: the description of a place ([`EnvSpec`]), what a kind
//! of place can do ([`Capabilities`]) and really applies ([`Enforcement`]), the places no mount may reach
//! ([`ProtectedPlaces`]), the life of an environment ([`EnvState`]), the two traits a kind of place implements, and a
//! [`mock`] place for tests. The backends (the host and the confined place, then a container) are other crates.

mod backend;
mod class;
mod error;
mod gate;
pub mod mock;
mod mount;
mod profile;
mod spec;
mod state;

pub use backend::{EnvBackend, EnvFuture, Environment};
pub use class::{BackendKind, Capabilities, Enforcement, IsolationClass, Level, NetworkSupport};
pub use error::{EnvError, Result};
pub use gate::check_full_access;
pub use mount::ProtectedPlaces;
pub use profile::{EnvProfile, ProfilePolicy, ProfileSet};
pub use spec::{
    EnvOwner, EnvSpec, Mount, NetworkPolicy, PROJECT_VOLUME_GUEST, Persistence, Resources, Volume, project_volume_name,
    volume_name_ok,
};
pub use state::EnvState;
