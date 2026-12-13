//! `seshat-tui`: the terminal client of the agent.
//!
//! The client is three layers, and the first knows nothing of a terminal: [`state::Screen`] holds what the screen shows
//! and takes the engine's events and the person's keys; [`view`] draws it into a `ratatui` frame; [`run`] owns the
//! terminal, the keys and the bridge to [`seshat_host`]. That is what makes the conversation testable without a terminal.
//!
//! The host is called in process, through `Host::start_turn`: the client has no server, no port and no second definition
//! of a session (ADR 0017).

mod app;
mod report;
pub mod state;
mod term;
pub mod view;

use std::sync::Arc;

use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::session::SessionId;
use seshat_model_api::Model;

pub use app::run;

/// What the client needs to know about its run: the command line resolved the provider, the model and the rules.
#[derive(Clone)]
pub struct Options {
    /// The folder the agent works in, as the status line shows it.
    pub folder: String,
    /// The provider, as the settings name it.
    pub provider: String,
    /// The model.
    pub model: String,
    /// The API root the command line resolved, as the providers page shows it.
    pub base_url: String,
    /// The environment variable that held this run's key, when one did: its name, never the key.
    pub key: Option<String>,
    /// The models catalogue the providers page reads this run's model from, when the client has one. The turns go
    /// through the host's model client: a page never changes what a turn does.
    pub catalog: Option<Arc<seshat_model_catalog::Catalog>>,
    /// Whether a sandbox confines the commands of this session, as the header says it.
    pub confined: bool,
    /// The permission rules of the run (the file's, or `--auto`).
    pub policy: Policy,
    /// The most model calls per turn.
    pub max_turns: u32,
    /// The context budget, in tokens.
    pub context_budget: u64,
    /// The session the conversations go on with.
    pub session: SessionId,
    /// The host the turns run on.
    pub host: Arc<seshat_host::Host>,
    /// The model client the turns use.
    pub model_client: Arc<dyn Model>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("folder", &self.folder)
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("confined", &self.confined)
            .field("max_turns", &self.max_turns)
            .field("context_budget", &self.context_budget)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}
