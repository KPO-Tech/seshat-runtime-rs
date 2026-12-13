//! Long-term memory: off unless the person turns it on, recalled into the system prompt, kept after a turn.

pub(crate) mod conversation_search;
pub(crate) mod memory_tools;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use seshat_agent_loop::session::SessionId;
use seshat_agent_memory::{Extractor, Filter, Memories, Memory, MemoryId, NewMemory, Origin, Scope, Status, recall};
use seshat_model_api::{CancellationToken, Model};

use crate::host::Host;
use crate::store::platform::Project;
use crate::turn::state::SessionState;
use crate::util::{date_of, invalid};

const MEMORY: &str = "memory";

/// The memory settings. Recall is on: it only reads what is kept, which the person wrote or let the extraction write.
/// The extraction is opt-in (14.18d2c): nothing is learned from a conversation until `auto_extract` is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySettings {
    /// Whether memory is used at all: recalled into prompts, and kept by `remember`. On by default.
    pub enabled: bool,
    /// The most characters recalled into a prompt.
    pub max_chars: usize,
    /// Whether a model call after each turn keeps what is worth remembering (it costs a call).
    pub auto_extract: bool,
    /// What happens to a memory to confirm: one that would replace what the person stated (14.18d2a).
    #[serde(default)]
    pub conflicts: ConflictMode,
}

/// What happens to a memory the extraction keeps to confirm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictMode {
    /// The person is asked at the end of the turn, the old memory beside the new one; unanswered, it waits as with
    /// `Later`.
    #[default]
    Ask,
    /// The new memory replaces the old one at once; the history keeps the old one.
    Auto,
    /// It waits on the Memories page.
    Later,
}

impl ConflictMode {
    /// The mode as the page names it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::Later => "later",
        }
    }

    /// The mode the page names `text`; `None` for another.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Ask, Self::Auto, Self::Later]
            .into_iter()
            .find(|mode| mode.as_str() == text)
    }
}

/// A memory written in place of another, or that would be: the new one and the one it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryChange {
    /// The new memory.
    pub new: Memory,
    /// The memory it replaces or would replace, when it is still there.
    pub old: Option<Memory>,
}

/// What a session's last extraction asks or says (14.18d2a).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryRequests {
    /// The memories to confirm, with the ones they would replace ([`ConflictMode::Ask`] only).
    pub to_confirm: Vec<MemoryChange>,
    /// The memories that replaced others at once ([`ConflictMode::Auto`] only).
    pub replaced: Vec<MemoryChange>,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_chars: seshat_agent_memory::DEFAULT_RECALL_CHARS,
            auto_extract: false,
            conflicts: ConflictMode::Ask,
        }
    }
}

impl MemorySettings {
    /// Memory on, with the default size, extracting only when asked.
    #[must_use]
    pub fn on() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
}

