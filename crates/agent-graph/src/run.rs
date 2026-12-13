//! Running a compiled graph: once, or on a thread whose checkpoints let it go on after a crash or an interrupt.

use std::pin::Pin;
use std::sync::Arc;
use tracing::Instrument as _;

use futures_core::Stream;
use futures_util::{StreamExt, stream};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use seshat_core_types::{Error, ErrorKind};
use tokio_util::sync::CancellationToken;

use crate::checkpoint::{Checkpoint, CheckpointStore, Interrupt};
use crate::compile::{Compiled, CompiledGraph};
use crate::{END, Next, NodeContext, START};

/// What a graph run streams.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum GraphEvent<S> {
    /// A node starts.
    NodeStarted {
        /// Its name.
        node: String,
        /// The step it runs at, from 1.
        step: u32,
    },
    /// A node finished, with the state it left. On a thread, its checkpoint is saved before this event.
    NodeFinished {
        /// Its name.
        node: String,
        /// Its step.
        step: u32,
        /// The state after it.
        state: S,
    },
    /// A node asked for an answer; the run stops (then sends `Done`). Resume the thread with the answer.
    Interrupted(Interrupt),
    /// The run is over: it reached [`END`], or a node interrupted it. Always the last event of a run that did not
    /// fail.
    Done(GraphOutcome<S>),
}

/// The result of a graph run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GraphOutcome<S> {
    /// The state: final, or as it was before the node that interrupted.
    pub state: S,
    /// How many nodes ran (over the whole thread).
    pub steps: u32,
    /// The nodes in the order they ran.
    pub path: Vec<String>,
    /// The question waiting for an answer, when a node interrupted the run.
    pub interrupt: Option<Interrupt>,
}

/// How a thread run starts.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ThreadInput<S> {
    /// A new run from this state, whatever the thread held.
    Start(S),
    /// Go on from the latest checkpoint: after a crash, the next node runs.
    Continue,
    /// Answer the interrupt the thread is waiting on.
    Resume(Value),
}

/// The stream of a graph run.
pub type GraphStream<S> = Pin<Box<dyn Stream<Item = seshat_core_types::Result<GraphEvent<S>>> + Send>>;

type Encode<S> = Arc<dyn Fn(&S) -> seshat_core_types::Result<Value> + Send + Sync>;

/// The thread a run saves its checkpoints to.
struct Thread<S> {
    store: Arc<dyn CheckpointStore>,
    id: String,
    encode: Encode<S>,
}

impl<S: Clone + Send + Sync + 'static> CompiledGraph<S> {
    /// Runs the graph from `state` to [`END`], streaming each node's start and end.
    ///
    /// The stream ends with an error when a node fails, when a router names a target it did not declare, when the
    /// run goes past its step limit ([`ErrorKind::Limit`]), or when `cancel` fires.
    #[must_use]
    pub fn stream(&self, state: S, cancel: CancellationToken) -> GraphStream<S> {
        let first = self.inner.next.get(START).map(|next| route(next, &state, START));
        Runner::new(Arc::clone(&self.inner), state, first, 0, Vec::new(), None, None, cancel).into_stream()
    }

    /// Runs the graph to its end and returns the outcome.
    ///
    /// # Errors
    ///
    /// As [`CompiledGraph::stream`]: a node's error, an undeclared target, the step limit, or the cancellation.
    pub async fn invoke(&self, state: S, cancel: CancellationToken) -> seshat_core_types::Result<GraphOutcome<S>> {
        collect(self.stream(state, cancel)).await
    }
}

impl<S: Clone + Send + Sync + Serialize + DeserializeOwned + 'static> CompiledGraph<S> {
    /// Runs the graph on `thread`, saving a checkpoint in `store` when it starts and after each node.
    ///
    /// `Continue` and `Resume` need a checkpoint for the thread; `Resume` needs one that waits for an answer, and
    /// `Continue` refuses one that does (answer it). A finished thread given `Continue` ends at once with its state.
    #[must_use]
    pub fn stream_thread(
        &self,
        store: Arc<dyn CheckpointStore>,
        thread: impl Into<String>,
        input: ThreadInput<S>,
        cancel: CancellationToken,
    ) -> GraphStream<S> {
        let graph = Arc::clone(&self.inner);
        let thread = thread.into();
        Box::pin(
            stream::once(open(graph, store, thread, input, cancel)).flat_map(|opened| match opened {
                Ok(stream) => stream,
                Err(error) => Box::pin(stream::iter([Err(error)])) as GraphStream<S>,
            }),
        )
    }

    /// Runs the graph on `thread` to its end or its next interrupt; see [`CompiledGraph::stream_thread`].
    ///
    /// # Errors
    ///
    /// A missing or unsuitable checkpoint, a store error, or any error of [`CompiledGraph::stream`].
    pub async fn invoke_thread(
        &self,
        store: Arc<dyn CheckpointStore>,
        thread: impl Into<String>,
        input: ThreadInput<S>,
        cancel: CancellationToken,
    ) -> seshat_core_types::Result<GraphOutcome<S>> {
        collect(self.stream_thread(store, thread, input, cancel)).await
    }
}

