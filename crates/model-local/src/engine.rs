//! The trait every local engine implements.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::LocalModel;

/// The future an engine call returns.
pub type EngineFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// An engine that answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    /// The engine's own version string, when it gives one.
    pub version: Option<String>,
    /// The address it answered on.
    pub url: String,
}

/// A local engine: something on this machine, or on the network, that serves models.
pub trait LocalEngine: Send + Sync {
    /// The engine's name (`ollama`).
    fn name(&self) -> &'static str;

    /// Checks that the engine answers.
    ///
    /// # Errors
    ///
    /// [`seshat_core_types::ErrorKind::Unavailable`] when nothing answers at its address.
    fn detect(&self) -> EngineFuture<'_, Detected>;

    /// The models it holds, with what a listing tells.
    fn installed(&self) -> EngineFuture<'_, Vec<LocalModel>>;

    /// The models it holds in memory now.
    fn loaded(&self) -> EngineFuture<'_, Vec<LocalModel>>;

    /// All it knows of one model, its memory included when it is loaded.
    ///
    /// # Errors
    ///
    /// [`seshat_core_types::ErrorKind::InvalidInput`] when the engine does not have that model.
    fn describe<'a>(&'a self, name: &'a str) -> EngineFuture<'a, LocalModel>;
}

/// Where a model stands on an engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelState {
    /// The engine does not have it.
    NotInstalled,
    /// On disk, not in memory.
    Installed,
    /// In memory, ready to answer.
    Loaded,
}

/// One step of a download.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullProgress {
    /// What the engine is doing (`pulling manifest`, `pulling <digest>`, `verifying sha256 digest`, `success`).
    pub status: String,
    /// The layer being fetched, when the step is about one.
    pub digest: Option<String>,
    /// The size of that layer, in bytes.
    pub total: Option<u64>,
    /// How much of it has arrived.
    pub completed: Option<u64>,
}

impl PullProgress {
    /// Whether the download is over: the model is installed.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.status == "success"
    }
}

/// The progress of a download. Dropping it stops the download.
pub type PullStream =
    Pin<Box<dyn futures_core::Stream<Item = seshat_core_types::Result<PullProgress>> + Send + 'static>>;

/// What only some engines do: fetch models, and put them in memory or take them out. An engine that serves the one
/// model it was started with (vLLM) does not implement it.
pub trait ModelManager: LocalEngine {
    /// Downloads a model, one [`PullProgress`] at a time, ending with `success`. Stops with
    /// [`seshat_core_types::Error::cancelled`] when `cancel` is cancelled.
    fn pull(&self, name: &str, cancel: CancellationToken) -> PullStream;

    /// Puts a model in memory, so the first answer does not wait for it. It stays `keep_alive` after its last use, or
    /// as long as the engine's default when `None`.
    fn load<'a>(&'a self, name: &'a str, keep_alive: Option<Duration>) -> EngineFuture<'a, ()>;

    /// Takes a model out of memory.
    fn unload<'a>(&'a self, name: &'a str) -> EngineFuture<'a, ()>;

    /// Where a model stands.
    fn state<'a>(&'a self, name: &'a str) -> EngineFuture<'a, ModelState>;
}
