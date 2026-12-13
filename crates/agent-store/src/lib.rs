//! Persistent stores of the Seshat agent library. With the feature `sqlite`: [`SqliteStore`], sessions and graph
//! checkpoints in a `SQLite` file.
//!
//! The in-memory session store lives next to its trait, in `seshat_agent_loop::session::MemoryStore`.

#[cfg(feature = "sqlite")]
mod sqlite;

#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStore;
