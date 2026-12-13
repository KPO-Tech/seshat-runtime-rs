//! State graphs: nodes that work on a shared state, joined by edges and conditional edges, from [`START`] to
//! [`END`]. Build a [`StateGraph`], [`StateGraph::compile`] it (which checks it), then [`CompiledGraph::invoke`] or
//! [`CompiledGraph::stream`] it.
//!
//! ```
//! use seshat_agent_graph::{CancellationToken, END, START, StateGraph};
//!
//! #[derive(Clone, Default)]
//! struct Draft {
//!     text: String,
//!     reviews: u32,
//! }
//!
//! # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
//! let graph = StateGraph::<Draft>::new()
//!     .node("write", |mut draft: Draft, _ctx| async move {
//!         draft.text.push_str("more ");
//!         Ok(draft)
//!     })
//!     .node("review", |mut draft: Draft, _ctx| async move {
//!         draft.reviews += 1;
//!         Ok(draft)
//!     })
//!     .edge(START, "write")
//!     .edge("write", "review")
//!     .conditional_edge("review", ["write", END], |draft: &Draft| if draft.reviews < 3 { "write" } else { END })
//!     .compile()
//!     .unwrap();
//!
//! let outcome = graph.invoke(Draft::default(), CancellationToken::new()).await.unwrap();
//! assert_eq!(outcome.state.text, "more more more ");
//! assert_eq!(outcome.steps, 6);
//! # });
//! ```

pub mod checkpoint;
mod compile;
mod nodes;
mod run;
mod state;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;
use seshat_core_types::{Error, ErrorKind};
pub use tokio_util::sync::CancellationToken;

pub use compile::CompiledGraph;
pub use nodes::no_answer;
pub use run::{GraphEvent, GraphOutcome, GraphStream, ThreadInput};
pub use state::{State, reduce};

/// The name of the graph's entry: an edge from it says which node runs first.
pub const START: &str = "__start__";
/// The name of the graph's exit: reaching it ends the run.
pub const END: &str = "__end__";

/// What a node gets besides the state.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct NodeContext {
    /// The step this node runs at, from 1.
    pub step: u32,
    /// Cancelled when the run must stop; a long node checks it.
    pub cancel: CancellationToken,
    /// The answer to this node's interrupt, when the thread resumed with one.
    pub(crate) answer: Option<Value>,
}

impl NodeContext {
    /// Asks for an answer and pauses the run until it comes.
    ///
    /// The first time, it returns an [`ErrorKind::Interrupted`] error carrying `payload`: pass it on with `?`, and
    /// the run stops and saves a checkpoint. When the thread resumes with an answer, the node runs again from its
    /// start and this call returns the answer. Interrupt before the node's side effects, since they run again.
    ///
    /// # Errors
    ///
    /// The interrupt itself, until there is an answer.
    pub fn interrupt(&self, payload: impl Into<Value>) -> seshat_core_types::Result<Value> {
        match &self.answer {
            Some(answer) => Ok(answer.clone()),
            None => Err(Error::new(ErrorKind::Interrupted, payload.into().to_string())),
        }
    }
}

/// The future a node returns.
pub type NodeFuture<S> = Pin<Box<dyn Future<Output = seshat_core_types::Result<S>> + Send>>;

pub(crate) type NodeFn<S> = Arc<dyn Fn(S, NodeContext) -> NodeFuture<S> + Send + Sync>;
pub(crate) type RouterFn<S> = Arc<dyn Fn(&S) -> String + Send + Sync>;

/// Where a node goes next.
pub(crate) enum Next<S> {
    To(String),
    Choose { targets: Vec<String>, router: RouterFn<S> },
}

impl<S> Clone for Next<S> {
    fn clone(&self) -> Self {
        match self {
            Self::To(to) => Self::To(to.clone()),
            Self::Choose { targets, router } => Self::Choose {
                targets: targets.clone(),
                router: Arc::clone(router),
            },
        }
    }
}

/// A graph being built: nodes and edges. [`StateGraph::compile`] checks it and makes it runnable.
pub struct StateGraph<S> {
    pub(crate) nodes: Vec<(String, NodeFn<S>)>,
    pub(crate) edges: Vec<(String, Next<S>)>,
    pub(crate) max_steps: u32,
}

impl<S> Default for StateGraph<S> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            max_steps: 25,
        }
    }
}

impl<S: Clone + Send + Sync + 'static> StateGraph<S> {
    /// An empty graph; at most 25 node runs per invocation unless [`StateGraph::with_max_steps`] says otherwise.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a node: an async function from the state to the next state.
    #[must_use]
    pub fn node<F, Fut>(mut self, name: impl Into<String>, node: F) -> Self
    where
        F: Fn(S, NodeContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = seshat_core_types::Result<S>> + Send + 'static,
    {
        let node: NodeFn<S> = Arc::new(move |state, ctx| Box::pin(node(state, ctx)));
        self.nodes.push((name.into(), node));
        self
    }

    /// After `from` (a node or [`START`]), go to `to` (a node or [`END`]).
    #[must_use]
    pub fn edge(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.edges.push((from.into(), Next::To(to.into())));
        self
    }

    /// After `from`, go where `router` says: one of `targets` (nodes or [`END`]), declared so the graph can be
    /// checked.
    #[must_use]
    pub fn conditional_edge<F, T>(
        mut self,
        from: impl Into<String>,
        targets: impl IntoIterator<Item = impl Into<String>>,
        router: F,
    ) -> Self
    where
        F: Fn(&S) -> T + Send + Sync + 'static,
        T: AsRef<str>,
    {
        let router: RouterFn<S> = Arc::new(move |state| router(state).as_ref().to_owned());
        let targets = targets.into_iter().map(Into::into).collect();
        self.edges.push((from.into(), Next::Choose { targets, router }));
        self
    }

    /// Sets the most node runs in one invocation; past it the run fails with [`seshat_core_types::ErrorKind::Limit`].
    #[must_use]
    pub fn with_max_steps(mut self, steps: u32) -> Self {
        self.max_steps = steps;
        self
    }
}
