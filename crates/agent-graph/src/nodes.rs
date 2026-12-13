//! Nodes that return updates, and agents as nodes.

use std::future::Future;
use std::sync::Arc;

use seshat_agent_loop::{Agent, AgentOutcome, Stop};
use seshat_core_types::{Error, ErrorKind, Message};

use crate::{NodeContext, State, StateGraph};

impl<S: State> StateGraph<S> {
    /// Adds a node that returns an update: it gets a clone of the state, and its update is applied with
    /// [`State::apply`].
    #[must_use]
    pub fn update_node<F, Fut>(self, name: impl Into<String>, node: F) -> Self
    where
        F: Fn(S, NodeContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = seshat_core_types::Result<S::Update>> + Send + 'static,
    {
        let node = Arc::new(node);
        self.node(name, move |state: S, ctx| {
            let node = Arc::clone(&node);
            async move {
                let update = node(state.clone(), ctx).await?;
                let mut state = state;
                state.apply(update);
                Ok(state)
            }
        })
    }

    /// Adds a node that runs `agent`: `prepare` builds the conversation from the state (ending with the user's
    /// message), `finish` turns the outcome into an update.
    ///
    /// The agent runs with the node's cancel token. A run that stops with [`Stop::Failed`] or [`Stop::Cancelled`]
    /// fails the node with that kind and message; any other stop goes to `finish`, which can read `outcome.stop`.
    #[must_use]
    pub fn agent_node<P, F>(self, name: impl Into<String>, agent: Agent, prepare: P, finish: F) -> Self
    where
        P: Fn(&S) -> Vec<Message> + Send + Sync + 'static,
        F: Fn(&S, AgentOutcome) -> seshat_core_types::Result<S::Update> + Send + Sync + 'static,
    {
        let prepare = Arc::new(prepare);
        let finish = Arc::new(finish);
        self.update_node(name, move |state: S, ctx: NodeContext| {
            let agent = agent.clone();
            let prepare = Arc::clone(&prepare);
            let finish = Arc::clone(&finish);
            async move {
                let outcome = agent.run(prepare(&state), ctx.cancel).await?;
                match outcome.stop {
                    Stop::Failed(kind) => {
                        let message = outcome.error.unwrap_or_else(|| "the agent failed".to_owned());
                        Err(Error::new(kind, message))
                    }
                    Stop::Cancelled => Err(Error::cancelled()),
                    _ => finish(&state, outcome),
                }
            }
        })
    }
}

/// The error for an agent node whose agent stopped without an answer `finish` can use.
#[must_use]
pub fn no_answer(outcome: &AgentOutcome) -> Error {
    Error::new(
        ErrorKind::Provider,
        format!("the agent stopped without an answer ({:?})", outcome.stop),
    )
}
