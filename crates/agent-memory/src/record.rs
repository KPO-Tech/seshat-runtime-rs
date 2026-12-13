//! The memory record (14.18b1): one thing remembered, whose it is, where it came from, and whether it still holds.
//!
//! A record belongs to one [`Scope`]; every call of [`Memories`] names the scopes it may touch, so a person's memories
//! are never read in another's conversation, nor a project's outside it. A record is never edited in place: a change
//! is a new record that supersedes the old one, which stays as history.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use seshat_core_types::{Error, ErrorKind};

use crate::MemoryFuture;

/// A record's id, given by the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MemoryId(pub u64);

/// Whose a record is: one person's, one project's, or one agent's.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Scope {
    /// A person, by their id.
    User(String),
    /// A project, by its id.
    Project(String),
    /// An agent, by its name.
    Agent(String),
}

impl Scope {
    /// The scope's kind, as stored: `user`, `project` or `agent`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Project(_) => "project",
            Self::Agent(_) => "agent",
        }
    }

    /// The id of the person, project or agent.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::User(id) | Self::Project(id) | Self::Agent(id) => id,
        }
    }

    /// The scope of `kind` (as [`Scope::kind`] writes it) and `id`; `None` for an unknown kind.
    #[must_use]
    pub fn from_parts(kind: &str, id: impl Into<String>) -> Option<Self> {
        match kind {
            "user" => Some(Self::User(id.into())),
            "project" => Some(Self::Project(id.into())),
            "agent" => Some(Self::Agent(id.into())),
            _ => None,
        }
    }
}

/// What sort of memory a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// A fact or a preference: what is true.
    Semantic,
    /// Something that happened, at a time.
    Episodic,
    /// How something is done, or what to avoid.
    Procedural,
    /// A project's decision, convention or state.
    Project,
}

impl Category {
    /// The category as stored.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Semantic => "semantic",
            Self::Episodic => "episodic",
            Self::Procedural => "procedural",
            Self::Project => "project",
        }
    }

    /// The category stored as `text`; `None` for an unknown one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Semantic, Self::Episodic, Self::Procedural, Self::Project]
            .into_iter()
            .find(|category| category.as_str() == text)
    }

    /// The category an old entity of `kind` (14.7d2) is moved into.
    #[must_use]
    pub fn of_entity_kind(kind: &str) -> Self {
        match kind.trim().to_lowercase().as_str() {
            "procedure" | "pitfall" => Self::Procedural,
            "project" | "decision" => Self::Project,
            _ => Self::Semantic,
        }
    }
}

/// Where a record came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "source", rename_all = "snake_case")]
pub enum Origin {
    /// The person said it.
    Stated,
    /// The model drew it from the conversation.
    Inferred,
    /// Taken from a source: a file, a page, a document, named here.
    Source(String),
}

/// Whether a record still holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// It holds.
    Active,
    /// A newer record replaced it; it is kept as history.
    Superseded,
    /// Set aside: no longer true or no longer wanted, kept until deleted.
    Retired,
    /// To confirm (14.18d1): it would replace the memory it points at, which the person said in their own words, and
    /// waits for them to choose; never recalled until then.
    Pending,
}

impl Status {
    /// The status as stored.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Retired => "retired",
            Self::Pending => "pending",
        }
    }

    /// The status stored as `text`; `None` for an unknown one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Active, Self::Superseded, Self::Retired, Self::Pending]
            .into_iter()
            .find(|status| status.as_str() == text)
    }
}

/// A record to add: what the caller knows. The store gives it its id, its dates and the active status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NewMemory {
    /// Whose it is.
    pub scope: Scope,
    /// What sort of memory it is.
    pub category: Category,
    /// A finer kind: `preference`, `fact`, `decision`, `procedure`, `pitfall`...
    pub kind: String,
    /// A known preference or setting is found again by its key (`answer_language`); compared without case.
    pub key: Option<String>,
    /// What is remembered, in words.
    pub content: String,
    /// Where it came from.
    pub origin: Origin,
    /// The session it came from.
    pub session: Option<String>,
    /// The message of that session it came from, by position.
    pub message: Option<u64>,
}

