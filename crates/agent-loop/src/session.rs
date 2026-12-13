//! Sessions: a transcript that outlives one run, kept in a [`SessionStore`].
//!
//! ```
//! use std::sync::Arc;
//! use seshat_agent_loop::Agent;
//! use seshat_agent_loop::session::{MemoryStore, SessionStore};
//! use seshat_core_types::Message;
//! use seshat_model_api::{CancellationToken, ScriptedModel, Turn};
//!
//! # tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
//! let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
//! let session = store.create(Default::default()).await.unwrap();
//! let agent = Agent::builder().model(ScriptedModel::new([Turn::text("Hi!"), Turn::text("Fine.")])).build().unwrap();
//!
//! agent.run_in(Arc::clone(&store), session.id.clone(), Message::user("Hello"), CancellationToken::new()).await.unwrap();
//! agent.run_in(Arc::clone(&store), session.id.clone(), Message::user("How are you?"), CancellationToken::new()).await.unwrap();
//! let saved = store.load(&session.id).await.unwrap().unwrap();
//! assert_eq!(saved.messages.len(), 4);
//! # });
//! ```

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use seshat_core_types::{Error, ErrorKind, Message};

/// The id of a session, chosen by its store.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    /// Wraps an id a store made.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A conversation that outlives one run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Session {
    /// Its id.
    pub id: SessionId,
    /// The transcript, oldest first.
    pub messages: Vec<Message>,
    /// What compactions took out of the transcript, oldest first: the model no longer reads it, the person still can.
    #[serde(default)]
    pub archived: Vec<Message>,
    /// Tools the user approved for the whole session.
    #[serde(default)]
    pub approved_tools: BTreeSet<String>,
    /// Anything the host keeps with it: a title, an owner...
    #[serde(default)]
    pub metadata: Map<String, Value>,
}

impl Session {
    /// An empty session with `id` and `metadata`.
    #[must_use]
    pub fn new(id: SessionId, metadata: Map<String, Value>) -> Self {
        Self {
            id,
            messages: Vec::new(),
            archived: Vec::new(),
            approved_tools: BTreeSet::new(),
            metadata,
        }
    }
}

/// What a listing shows of a session.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SessionSummary {
    /// Its id.
    pub id: SessionId,
    /// Its metadata.
    pub metadata: Map<String, Value>,
    /// How many messages its transcript holds.
    pub message_count: usize,
}

impl SessionSummary {
    /// A summary of session `id` holding `message_count` messages, with no metadata (set the field after).
    #[must_use]
    pub fn new(id: SessionId, message_count: usize) -> Self {
        Self {
            id,
            metadata: Map::new(),
            message_count,
        }
    }
}

/// A passage of a past conversation that a search found.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MessageHit {
    /// The conversation it is in.
    pub session: SessionId,
    /// Its place in that conversation (in the live transcript, or in the archive of what a compaction took out).
    pub position: usize,
    /// Whether it is in the archive.
    pub archived: bool,
    /// Who wrote it: `user` or `assistant`.
    pub role: String,
    /// A short passage of it around the words found.
    pub passage: String,
    /// The metadata of the conversation (its title, its project).
    pub metadata: Map<String, Value>,
}

impl MessageHit {
    /// A hit with no metadata (set the field after).
    #[must_use]
    pub fn new(
        session: SessionId,
        position: usize,
        archived: bool,
        role: impl Into<String>,
        passage: impl Into<String>,
    ) -> Self {
        Self {
            session,
            position,
            archived,
            role: role.into(),
            passage: passage.into(),
            metadata: Map::new(),
        }
    }
}

/// A future a store returns.
pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// Where sessions live.
///
/// A session has several writers: a run keeps its transcript and its approvals, the host its metadata, and they work at
/// the same time. So each part has a write of its own, which the store applies in one step and which leaves the other
/// parts as they are.
///
/// An unknown id is an [`ErrorKind::InvalidInput`] error (except for `load`, `delete` and `update_metadata`, which say
/// so in their result); a store that cannot read or write gives [`ErrorKind::Storage`].
pub trait SessionStore: Send + Sync {
    /// Creates an empty session.
    fn create(&self, metadata: Map<String, Value>) -> StoreFuture<'_, Session>;

    /// The session `id`, or `None` when there is none.
    fn load<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, Option<Session>>;

    /// Adds `messages` at the end of the transcript of `id`: the write a run makes after each step.
    fn append<'a>(&'a self, id: &'a SessionId, messages: &'a [Message]) -> StoreFuture<'a, ()>;

    /// Sets the keys of `changes` in the metadata of `id` and removes those whose value is `null`; the other keys, the
    /// transcript, the archive and the approvals stay as they are. `false` when there is no such session.
    fn update_metadata<'a>(&'a self, id: &'a SessionId, changes: Map<String, Value>) -> StoreFuture<'a, bool>;

    /// Adds `tools` to those approved for the whole session `id`; nothing else changes.
    fn approve<'a>(&'a self, id: &'a SessionId, tools: &'a BTreeSet<String>) -> StoreFuture<'a, ()>;

    /// Replaces the transcript of `id` with `messages`, and what was taken out of it with `archived` (repairs,
    /// compactions); its metadata and approvals stay as they are.
    fn rewrite_transcript<'a>(
        &'a self,
        id: &'a SessionId,
        messages: &'a [Message],
        archived: &'a [Message],
    ) -> StoreFuture<'a, ()>;

    /// Replaces all of the stored session with `session` (same id). What another writer changed since `session` was
    /// loaded is lost, so this is for a session with one writer only; otherwise write the part that changed.
    fn replace<'a>(&'a self, session: &'a Session) -> StoreFuture<'a, ()>;

    /// Deletes the session `id`; `false` when there was none.
    fn delete<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, bool>;

    /// Every session, in the order they were created.
    fn list(&self) -> StoreFuture<'_, Vec<SessionSummary>>;

    /// The best passages of the conversations for `words` (lower case letters and digits), the best first, at most `limit`.
    /// A store with no index of the words finds nothing.
    fn search<'a>(&'a self, words: &'a [String], limit: usize) -> StoreFuture<'a, Vec<MessageHit>> {
        let _ = (words, limit);
        Box::pin(std::future::ready(Ok(Vec::new())))
    }
}

