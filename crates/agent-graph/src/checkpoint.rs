//! Checkpoints: where a graph run stands, saved after each step so a thread can go on after a crash or an interrupt.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A node waiting for an answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Interrupt {
    /// The node that asked; it runs again with the answer.
    pub node: String,
    /// What it asked (a question, a proposal to approve...).
    pub payload: Value,
}

impl Interrupt {
    /// `node` asking `payload`.
    #[must_use]
    pub fn new(node: impl Into<String>, payload: Value) -> Self {
        Self {
            node: node.into(),
            payload,
        }
    }
}

/// Where a thread stands: its state, the node to run next ([`crate::END`] when done), and how it got there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Checkpoint {
    /// The state, as JSON.
    pub state: Value,
    /// The node to run next, or [`crate::END`].
    pub next: String,
    /// How many nodes ran so far.
    pub step: u32,
    /// The nodes that ran, in order.
    pub path: Vec<String>,
    /// The question waiting for an answer, if a node interrupted.
    pub interrupt: Option<Interrupt>,
}

impl Checkpoint {
    /// A checkpoint for `state` with `next` to run.
    #[must_use]
    pub fn new(state: Value, next: impl Into<String>, step: u32, path: Vec<String>) -> Self {
        Self {
            state,
            next: next.into(),
            step,
            path,
            interrupt: None,
        }
    }
}

/// A future a checkpoint store returns.
pub type CheckpointFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// Where checkpoints live: the latest one per thread.
pub trait CheckpointStore: Send + Sync {
    /// Saves `checkpoint` as the latest of `thread`.
    fn save<'a>(&'a self, thread: &'a str, checkpoint: &'a Checkpoint) -> CheckpointFuture<'a, ()>;

    /// The latest checkpoint of `thread`, or `None`.
    fn load<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, Option<Checkpoint>>;

    /// Forgets `thread`; `false` when there was nothing.
    fn delete<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, bool>;
}

/// Checkpoints kept in memory, gone with the process.
#[derive(Debug, Default)]
pub struct MemoryCheckpoints {
    threads: Mutex<HashMap<String, Checkpoint>>,
}

impl MemoryCheckpoints {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Checkpoint>> {
        // Every update is one insert or removal, so a poisoned lock holds consistent data.
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CheckpointStore for MemoryCheckpoints {
    fn save<'a>(&'a self, thread: &'a str, checkpoint: &'a Checkpoint) -> CheckpointFuture<'a, ()> {
        self.lock().insert(thread.to_owned(), checkpoint.clone());
        Box::pin(std::future::ready(Ok(())))
    }

    fn load<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, Option<Checkpoint>> {
        let found = self.lock().get(thread).cloned();
        Box::pin(std::future::ready(Ok(found)))
    }

    fn delete<'a>(&'a self, thread: &'a str) -> CheckpointFuture<'a, bool> {
        let removed = self.lock().remove(thread).is_some();
        Box::pin(std::future::ready(Ok(removed)))
    }
}