impl NewMemory {
    /// `content` of `kind` and `category`, for `scope`, from `origin`; no key, session or message.
    #[must_use]
    pub fn new(
        scope: Scope,
        category: Category,
        kind: impl Into<String>,
        content: impl Into<String>,
        origin: Origin,
    ) -> Self {
        Self {
            scope,
            category,
            kind: kind.into(),
            key: None,
            content: content.into(),
            origin,
            session: None,
            message: None,
        }
    }

    /// With `key`.
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// From message `message` of session `session`.
    #[must_use]
    pub fn from_message(mut self, session: impl Into<String>, message: Option<u64>) -> Self {
        self.session = Some(session.into());
        self.message = message;
        self
    }

    /// The record trimmed, its key in lower case; an error when the content or kind is empty.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for an empty content or kind.
    pub fn normalized(mut self) -> seshat_core_types::Result<Self> {
        self.content = self.content.trim().to_owned();
        self.kind = self.kind.trim().to_lowercase();
        self.key = self
            .key
            .map(|key| key.trim().to_lowercase())
            .filter(|key| !key.is_empty());
        if self.content.is_empty() || self.kind.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "a memory needs a content and a kind",
            ));
        }
        Ok(self)
    }
}

/// A record as the store keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Memory {
    /// Its id.
    pub id: MemoryId,
    /// Whose it is.
    pub scope: Scope,
    /// What sort of memory it is.
    pub category: Category,
    /// A finer kind, in lower case.
    pub kind: String,
    /// Its key, in lower case.
    pub key: Option<String>,
    /// What is remembered.
    pub content: String,
    /// Where it came from.
    pub origin: Origin,
    /// The session it came from.
    pub session: Option<String>,
    /// The message of that session it came from.
    pub message: Option<u64>,
    /// Whether it still holds.
    pub status: Status,
    /// Since when it holds, in milliseconds since 1970.
    pub valid_from: u64,
    /// Until when it held, once superseded or retired.
    pub valid_until: Option<u64>,
    /// The record it replaced.
    pub supersedes: Option<MemoryId>,
    /// When it was written.
    pub created_at: u64,
    /// When its status last changed.
    pub updated_at: u64,
}

impl Memory {
    /// The record `id` made of `new` at `now`, active.
    #[must_use]
    pub fn from_new(id: MemoryId, new: NewMemory, supersedes: Option<MemoryId>, now: u64) -> Self {
        Self {
            id,
            scope: new.scope,
            category: new.category,
            kind: new.kind,
            key: new.key,
            content: new.content,
            origin: new.origin,
            session: new.session,
            message: new.message,
            status: Status::Active,
            valid_from: now,
            valid_until: None,
            supersedes,
            created_at: now,
            updated_at: now,
        }
    }
}

/// Which records [`Memories::list`] returns; the default returns them all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Filter {
    /// Only this category.
    pub category: Option<Category>,
    /// Only this kind (without case).
    pub kind: Option<String>,
    /// Only this status.
    pub status: Option<Status>,
}

impl Filter {
    /// The active records only.
    #[must_use]
    pub fn active() -> Self {
        Self::default().with_status(Status::Active)
    }

    /// Only the records of `status`.
    #[must_use]
    pub fn with_status(mut self, status: Status) -> Self {
        self.status = Some(status);
        self
    }

    /// Only the records of `category`.
    #[must_use]
    pub fn with_category(mut self, category: Category) -> Self {
        self.category = Some(category);
        self
    }

    /// Only the records of `kind` (without case).
    #[must_use]
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// Whether `memory` passes.
    #[must_use]
    pub fn accepts(&self, memory: &Memory) -> bool {
        self.category.is_none_or(|category| category == memory.category)
            && self
                .kind
                .as_ref()
                .is_none_or(|kind| kind.trim().eq_ignore_ascii_case(&memory.kind))
            && self.status.is_none_or(|status| status == memory.status)
    }
}

/// Where memory records live. Every call names the scopes it may touch; a record of another scope is not seen.
pub trait Memories: Send + Sync {
    /// Adds `new`, active.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for an empty content or kind; the store's error.
    fn add(&self, new: NewMemory) -> MemoryFuture<'_, Memory>;

