//! Long-term memory for the Seshat agent library: what earlier conversations taught about a person, a project or an
//! agent, kept as records in a [`Memories`] store and recalled into the instructions of a new conversation.
//!
//! Nothing runs by itself. A host calls [`recall`] when a conversation starts and puts the block in the agent's
//! instructions, and [`Extractor::extract`] when a conversation ends.
//!
//! ```
//! use seshat_agent_memory::{Category, Memories, MemoryRecords, NewMemory, Origin, Scope, recall};
//!
//! # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
//! let store = MemoryRecords::new();
//! let ana = Scope::User("ana".into());
//! let answers = NewMemory::new(ana.clone(), Category::Semantic, "preference", "Answer in French.", Origin::Stated);
//! store.add(answers).await.unwrap();
//! let recalled = recall(&store, &[ana], "Explain the build", 6_000, &[]).await.unwrap();
//! assert!(recalled.block.contains("- Answer in French."));
//! # });
//! ```

mod extract;
mod recall;
mod record;

use std::future::Future;
use std::pin::Pin;

pub use extract::{EXTRACTION_INSTRUCTIONS, Extractor, transcript};
pub use recall::{DEFAULT_RECALL_CHARS, Recalled, recall};
pub use record::{
    Category, Filter, Memories, Memory, MemoryId, MemoryRecords, NewMemory, Origin, Scope, Status, chain, now_millis,
    search_words,
};

/// A future a memory store returns.
pub type MemoryFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;
