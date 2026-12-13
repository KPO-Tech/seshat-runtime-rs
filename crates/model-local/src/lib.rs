//! Local model engines: find them, list their models and describe each in one shape, whatever the engine.
//!
//! Ollama is the first engine (feature `ollama`); every request goes through [`seshat_core_egress::EgressClient`]. See
//! `docs/decisions/0006-seshat-local-engines.md`.

mod engine;
#[cfg(feature = "huggingface")]
pub mod gguf;
#[cfg(feature = "huggingface")]
pub mod huggingface;
#[cfg(feature = "install")]
pub mod install;
#[cfg(feature = "llamacpp")]
pub mod llamacpp;
mod model;
#[cfg(feature = "ollama")]
pub mod ollama;
#[cfg(any(feature = "llamacpp", feature = "vllm"))]
mod served;
#[cfg(feature = "vllm")]
pub mod vllm;

pub use engine::{Detected, EngineFuture, LocalEngine, ModelManager, ModelState, PullProgress, PullStream};
pub use model::{Capability, LocalModel, Memory};
pub use tokio_util::sync::CancellationToken;