    /// The record `id`, when it belongs to one of `scopes`.
    fn get<'a>(&'a self, scopes: &'a [Scope], id: MemoryId) -> MemoryFuture<'a, Option<Memory>>;

    /// The records of `scopes` that `filter` accepts, the newest first.
    fn list<'a>(&'a self, scopes: &'a [Scope], filter: &'a Filter) -> MemoryFuture<'a, Vec<Memory>>;

    /// The active record of `scope` with `key` (without case), the newest when there are several.
    fn by_key<'a>(&'a self, scope: &'a Scope, key: &'a str) -> MemoryFuture<'a, Option<Memory>>;

    /// At most `limit` active records of `scopes` matching the words of `text`, the best first.
    fn search<'a>(&'a self, scopes: &'a [Scope], text: &'a str, limit: usize) -> MemoryFuture<'a, Vec<Memory>>;

    /// Replaces the active record `old` by `new`, in one write: `old` is superseded and ends now, `new` points at it.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] when `old` is not an active record of `new`'s scope, or `new` is empty.
    fn supersede(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory>;

    /// Keeps `new` to confirm: pending, pointing at `old`, the active record of `new`'s scope it would replace.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] when `old` is not an active record of `new`'s scope, or `new` is empty.
    fn propose(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory>;

    /// Settles the pending record `id` of `scope`: with `keep_new`, it becomes active and supersedes the record it
    /// points at (when that one is still active); without, it is set aside (retired). Whether there was such a
    /// pending record.
    fn resolve<'a>(&'a self, scope: &'a Scope, id: MemoryId, keep_new: bool) -> MemoryFuture<'a, bool>;

    /// Retires the active record `id` of `scope`; whether there was one.
    fn retire<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool>;

    /// Deletes the record `id` of `scope`, whatever its status; whether there was one.
    fn delete<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool>;

    /// The versions of the record `id` of `scope`, from the first to the newest; empty when there is no such record.
    fn history<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, Vec<Memory>>;

    /// Deletes every record of `scope`, whatever its status; how many there were (14.18e1).
    fn clear<'a>(&'a self, scope: &'a Scope) -> MemoryFuture<'a, usize>;

    /// Keeps the vector that `model` made for the record `id` (20.3), replacing the one of the same model. A store that keeps no
    /// vectors does nothing.
    fn put_vector<'a>(&'a self, id: MemoryId, model: &'a str, vector: &'a [f32]) -> MemoryFuture<'a, ()> {
        let _ = (id, model, vector);
        Box::pin(std::future::ready(Ok(())))
    }

    /// The vectors that `model` made for the active records of `scopes`.
    fn vectors<'a>(&'a self, scopes: &'a [Scope], model: &'a str) -> MemoryFuture<'a, Vec<(MemoryId, Vec<f32>)>> {
        let _ = (scopes, model);
        Box::pin(std::future::ready(Ok(Vec::new())))
    }

    /// The active records of `scopes` that have no vector from `model` yet, the newest first, at most `limit`: what is still to
    /// be embedded.
    fn without_vector<'a>(
        &'a self,
        scopes: &'a [Scope],
        model: &'a str,
        limit: usize,
    ) -> MemoryFuture<'a, Vec<Memory>> {
        let _ = (scopes, model, limit);
        Box::pin(std::future::ready(Ok(Vec::new())))
    }
}

/// The time now, in milliseconds since 1970.
#[must_use]
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

/// The versions linked to `id` among `records`, from the first to the newest. Store implementations share it.
#[must_use]
pub fn chain(records: &[Memory], id: MemoryId) -> Vec<Memory> {
    let by_id: HashMap<MemoryId, &Memory> = records.iter().map(|memory| (memory.id, memory)).collect();
    let Some(start) = by_id.get(&id) else {
        return Vec::new();
    };
    let mut versions = vec![(*start).clone()];
    let mut back = start.supersedes;
    while let Some(previous) = back.and_then(|previous| by_id.get(&previous)) {
        versions.insert(0, (*previous).clone());
        back = previous.supersedes;
    }
    let mut ahead = id;
    while let Some(next) = records.iter().find(|memory| memory.supersedes == Some(ahead)) {
        versions.push(next.clone());
        ahead = next.id;
    }
    versions
}

