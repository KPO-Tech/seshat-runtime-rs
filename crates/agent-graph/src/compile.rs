//! Checking a graph and making it runnable.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use seshat_core_types::{Error, ErrorKind};

use crate::{END, Next, NodeFn, START, StateGraph};

/// A checked graph, ready to run. Cheap to clone; one compiled graph serves many runs.
pub struct CompiledGraph<S> {
    pub(crate) inner: Arc<Compiled<S>>,
}

impl<S> Clone for CompiledGraph<S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

pub(crate) struct Compiled<S> {
    pub(crate) nodes: HashMap<String, NodeFn<S>>,
    pub(crate) next: HashMap<String, Next<S>>,
    pub(crate) max_steps: u32,
}

impl<S: Clone + Send + Sync + 'static> StateGraph<S> {
    /// Checks the graph and makes it runnable.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`] error naming the problem: a reserved or duplicate node name, an edge from or to
    /// an unknown node, no edge from [`START`], a node with no outgoing edge or with two, a node [`START`] cannot
    /// reach, or no way to reach [`END`].
    pub fn compile(self) -> seshat_core_types::Result<CompiledGraph<S>> {
        let mut nodes = HashMap::new();
        for (name, node) in self.nodes {
            if name == START || name == END {
                return Err(invalid(format!("`{name}` is a reserved name")));
            }
            if nodes.insert(name.clone(), node).is_some() {
                return Err(invalid(format!("there are two nodes named `{name}`")));
            }
        }
        let mut next = HashMap::new();
        for (from, to) in self.edges {
            if from != START && !nodes.contains_key(&from) {
                return Err(invalid(format!("an edge leaves `{from}`, which is not a node")));
            }
            for target in targets(&to) {
                if target != END && !nodes.contains_key(target) {
                    return Err(invalid(format!(
                        "an edge from `{from}` goes to `{target}`, which is not a node"
                    )));
                }
            }
            if next.insert(from.clone(), to).is_some() {
                return Err(invalid(format!(
                    "`{from}` has two outgoing edges; use one conditional edge to choose"
                )));
            }
        }
        if !next.contains_key(START) {
            return Err(invalid(
                "no edge leaves START: add `.edge(START, \"first node\")`".to_owned(),
            ));
        }
        let mut names: Vec<&String> = nodes.keys().collect();
        names.sort();
        if let Some(name) = names.iter().find(|name| !next.contains_key(name.as_str())) {
            return Err(invalid(format!(
                "`{name}` has no outgoing edge; add one (to END if it is the last)"
            )));
        }

        // Every node must be reachable from START, and END from START.
        let mut seen = HashSet::from([START.to_owned()]);
        let mut queue = VecDeque::from([START.to_owned()]);
        while let Some(at) = queue.pop_front() {
            if let Some(to) = next.get(&at) {
                for target in targets(to) {
                    if seen.insert(target.to_owned()) {
                        queue.push_back(target.to_owned());
                    }
                }
            }
        }
        if let Some(name) = names.iter().find(|name| !seen.contains(name.as_str())) {
            return Err(invalid(format!("`{name}` cannot be reached from START")));
        }
        if !seen.contains(END) {
            return Err(invalid(
                "END cannot be reached: the graph would never finish".to_owned(),
            ));
        }
        // And END from every node: walk the edges backwards from END. A node outside that set is a trap, such as a
        // loop with no way out.
        let mut reaches_end = HashSet::from([END.to_owned()]);
        let mut grew = true;
        while grew {
            grew = false;
            for (from, to) in &next {
                if !reaches_end.contains(from) && targets(to).iter().any(|target| reaches_end.contains(*target)) {
                    reaches_end.insert(from.clone());
                    grew = true;
                }
            }
        }
        if let Some(name) = names.iter().find(|name| !reaches_end.contains(name.as_str())) {
            return Err(invalid(format!(
                "`{name}` can never reach END: every path from it loops forever"
            )));
        }
        Ok(CompiledGraph {
            inner: Arc::new(Compiled {
                nodes,
                next,
                max_steps: self.max_steps,
            }),
        })
    }
}

fn targets<S>(next: &Next<S>) -> Vec<&str> {
    match next {
        Next::To(to) => vec![to.as_str()],
        Next::Choose { targets, .. } => targets.iter().map(String::as_str).collect(),
    }
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidInput, message)
}