async fn collect<S>(mut stream: GraphStream<S>) -> seshat_core_types::Result<GraphOutcome<S>> {
    while let Some(event) = stream.next().await {
        if let GraphEvent::Done(outcome) = event? {
            return Ok(outcome);
        }
    }
    Err(Error::new(
        ErrorKind::InvalidInput,
        "the graph run ended without an outcome",
    ))
}

/// Loads the thread's checkpoint and starts the run where the input says.
async fn open<S: Clone + Send + Sync + Serialize + DeserializeOwned + 'static>(
    graph: Arc<Compiled<S>>,
    store: Arc<dyn CheckpointStore>,
    id: String,
    input: ThreadInput<S>,
    cancel: CancellationToken,
) -> seshat_core_types::Result<GraphStream<S>> {
    let encode: Encode<S> = Arc::new(|state: &S| {
        serde_json::to_value(state).map_err(|error| storage("the state could not be written as JSON", error))
    });
    let thread = |store, id| {
        Some(Thread {
            store,
            id,
            encode: Arc::clone(&encode),
        })
    };
    if let ThreadInput::Start(state) = input {
        let first = graph.next.get(START).map(|next| route(next, &state, START));
        return Ok(Runner::new(graph, state, first, 0, Vec::new(), thread(store, id), None, cancel).into_stream());
    }
    let checkpoint = store
        .load(&id)
        .await?
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, format!("the thread `{id}` has no checkpoint")))?;
    let state: S = serde_json::from_value(checkpoint.state.clone())
        .map_err(|error| storage("the checkpoint's state does not fit this graph", error))?;
    let answer = match (input, &checkpoint.interrupt) {
        (ThreadInput::Resume(answer), Some(_)) => Some(answer),
        (ThreadInput::Resume(_), None) => {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("the thread `{id}` is not waiting for an answer"),
            ));
        }
        (_, Some(interrupt)) => {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "the thread `{id}` waits for an answer to `{}`: resume it with one",
                    interrupt.node
                ),
            ));
        }
        _ => None,
    };
    let next = Some(Ok(Pending {
        node: checkpoint.next,
        announced: false,
    }));
    Ok(Runner::new(
        graph,
        state,
        next,
        checkpoint.step,
        checkpoint.path,
        thread(store, id),
        answer,
        cancel,
    )
    .into_stream())
}

/// Where the run stands.
struct Runner<S> {
    graph: Arc<Compiled<S>>,
    state: Option<S>,
    /// The next node, once chosen; `None` after `Done`.
    at: Option<seshat_core_types::Result<Pending>>,
    steps: u32,
    path: Vec<String>,
    thread: Option<Thread<S>>,
    /// Whether the starting checkpoint was saved.
    started: bool,
    /// The answer for the first node, on a resume.
    answer: Option<Value>,
    /// Set when a node interrupted: sent as an event, then in the outcome.
    interrupt: Option<Interrupt>,
    cancel: CancellationToken,
}

/// The next node, and whether `NodeStarted` was already sent for it.
struct Pending {
    node: String,
    announced: bool,
}