/// The lower-case words of `text` a search looks for: letters and digits, two or more of them.
#[must_use]
pub fn search_words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
    {
        if !words.iter().any(|seen| seen == word) {
            words.push(word.to_owned());
        }
    }
    words
}

/// Memory records kept in this process, gone with it. Search counts the words found in the content and the key.
#[derive(Debug, Default)]
pub struct MemoryRecords {
    inner: Mutex<(u64, Vec<Memory>)>,
}

impl MemoryRecords {
    /// No records.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, (u64, Vec<Memory>)> {
        // Each change finishes before the lock is released, so a poisoned lock holds consistent data.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `new`, active, or pending when `pending`; an `old` given must be an active record of its scope, and is
    /// superseded unless `new` is pending.
    fn insert(&self, new: NewMemory, old: Option<MemoryId>, pending: bool) -> seshat_core_types::Result<Memory> {
        let new = new.normalized()?;
        let now = now_millis();
        let mut inner = self.lock();
        if let Some(old) = old {
            let scope = new.scope.clone();
            let Some(record) = inner
                .1
                .iter_mut()
                .find(|memory| memory.id == old && memory.scope == scope && memory.status == Status::Active)
            else {
                return Err(not_active());
            };
            if !pending {
                record.status = Status::Superseded;
                record.valid_until = Some(now);
                record.updated_at = now;
            }
        }
        inner.0 += 1;
        let mut memory = Memory::from_new(MemoryId(inner.0), new, old, now);
        if pending {
            memory.status = Status::Pending;
        }
        inner.1.push(memory.clone());
        Ok(memory)
    }
}

fn not_active() -> Error {
    Error::new(
        ErrorKind::InvalidInput,
        "the memory to replace is not an active memory of that scope",
    )
}