/// The error for an unknown session.
pub(crate) fn unknown(id: &SessionId) -> Error {
    Error::new(ErrorKind::InvalidInput, format!("there is no session `{id}`"))
}

/// Sessions kept in memory, gone with the process: for tests and short-lived hosts.
#[derive(Debug, Default)]
pub struct MemoryStore {
    inner: Mutex<Memory>,
}

#[derive(Debug, Default)]
struct Memory {
    next: u64,
    sessions: Vec<Session>,
}

impl MemoryStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Memory> {
        // Every update is made of assignments, pushes and removals, which do not panic half-way, so a poisoned lock holds
        // consistent data.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the session `id` while nothing else reads or writes the store.
    fn change(&self, id: &SessionId, change: impl FnOnce(&mut Session)) -> seshat_core_types::Result<()> {
        let mut memory = self.lock();
        let session = memory.sessions.iter_mut().find(|session| &session.id == id);
        change(session.ok_or_else(|| unknown(id))?);
        Ok(())
    }
}

impl SessionStore for MemoryStore {
    fn create(&self, metadata: Map<String, Value>) -> StoreFuture<'_, Session> {
        let mut memory = self.lock();
        memory.next += 1;
        let session = Session::new(SessionId::new(format!("session-{}", memory.next)), metadata);
        memory.sessions.push(session.clone());
        Box::pin(std::future::ready(Ok(session)))
    }

    fn load<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, Option<Session>> {
        let found = self.lock().sessions.iter().find(|session| &session.id == id).cloned();
        Box::pin(std::future::ready(Ok(found)))
    }

    fn append<'a>(&'a self, id: &'a SessionId, messages: &'a [Message]) -> StoreFuture<'a, ()> {
        let result = self.change(id, |session| session.messages.extend_from_slice(messages));
        Box::pin(std::future::ready(result))
    }

    fn update_metadata<'a>(&'a self, id: &'a SessionId, changes: Map<String, Value>) -> StoreFuture<'a, bool> {
        let found = self.change(id, |session| {
            for (key, value) in changes {
                if value.is_null() {
                    session.metadata.remove(&key);
                } else {
                    session.metadata.insert(key, value);
                }
            }
        });
        // An unknown id is the only way `change` fails.
        Box::pin(std::future::ready(Ok(found.is_ok())))
    }

    fn approve<'a>(&'a self, id: &'a SessionId, tools: &'a BTreeSet<String>) -> StoreFuture<'a, ()> {
        let result = self.change(id, |session| session.approved_tools.extend(tools.iter().cloned()));
        Box::pin(std::future::ready(result))
    }

    fn rewrite_transcript<'a>(
        &'a self,
        id: &'a SessionId,
        messages: &'a [Message],
        archived: &'a [Message],
    ) -> StoreFuture<'a, ()> {
        let result = self.change(id, |session| {
            session.messages = messages.to_vec();
            session.archived = archived.to_vec();
        });
        Box::pin(std::future::ready(result))
    }

    fn replace<'a>(&'a self, session: &'a Session) -> StoreFuture<'a, ()> {
        let result = self.change(&session.id, |stored| stored.clone_from(session));
        Box::pin(std::future::ready(result))
    }

    fn delete<'a>(&'a self, id: &'a SessionId) -> StoreFuture<'a, bool> {
        let mut memory = self.lock();
        let before = memory.sessions.len();
        memory.sessions.retain(|session| &session.id != id);
        let deleted = memory.sessions.len() < before;
        Box::pin(std::future::ready(Ok(deleted)))
    }

    fn list(&self) -> StoreFuture<'_, Vec<SessionSummary>> {
        let summaries = self
            .lock()
            .sessions
            .iter()
            .map(|session| SessionSummary {
                id: session.id.clone(),
                metadata: session.metadata.clone(),
                message_count: session.messages.len(),
            })
            .collect();
        Box::pin(std::future::ready(Ok(summaries)))
    }

    /// A scan of the words, for tests and short-lived hosts: the messages that hold most of them first.
    fn search<'a>(&'a self, words: &'a [String], limit: usize) -> StoreFuture<'a, Vec<MessageHit>> {
        let memory = self.lock();
        let mut found: Vec<(usize, MessageHit)> = Vec::new();
        for session in &memory.sessions {
            for (archived, messages) in [(false, &session.messages), (true, &session.archived)] {
                for (position, message) in messages.iter().enumerate() {
                    let text = message.text();
                    let lower = text.to_lowercase();
                    let count = words.iter().filter(|word| lower.contains(word.as_str())).count();
                    if count > 0 {
                        let role = match message.role {
                            seshat_core_types::Role::User => "user",
                            seshat_core_types::Role::Assistant => "assistant",
                        };
                        let passage: String = text.chars().take(240).collect();
                        let mut hit = MessageHit::new(session.id.clone(), position, archived, role, passage);
                        hit.metadata.clone_from(&session.metadata);
                        found.push((count, hit));
                    }
                }
            }
        }
        found.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        let hits = found.into_iter().take(limit).map(|(_, hit)| hit).collect();
        Box::pin(std::future::ready(Ok(hits)))
    }
}