impl Host {
    /// The memory settings.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn memory_settings(&self) -> seshat_core_types::Result<MemorySettings> {
        Ok(self.settings.get(MEMORY)?.unwrap_or_default())
    }

    /// Changes the memory settings.
    ///
    /// # Errors
    /// `max_chars` is zero, or the settings cannot be written.
    pub fn set_memory_settings(&self, settings: &MemorySettings) -> seshat_core_types::Result<()> {
        if settings.max_chars == 0 {
            return Err(invalid("`max_chars` must be at least 1"));
        }
        self.settings.set(MEMORY, settings)
    }

    /// Keeps the memory in another store than the sessions database.
    #[must_use]
    pub fn with_memory_store(mut self, store: Arc<dyn Memories>) -> Self {
        self.memory_store = Some(store);
        self
    }

    /// The person's own scope: their memories, apart from every other person's.
    fn user_scope(&self) -> Scope {
        Scope::User(self.identity.current().id)
    }

    /// The scopes the person manages (14.18g1): their own, and every project's.
    fn managed_scopes(&self) -> seshat_core_types::Result<Vec<Scope>> {
        let mut scopes = vec![self.user_scope()];
        scopes.extend(
            self.projects
                .list()?
                .into_iter()
                .map(|project| Scope::Project(project.id)),
        );
        Ok(scopes)
    }

    /// The memory `id` among those the person manages, with the scope it belongs to.
    async fn managed(&self, store: &dyn Memories, id: MemoryId) -> seshat_core_types::Result<Option<Memory>> {
        store.get(&self.managed_scopes()?, id).await
    }

    /// What memory holds for the person and their projects, whatever its status, the newest first.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn memories(&self) -> seshat_core_types::Result<Vec<Memory>> {
        let store = self.memory()?;
        store.list(&self.managed_scopes()?, &Filter::default()).await
    }

    /// Keeps a memory the person wrote, as stated by them, in one of their projects when `memory` names one (14.18g2),
    /// else in their own scope (whatever other scope it named), whether automatic memory is on or off: the setting
    /// decides what is recalled and extracted, not what the person writes. Returns it as kept.
    ///
    /// # Errors
    /// The content or kind is empty, there is no such project, there is no memory store, or it fails.
    pub async fn keep_memory(&self, mut memory: NewMemory) -> seshat_core_types::Result<Memory> {
        memory.scope = match &memory.scope {
            Scope::Project(id) if self.projects.get(id)?.is_some() => memory.scope.clone(),
            Scope::Project(id) => return Err(invalid(format!("there is no project `{id}`"))),
            _ => self.user_scope(),
        };
        memory.origin = Origin::Stated;
        // With an embedder chosen, the memory is given its vector as it is written (20.3).
        self.searching_memory()
            .ok_or_else(|| invalid("this host has no memory store"))?
            .add(memory)
            .await
    }

    /// Deletes the memory `id` of the person or one of their projects; whether there was one.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn forget_memory(&self, id: MemoryId) -> seshat_core_types::Result<bool> {
        let store = self.memory()?;
        match self.managed(store.as_ref(), id).await? {
            Some(memory) => store.delete(&memory.scope, id).await,
            None => Ok(false),
        }
    }

    /// Every memory to confirm, the newest first, with the one it would replace.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn pending_memories(&self) -> seshat_core_types::Result<Vec<MemoryChange>> {
        let store = self.memory()?;
        let pending = store
            .list(&self.managed_scopes()?, &Filter::default().with_status(Status::Pending))
            .await?;
        self.changes(store.as_ref(), pending).await
    }

    /// Settles the memory to confirm `id`: with `keep_new`, it replaces the old one; without, it is set aside.
    /// Whether there was one.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn resolve_memory(&self, id: MemoryId, keep_new: bool) -> seshat_core_types::Result<bool> {
        let store = self.memory()?;
        match self.managed(store.as_ref(), id).await? {
            Some(memory) => store.resolve(&memory.scope, id, keep_new).await,
            None => Ok(false),
        }
    }

    /// Changes what the active memory `id` says: a new version in the person's words (scope, kind, key and category
    /// kept, origin stated) supersedes it, so its history keeps what it said before. Returns the new version.
    ///
    /// # Errors
    /// There is no such active memory, the content is empty, or the store fails.
    pub async fn edit_memory(&self, id: MemoryId, content: &str) -> seshat_core_types::Result<Memory> {
        let store = self.memory()?;
        let old = self
            .managed(store.as_ref(), id)
            .await?
            .filter(|memory| memory.status == Status::Active)
            .ok_or_else(|| invalid("only an active memory can be edited"))?;
        let mut new = NewMemory::new(
            old.scope.clone(),
            old.category,
            old.kind.clone(),
            content,
            Origin::Stated,
        );
        if let Some(key) = &old.key {
            new = new.with_key(key.clone());
        }
        store.supersede(id, new).await
    }

    /// Sets the active memory `id` aside: kept, never recalled; whether there was one.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn retire_memory(&self, id: MemoryId) -> seshat_core_types::Result<bool> {
        let store = self.memory()?;
        match self.managed(store.as_ref(), id).await? {
            Some(memory) => store.retire(&memory.scope, id).await,
            None => Ok(false),
        }
    }

    /// The versions of the memory `id`, from the first to the newest; empty when there is none.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn memory_history(&self, id: MemoryId) -> seshat_core_types::Result<Vec<Memory>> {
        let store = self.memory()?;
        match self.managed(store.as_ref(), id).await? {
            Some(memory) => store.history(&memory.scope, id).await,
            None => Ok(Vec::new()),
        }
    }

    /// Every memory of the person and their projects as Markdown, to read, keep or carry elsewhere: a section per
    /// status, then per kind, each memory with where it came from, its date, and the one it replaced.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn memories_markdown(&self) -> seshat_core_types::Result<String> {
        Ok(memories_markdown(&self.memories().await?, &date_of(crate::util::now())))
    }

    /// Deletes every memory of the person and of their projects, whatever its status; how many there were.
    ///
    /// # Errors
    /// There is no memory store, or it fails.
    pub async fn forget_all_memories(&self) -> seshat_core_types::Result<usize> {
        let store = self.memory()?;
        let mut deleted = 0;
        for scope in self.managed_scopes()? {
            deleted += store.clear(&scope).await?;
        }
        Ok(deleted)
    }

    /// Deletes every memory of the project `id`, when there is a memory store; how many there were.
    pub(crate) async fn forget_project_memories(&self, id: &str) -> seshat_core_types::Result<usize> {
        match self.memory() {
            Ok(store) => store.clear(&Scope::Project(id.to_owned())).await,
            Err(_) => Ok(0),
        }
    }

    /// What the last extraction after a turn of `session` asks or says, once it has ended or `wait` has passed: in
    /// [`ConflictMode::Ask`] the memories still to confirm, in [`ConflictMode::Auto`] the ones that replaced others;
    /// nothing in [`ConflictMode::Later`].
    ///
    /// # Errors
    /// There is no memory store, or the store or the settings fail.
    pub async fn memory_requests(
        &self,
        session: &SessionId,
        wait: std::time::Duration,
    ) -> seshat_core_types::Result<MemoryRequests> {
        let written = self.state(session)?.memory_written(wait).await;
        let mode = self.memory_settings()?.conflicts;
        if written.is_empty() || mode == ConflictMode::Later {
            return Ok(MemoryRequests::default());
        }
        let store = self.memory()?;
        let scopes = self.managed_scopes()?;
        let mut records = Vec::new();
        for id in written {
            if let Some(memory) = store.get(&scopes, id).await? {
                records.push(memory);
            }
        }
        if mode == ConflictMode::Ask {
            records.retain(|memory| memory.status == Status::Pending);
        } else {
            records.retain(|memory| memory.status == Status::Active && memory.supersedes.is_some());
        }
        let changes = self.changes(store.as_ref(), records).await?;
        let mut requests = MemoryRequests::default();
        if mode == ConflictMode::Ask {
            requests.to_confirm = changes;
        } else {
            requests.replaced = changes;
        }
        Ok(requests)
    }

    /// Each of `records` with the memory it points at, in the record's own scope.
    async fn changes(
        &self,
        store: &dyn Memories,
        records: Vec<Memory>,
    ) -> seshat_core_types::Result<Vec<MemoryChange>> {
        let mut changes = Vec::new();
        for new in records {
            let old = match new.supersedes {
                Some(id) => store.get(std::slice::from_ref(&new.scope), id).await?,
                None => None,
            };
            changes.push(MemoryChange { new, old });
        }
        Ok(changes)
    }

    /// Reads a finished conversation and keeps what is worth remembering, the memories about its project in the
    /// project's scope; returns what each memory kept says. Nothing is kept for a short conversation (the extractor's
    /// own minimum).
    ///
    /// # Errors
    /// Memory is off, there is no such session, or the model or the store fails.
    pub async fn remember(&self, session: &SessionId, model: Arc<dyn Model>) -> seshat_core_types::Result<Vec<String>> {
        if !self.memory_settings()?.enabled {
            return Err(invalid("memory is off"));
        }
        let store = self.memory()?;
        let stored = self
            .sessions
            .get(session)
            .await?
            .ok_or_else(|| invalid(format!("there is no session `{session}`")))?;
        let mut extractor = Extractor::new(model);
        if let Some(project) = self.sessions.meta(session).await?.and_then(|meta| meta.project) {
            extractor = extractor.in_project(Scope::Project(project));
        }
        let kept = extractor
            .extract(
                store.as_ref(),
                &self.user_scope(),
                &stored.messages,
                Some(session.as_str()),
                CancellationToken::new(),
            )
            .await?;
        Ok(kept.into_iter().map(|memory| memory.content).collect())
    }

    /// What memory recalls for a turn that says `query`, when it is on and has something: the person's memories, and
    /// the project's when the conversation is in `project`. What the conversation was given before opens the block,
    /// and the block's memories become what it was given.
    pub(crate) async fn recall_block(
        &self,
        query: &str,
        state: &SessionState,
        project: Option<&Project>,
    ) -> Option<String> {
        let settings = self.memory_settings().ok().filter(|s| s.enabled)?;
        let store = self.searching_memory()?;
        let mut scopes = vec![self.user_scope()];
        if let Some(project) = project {
            scopes.push(Scope::Project(project.id.clone()));
        }
        let recalled = recall(store.as_ref(), &scopes, query, settings.max_chars, &state.recalled())
            .await
            .ok()?;
        state.set_recalled(recalled.ids);
        (!recalled.block.trim().is_empty()).then_some(recalled.block)
    }

    fn memory(&self) -> seshat_core_types::Result<Arc<dyn Memories>> {
        self.memory_store
            .clone()
            .ok_or_else(|| invalid("this host has no memory store"))
    }
}