impl Memories for MemoryRecords {
    fn add(&self, new: NewMemory) -> MemoryFuture<'_, Memory> {
        Box::pin(std::future::ready(self.insert(new, None, false)))
    }

    fn get<'a>(&'a self, scopes: &'a [Scope], id: MemoryId) -> MemoryFuture<'a, Option<Memory>> {
        let found = self
            .lock()
            .1
            .iter()
            .find(|memory| memory.id == id && scopes.contains(&memory.scope))
            .cloned();
        Box::pin(std::future::ready(Ok(found)))
    }

    fn list<'a>(&'a self, scopes: &'a [Scope], filter: &'a Filter) -> MemoryFuture<'a, Vec<Memory>> {
        let found = self
            .lock()
            .1
            .iter()
            .rev()
            .filter(|memory| scopes.contains(&memory.scope) && filter.accepts(memory))
            .cloned()
            .collect();
        Box::pin(std::future::ready(Ok(found)))
    }

    fn by_key<'a>(&'a self, scope: &'a Scope, key: &'a str) -> MemoryFuture<'a, Option<Memory>> {
        let key = key.trim().to_lowercase();
        let found = self
            .lock()
            .1
            .iter()
            .rev()
            .find(|memory| {
                &memory.scope == scope && memory.status == Status::Active && memory.key.as_deref() == Some(&key)
            })
            .cloned();
        Box::pin(std::future::ready(Ok(found)))
    }

    fn search<'a>(&'a self, scopes: &'a [Scope], text: &'a str, limit: usize) -> MemoryFuture<'a, Vec<Memory>> {
        let words = search_words(text);
        let mut ranked: Vec<(usize, Memory)> = self
            .lock()
            .1
            .iter()
            .filter(|memory| scopes.contains(&memory.scope) && memory.status == Status::Active)
            .filter_map(|memory| {
                let haystack =
                    format!("{} {}", memory.content, memory.key.as_deref().unwrap_or_default()).to_lowercase();
                let found = search_words(&haystack);
                let points = words.iter().filter(|word| found.contains(word)).count();
                (points > 0).then(|| (points, memory.clone()))
            })
            .collect();
        ranked.sort_by(|(a, x), (b, y)| b.cmp(a).then(y.id.cmp(&x.id)));
        Box::pin(std::future::ready(Ok(ranked
            .into_iter()
            .take(limit)
            .map(|(_, memory)| memory)
            .collect())))
    }

    fn supersede(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory> {
        Box::pin(std::future::ready(self.insert(new, Some(old), false)))
    }

    fn propose(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory> {
        Box::pin(std::future::ready(self.insert(new, Some(old), true)))
    }

    fn resolve<'a>(&'a self, scope: &'a Scope, id: MemoryId, keep_new: bool) -> MemoryFuture<'a, bool> {
        let now = now_millis();
        let mut inner = self.lock();
        let Some(index) = inner
            .1
            .iter()
            .position(|memory| memory.id == id && &memory.scope == scope && memory.status == Status::Pending)
        else {
            return Box::pin(std::future::ready(Ok(false)));
        };
        let old = inner.1[index].supersedes;
        let pending = &mut inner.1[index];
        pending.status = if keep_new { Status::Active } else { Status::Retired };
        pending.updated_at = now;
        if keep_new {
            pending.valid_from = now;
            if let Some(record) = inner
                .1
                .iter_mut()
                .find(|memory| Some(memory.id) == old && memory.status == Status::Active)
            {
                record.status = Status::Superseded;
                record.valid_until = Some(now);
                record.updated_at = now;
            }
        } else {
            pending.valid_until = Some(now);
        }
        Box::pin(std::future::ready(Ok(true)))
    }

    fn retire<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool> {
        let now = now_millis();
        let mut inner = self.lock();
        let retired = inner
            .1
            .iter_mut()
            .find(|memory| memory.id == id && &memory.scope == scope && memory.status == Status::Active)
            .map(|memory| {
                memory.status = Status::Retired;
                memory.valid_until = Some(now);
                memory.updated_at = now;
            })
            .is_some();
        Box::pin(std::future::ready(Ok(retired)))
    }

    fn delete<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool> {
        let mut inner = self.lock();
        let before = inner.1.len();
        inner.1.retain(|memory| !(memory.id == id && &memory.scope == scope));
        let deleted = inner.1.len() < before;
        if deleted {
            for memory in &mut inner.1 {
                if memory.supersedes == Some(id) {
                    memory.supersedes = None;
                }
            }
        }
        Box::pin(std::future::ready(Ok(deleted)))
    }

    fn clear<'a>(&'a self, scope: &'a Scope) -> MemoryFuture<'a, usize> {
        let mut inner = self.lock();
        let before = inner.1.len();
        inner.1.retain(|memory| &memory.scope != scope);
        Box::pin(std::future::ready(Ok(before - inner.1.len())))
    }

    fn history<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, Vec<Memory>> {
        let inner = self.lock();
        let own: Vec<Memory> = inner
            .1
            .iter()
            .filter(|memory| &memory.scope == scope)
            .cloned()
            .collect();
        Box::pin(std::future::ready(Ok(chain(&own, id))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, Scope, Status, search_words};

    #[test]
    fn stored_names_read_back() {
        for category in [
            Category::Semantic,
            Category::Episodic,
            Category::Procedural,
            Category::Project,
        ] {
            assert_eq!(Category::parse(category.as_str()), Some(category));
        }
        for status in [Status::Active, Status::Superseded, Status::Retired, Status::Pending] {
            assert_eq!(Status::parse(status.as_str()), Some(status));
        }
        let scope = Scope::Project("p1".into());
        assert_eq!(Scope::from_parts(scope.kind(), scope.id()), Some(scope));
        assert_eq!(Scope::from_parts("team", "x"), None);
        assert_eq!(Category::of_entity_kind(" Pitfall "), Category::Procedural);
        assert_eq!(Category::of_entity_kind("decision"), Category::Project);
        assert_eq!(Category::of_entity_kind("preference"), Category::Semantic);
    }

    #[test]
    fn search_words_are_distinct_lower_case_and_not_single_letters() {
        assert_eq!(
            search_words("Use cargo, CARGO and a C-compiler"),
            ["use", "cargo", "and", "compiler"]
        );
    }
}