impl<S: Clone + Send + Sync + 'static> Runner<S> {
    #[allow(
        clippy::too_many_arguments,
        reason = "a private constructor; each field is set once, here"
    )]
    fn new(
        graph: Arc<Compiled<S>>,
        state: S,
        at: Option<seshat_core_types::Result<Pending>>,
        steps: u32,
        path: Vec<String>,
        thread: Option<Thread<S>>,
        answer: Option<Value>,
        cancel: CancellationToken,
    ) -> Self {
        let started = thread.is_none() || answer.is_some();
        Self {
            graph,
            state: Some(state),
            at,
            steps,
            path,
            thread,
            started,
            answer,
            interrupt: None,
            cancel,
        }
    }

    fn into_stream(self) -> GraphStream<S> {
        Box::pin(stream::unfold(Some(self), |runner| async move {
            let mut runner = runner?;
            match runner.step().await? {
                Ok(event) => Some((Ok(event), Some(runner))),
                Err(error) => Some((Err(error), None)),
            }
        }))
    }

    /// Saves where the run stands, on a thread.
    async fn save(&self, state: &S, next: &str, interrupt: Option<Interrupt>) -> seshat_core_types::Result<()> {
        let Some(thread) = &self.thread else { return Ok(()) };
        let mut checkpoint = Checkpoint::new((thread.encode)(state)?, next, self.steps, self.path.clone());
        checkpoint.interrupt = interrupt;
        thread.store.save(&thread.id, &checkpoint).await
    }

    /// The next event, the error that ends the run, or `None` after `Done`.
    async fn step(&mut self) -> Option<seshat_core_types::Result<GraphEvent<S>>> {
        if let Some(interrupt) = self.interrupt.take() {
            let state = self.state.take()?;
            let outcome = GraphOutcome {
                state,
                steps: self.steps,
                path: std::mem::take(&mut self.path),
                interrupt: Some(interrupt),
            };
            self.at = None;
            return Some(Ok(GraphEvent::Done(outcome)));
        }
        let pending = match self.at.take()? {
            Ok(pending) => pending,
            Err(error) => return Some(Err(error)),
        };
        if !self.started {
            self.started = true;
            let state = self.state.as_ref()?;
            if let Err(error) = self.save(state, &pending.node, None).await {
                return Some(Err(error));
            }
        }
        if pending.node == END {
            let state = self.state.take()?;
            let outcome = GraphOutcome {
                state,
                steps: self.steps,
                path: std::mem::take(&mut self.path),
                interrupt: None,
            };
            return Some(Ok(GraphEvent::Done(outcome)));
        }
        if self.cancel.is_cancelled() {
            return Some(Err(Error::cancelled()));
        }
        if !pending.announced {
            if self.steps >= self.graph.max_steps {
                return Some(Err(Error::new(
                    ErrorKind::Limit,
                    format!("the graph ran {} steps without reaching END", self.graph.max_steps),
                )));
            }
            self.steps += 1;
            let event = GraphEvent::NodeStarted {
                node: pending.node.clone(),
                step: self.steps,
            };
            self.at = Some(Ok(Pending {
                node: pending.node,
                announced: true,
            }));
            return Some(Ok(event));
        }
        self.run_node(pending.node).await
    }

    /// Runs `name`, then saves the checkpoint and reports it, or the interrupt.
    async fn run_node(&mut self, name: String) -> Option<seshat_core_types::Result<GraphEvent<S>>> {
        let node = Arc::clone(self.graph.nodes.get(&name)?);
        let before = self.state.take()?;
        let ctx = NodeContext {
            step: self.steps,
            cancel: self.cancel.clone(),
            answer: self.answer.take(),
        };
        // The node takes the state by value; a clone is kept for an interrupt, which resumes from before the node.
        // Each node runs in its span: an agent node's run, model and tool calls nest under it.
        let span = tracing::info_span!("seshat.graph.node", node = %name, step = self.steps);
        let result = tokio::select! {
            biased;
            () = self.cancel.cancelled() => Err(Error::cancelled()),
            result = node(before.clone(), ctx).instrument(span) => result,
        };
        let state = match result {
            Ok(state) => state,
            Err(error) if error.kind() == ErrorKind::Interrupted => {
                // The node runs again on resume: it does not count, and the checkpoint points at it.
                self.steps -= 1;
                let payload =
                    serde_json::from_str(error.message()).unwrap_or_else(|_| Value::String(error.message().into()));
                let interrupt = Interrupt {
                    node: name.clone(),
                    payload,
                };
                if let Err(error) = self.save(&before, &name, Some(interrupt.clone())).await {
                    return Some(Err(error));
                }
                self.state = Some(before);
                self.interrupt = Some(interrupt.clone());
                return Some(Ok(GraphEvent::Interrupted(interrupt)));
            }
            Err(error) => return Some(Err(error)),
        };
        let next = self.graph.next.get(&name).map(|next| route(next, &state, &name));
        self.path.push(name.clone());
        if let Some(Ok(pending)) = &next
            && let Err(error) = self.save(&state, &pending.node, None).await
        {
            return Some(Err(error));
        }
        self.at = next;
        let event = GraphEvent::NodeFinished {
            node: name,
            step: self.steps,
            state: state.clone(),
        };
        self.state = Some(state);
        Some(Ok(event))
    }
}

/// The node after `from`, as its edge says.
fn route<S>(next: &Next<S>, state: &S, from: &str) -> seshat_core_types::Result<Pending> {
    let node = match next {
        Next::To(to) => to.clone(),
        Next::Choose { targets, router } => {
            let chosen = router(state);
            if !targets.contains(&chosen) {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    format!(
                        "the router after `{from}` chose `{chosen}`, which it did not declare ({})",
                        targets.join(", ")
                    ),
                ));
            }
            chosen
        }
    };
    Ok(Pending { node, announced: false })
}

fn storage(message: &str, error: serde_json::Error) -> Error {
    Error::new(ErrorKind::Storage, message.to_owned()).with_source(error)
}