/// `memories` as Markdown, exported on `today`: a section per status (active first), then per kind, the newest first.
fn memories_markdown(memories: &[Memory], today: &str) -> String {
    use std::fmt::Write as _;
    let sections = [
        (Status::Active, "Active"),
        (Status::Pending, "To confirm"),
        (Status::Superseded, "Replaced"),
        (Status::Retired, "Set aside"),
    ];
    let count = match memories.len() {
        1 => "1 memory".to_owned(),
        n => format!("{n} memories"),
    };
    let mut out = format!("# Memories\n\nExported {today}: {count}.\n");
    for (status, title) in sections {
        let mut of_status: Vec<&Memory> = memories.iter().filter(|memory| memory.status == status).collect();
        if of_status.is_empty() {
            continue;
        }
        of_status.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.id.cmp(&a.id)));
        let _ = write!(out, "\n## {title}\n");
        let mut kind = "";
        for memory in of_status {
            if memory.kind != kind {
                kind = &memory.kind;
                let _ = write!(out, "\n### {kind}\n\n");
            }
            let origin = match &memory.origin {
                Origin::Stated => "stated".to_owned(),
                Origin::Inferred => "inferred".to_owned(),
                Origin::Source(source) => format!("from {source}"),
            };
            let mut about = format!("#{}, {origin}, {}", memory.id.0, date_of(memory.created_at / 1000));
            if let Some(key) = &memory.key {
                let _ = write!(about, ", key `{key}`");
            }
            if let Some(old) = memory.supersedes {
                let _ = write!(about, ", replaces #{}", old.0);
            }
            let _ = writeln!(out, "- {} _({about})_", memory.content.replace('\n', " "));
        }
    }
    out
}
