//! Deferred tools: tools registered with the agent but kept out of the model's request until a search finds them.
//!
//! A long tool list costs tokens on every request. A host defers the tools that are rarely needed: [`Deferred`] holds their
//! specs and which of them were loaded so far. The agent (`AgentBuilder::deferred`) leaves the hidden ones out of each model
//! call, and the [`ToolSearch`](crate::ToolSearch) tool loads what the model finds. Nothing is ever unloaded.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use seshat_core_types::ToolSpec;

use crate::ToolRegistry;

#[derive(Default)]
struct State {
    /// The deferred tools, in the order they were given.
    catalog: Vec<ToolSpec>,
    /// The names found so far.
    loaded: BTreeSet<String>,
}

/// The deferred tools of one agent. Cloning gives another handle on the same state.
#[derive(Clone, Default)]
pub struct Deferred {
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for Deferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = lock(&self.state);
        f.debug_struct("Deferred")
            .field("deferred", &state.catalog.len())
            .field("loaded", &state.loaded.len())
            .finish()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update is a few field writes, so a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Deferred {
    /// The deferral of `specs`: none is loaded yet.
    #[must_use]
    pub fn new(specs: impl IntoIterator<Item = ToolSpec>) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                catalog: specs.into_iter().collect(),
                loaded: BTreeSet::new(),
            })),
        }
    }

    /// The deferral of the tools of `registry` named in `names`. A name the registry does not have is left out.
    #[must_use]
    pub fn from_registry<S: AsRef<str>>(registry: &ToolRegistry, names: impl IntoIterator<Item = S>) -> Self {
        let specs = names
            .into_iter()
            .filter_map(|name| registry.specs().iter().find(|spec| spec.name == name.as_ref()).cloned());
        Self::new(specs)
    }

    /// Whether the tool is deferred and not loaded: it is left out of the request, and a call to it is refused.
    #[must_use]
    pub fn is_hidden(&self, name: &str) -> bool {
        let state = lock(&self.state);
        state.catalog.iter().any(|spec| spec.name == name) && !state.loaded.contains(name)
    }

    /// Loads the named tools. Returns how many were new; a name that is not deferred is ignored.
    pub fn load<S: AsRef<str>>(&self, names: impl IntoIterator<Item = S>) -> usize {
        let mut state = lock(&self.state);
        let mut added = 0;
        for name in names {
            let name = name.as_ref();
            if state.catalog.iter().any(|spec| spec.name == name) && state.loaded.insert(name.to_owned()) {
                added += 1;
            }
        }
        added
    }

    /// The names loaded so far, sorted: what a host keeps with the session.
    #[must_use]
    pub fn loaded(&self) -> Vec<String> {
        lock(&self.state).loaded.iter().cloned().collect()
    }

    /// Loads again what [`Deferred::loaded`] returned, when a session is resumed.
    pub fn restore<S: AsRef<str>>(&self, loaded: impl IntoIterator<Item = S>) {
        self.load(loaded);
    }

    /// The names of the tools not loaded yet, in the order given: what the prompt lists for the model.
    #[must_use]
    pub fn hidden_names(&self) -> Vec<String> {
        let state = lock(&self.state);
        state
            .catalog
            .iter()
            .filter(|spec| !state.loaded.contains(&spec.name))
            .map(|spec| spec.name.clone())
            .collect()
    }

    /// Every deferred tool, loaded or not, for the search to rank.
    pub(crate) fn catalog(&self) -> Vec<(ToolSpec, bool)> {
        let state = lock(&self.state);
        state
            .catalog
            .iter()
            .map(|spec| (spec.clone(), state.loaded.contains(&spec.name)))
            .collect()
    }
}
