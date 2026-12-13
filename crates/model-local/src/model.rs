//! What a local engine says about a model, in one shape for every engine.

use std::collections::BTreeSet;

/// What a model can do. A model may have several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Capability {
    /// Text in, text out.
    Text,
    /// Reads images.
    Vision,
    /// Takes audio as input.
    AudioIn,
    /// Produces speech.
    AudioOut,
    /// Turns text into vectors.
    Embeddings,
    /// Can call tools.
    Tools,
    /// Thinks before it answers.
    Reasoning,
}

/// The memory a loaded model takes, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    /// All of it.
    pub total: u64,
    /// The part in the graphics card's memory; the rest is in RAM.
    pub vram: u64,
}

impl Memory {
    /// The part in RAM.
    #[must_use]
    pub fn ram(&self) -> u64 {
        self.total.saturating_sub(self.vram)
    }
}

/// A model as an engine reports it. Every field but the name is absent when the engine does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalModel {
    /// The name to give the engine to use it (`lfm3:latest`).
    pub name: String,
    /// The family (`llama`, `gemma`).
    pub family: Option<String>,
    /// The architecture of the weights.
    pub architecture: Option<String>,
    /// The number of parameters.
    pub parameters: Option<u64>,
    /// The quantisation (`Q4_K_M`).
    pub quantisation: Option<String>,
    /// The size on disk, in bytes.
    pub size: Option<u64>,
    /// The longest context the model supports, in tokens.
    pub context_max: Option<u64>,
    /// The context it is loaded with, in tokens; only for a loaded model.
    pub context_set: Option<u64>,
    /// The size of the vectors it produces, or of its hidden state when it does not produce vectors.
    pub embedding_size: Option<u64>,
    /// What it takes in memory; `Some` only while it is loaded.
    pub memory: Option<Memory>,
    /// What it can do.
    pub capabilities: BTreeSet<Capability>,
}

impl LocalModel {
    /// Whether the engine holds it in memory now.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.memory.is_some()
    }
}
