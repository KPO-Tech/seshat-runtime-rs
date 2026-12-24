//! Sessions as the product sees them: a title, a pin, a project, a source, two dates.
//!
//! A facade over the engine's [`SessionStore`]: the product's fields live in the session's own metadata map, so the
//! store needs no schema for them and any store (`SQLite`, memory) works.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value};
use seshat_agent_loop::session::{Session, SessionId, SessionStore, SessionSummary};
use seshat_core_types::{Message, Usage};

use crate::util::{date_of, now};

const TITLE: &str = "title";
const PINNED: &str = "pinned";
const PROJECT: &str = "project";
const SOURCE: &str = "source";
const CREATED: &str = "created_at";
const UPDATED: &str = "updated_at";
// A sub-agent kept with its conversation (14.15).
const PARENT: &str = "parent";
const PARENT_CALL: &str = "parent_call";
const AGENT_TYPE: &str = "agent_type";
const OUTCOME: &str = "outcome";
const TURNS: &str = "turns";
const ERROR: &str = "error";
const STARTED: &str = "started_at";
const INPUT_TOKENS: &str = "input_tokens";
const OUTPUT_TOKENS: &str = "output_tokens";
/// The metadata key of the tokens spent by day: each date's input, output and cache.
const USAGE_DAYS: &str = "usage_days";
/// The days a conversation keeps, more than the year the page shows.
const USAGE_DAYS_KEPT: usize = 400;

/// The tokens the kept conversations spent, by day (24.9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TokenActivity {
    /// Today, `YYYY-MM-DD` (UTC).
    pub today: String,
    /// The days with something spent, the oldest first.
    pub days: Vec<TokenDay>,
}

/// What one day spent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TokenDay {
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    /// Input tokens that did not pass by the prompt cache.
    pub input_tokens: u64,
    /// Generated tokens.
    pub output_tokens: u64,
    /// Input tokens read from the prompt cache or written to it.
    pub cache_tokens: u64,
}

/// The three figures of a day as kept; what is not a number counts for nothing.
fn figures(spent: &Value) -> [u64; 3] {
    std::array::from_fn(|n| spent.get(n).and_then(Value::as_u64).unwrap_or(0))
}

/// `days`, the tokens of a conversation by date, with `spent` added to `date`; past [`USAGE_DAYS_KEPT`], the oldest go.
fn with_usage(days: Option<&Value>, date: &str, spent: [u64; 3]) -> Value {
    let mut days = days.and_then(Value::as_object).cloned().unwrap_or_default();
    if spent != [0; 3] {
        let mut total = days.get(date).map_or([0; 3], figures);
        for (total, spent) in total.iter_mut().zip(spent) {
            *total = total.saturating_add(spent);
        }
        days.insert(date.to_owned(), total.to_vec().into());
    }
    while days.len() > USAGE_DAYS_KEPT {
        let Some(oldest) = days.keys().min().cloned() else {
            break;
        };
        days.remove(&oldest);
    }
    Value::Object(days)
}
// The context figure the runtime reported in the session's last turn, kept so the composer's gauge and the overview's
// statistics are there again after a restart (14.9d4k).
const CONTEXT_USED: &str = "context_tokens";
const CONTEXT_WINDOW: &str = "context_window";
const CONTEXT_COMPACT_AT: &str = "context_compact_at";
const LAST_STOP: &str = "last_stop";
/// The source of a sub-agent's session.
pub const SUBAGENT_SOURCE: &str = "subagent";
/// The source of a workflow step's session (14.20d1b): its records are its parent's, the run's conversation.
pub const WORKFLOW_SOURCE: &str = "workflow";
/// The source of a session begun as an analysis, from a project's input (33.1): it runs as the analyst (33.2).
pub(crate) const ANALYTICS_SOURCE: &str = "analytics";
/// The longest title a sub-agent's task gives its session.
const CHILD_TITLE_CHARS: usize = 120;

/// What the product keeps with a session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionMeta {
    /// A title, once there is one.
    pub title: Option<String>,
    /// Pinned to the top of the list.
    pub pinned: bool,
    /// The id of the project it belongs to.
    pub project: Option<String>,
    /// Where it came from (`""` or absent for a normal chat), a hint for the UI.
    pub source: Option<String>,
    /// When it was created, in seconds since the Unix epoch.
    pub created_at: u64,
    /// When it last changed, in seconds since the Unix epoch.
    pub updated_at: u64,
    /// For a sub-agent's session: the conversation it worked for (14.15).
    pub parent: Option<String>,
    /// For a sub-agent's session: the id of the parent's call that started it.
    pub parent_call: Option<String>,
    /// The tokens the session's last turn read, kept for the overview's statistics after a restart.
    pub input_tokens: u64,
    /// The tokens it wrote.
    pub output_tokens: u64,
    /// The size of the conversation as the runtime last reported it during that turn.
    pub context_used: u64,
    /// The context window it was measured against.
    pub context_window: u64,
    /// The size at which the runtime works on the conversation (trimmed, then summarized).
    pub context_compact_at: u64,
    /// Why the last turn ended (the word the page knows: `max_turns`, `end_turn`...); `None` while a turn runs and before the first.
    pub last_stop: Option<String>,
}

impl SessionMeta {
    fn from_map(map: &Map<String, Value>) -> Self {
        let text = |key: &str| {
            map.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let number = |key: &str| map.get(key).and_then(Value::as_u64).unwrap_or(0);
        Self {
            title: text(TITLE),
            pinned: map.get(PINNED).and_then(Value::as_bool).unwrap_or(false),
            project: text(PROJECT),
            source: text(SOURCE),
            created_at: number(CREATED),
            updated_at: number(UPDATED),
            parent: text(PARENT),
            parent_call: text(PARENT_CALL),
            input_tokens: number(INPUT_TOKENS),
            output_tokens: number(OUTPUT_TOKENS),
            context_used: number(CONTEXT_USED),
            context_window: number(CONTEXT_WINDOW),
            context_compact_at: number(CONTEXT_COMPACT_AT),
            last_stop: text(LAST_STOP),
        }
    }
}

/// How a sub-agent ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChildOutcome {
    /// It finished its task.
    Finished,
    /// It was stopped (by the person, or with its conversation).
    Stopped,
    /// It failed.
    Failed,
}

impl ChildOutcome {
    /// Its name, as kept and as the routes give it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }

    /// How a child ended from the reason it gives: none is finished, a cancel is a stop, anything else a failure.
    #[must_use]
    pub fn from_error(error: Option<&str>) -> Self {
        match error {
            None => Self::Finished,
            Some(e) if e.contains("cancel") => Self::Stopped,
            Some(_) => Self::Failed,
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "finished" => Self::Finished,
            "stopped" => Self::Stopped,
            _ => Self::Failed,
        }
    }
}

/// A sub-agent's work to keep: who it was, how it ended, and its whole conversation.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct KeptChild {
    /// The id of the parent's call that started it.
    pub call: String,
    /// Its type (`explore`, `general-purpose`...).
    pub agent_type: String,
    /// Its task.
    pub task: String,
    /// How it ended.
    pub outcome: ChildOutcome,
    /// The model calls it made.
    pub turns: u32,
    /// Why it did not finish, when it did not.
    pub error: Option<String>,
    /// Its whole conversation.
    pub messages: Vec<Message>,
    /// When it started, in seconds since the Unix epoch (0: when it is kept).
    pub started_at: u64,
    /// The tokens this run of it read and wrote (added to what it used before it carried on).
    pub tokens: (u64, u64),
}

impl KeptChild {
    /// A child's work: started under `call`, of `agent_type`, given `task`, ended as `outcome` after `turns` calls.
    #[must_use]
    pub fn new(
        call: impl Into<String>,
        agent_type: impl Into<String>,
        task: impl Into<String>,
        outcome: ChildOutcome,
        turns: u32,
        messages: Vec<Message>,
    ) -> Self {
        Self {
            call: call.into(),
            agent_type: agent_type.into(),
            task: task.into(),
            outcome,
            turns,
            error: None,
            messages,
            started_at: 0,
            tokens: (0, 0),
        }
    }

    /// With when it started and the tokens it read and wrote.
    #[must_use]
    pub fn with_run(mut self, started_at: u64, input_tokens: u64, output_tokens: u64) -> Self {
        self.started_at = started_at;
        self.tokens = (input_tokens, output_tokens);
        self
    }

    /// With the reason it gave for not finishing.
    #[must_use]
    pub fn with_error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }
}

/// A sub-agent kept with its conversation, as a listing gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildSession {
    /// Its own session.
    pub id: SessionId,
    /// The id of the parent's call that started it.
    pub call: String,
    /// Its type.
    pub agent_type: String,
    /// Its task (the session's title).
    pub task: String,
    /// How it ended.
    pub outcome: ChildOutcome,
    /// The model calls it made.
    pub turns: u32,
    /// Why it did not finish, when it did not.
    pub error: Option<String>,
    /// When it started, in seconds since the Unix epoch.
    pub started_at: u64,
    /// The tokens it read, over all its runs.
    pub input_tokens: u64,
    /// The tokens it wrote, over all its runs.
    pub output_tokens: u64,
    /// When it was first kept, in seconds since the Unix epoch.
    pub created_at: u64,
    /// When it was last kept.
    pub updated_at: u64,
    /// How many messages its conversation holds.
    pub message_count: usize,
}

impl ChildSession {
    fn from_summary(summary: &SessionSummary) -> Self {
        let map = &summary.metadata;
        let text = |key: &str| map.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let number = |key: &str| map.get(key).and_then(Value::as_u64).unwrap_or(0);
        Self {
            id: summary.id.clone(),
            call: text(PARENT_CALL),
            agent_type: text(AGENT_TYPE),
            task: text(TITLE),
            outcome: ChildOutcome::parse(&text(OUTCOME)),
            turns: u32::try_from(number(TURNS)).unwrap_or(u32::MAX),
            error: Some(text(ERROR)).filter(|e| !e.is_empty()),
            started_at: Some(number(STARTED))
                .filter(|t| *t > 0)
                .unwrap_or_else(|| number(CREATED)),
            input_tokens: number(INPUT_TOKENS),
            output_tokens: number(OUTPUT_TOKENS),
            created_at: number(CREATED),
            updated_at: number(UPDATED),
            message_count: summary.message_count,
        }
    }
}

fn child_of(summary: &SessionSummary, parent: &SessionId) -> bool {
    summary.metadata.get(PARENT).and_then(Value::as_str) == Some(parent.as_str())
}

/// How to start a session.
#[derive(Clone, Debug, Default)]
pub struct NewSession {
    /// The project it belongs to.
    pub project: Option<String>,
    /// Where it comes from.
    pub source: Option<String>,
    /// A title, when one is known already.
    pub title: Option<String>,
    /// The conversation it works for, which lists it among its children and takes it when deleted (14.20d1b).
    pub parent: Option<String>,
    /// What started it in the parent: a call, or a workflow run's step.
    pub parent_call: Option<String>,
}

/// One line of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionInfo {
    /// Its id.
    pub id: SessionId,
    /// Its product fields.
    pub meta: SessionMeta,
    /// How many messages its transcript holds.
    pub message_count: usize,
}

impl SessionInfo {
    fn from_summary(summary: &SessionSummary) -> Self {
        Self {
            id: summary.id.clone(),
            meta: SessionMeta::from_map(&summary.metadata),
            message_count: summary.message_count,
        }
    }
}

/// The sessions of the host.
#[derive(Clone)]
pub struct Sessions {
    store: Arc<dyn SessionStore>,
}

impl std::fmt::Debug for Sessions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sessions").finish_non_exhaustive()
    }
}

impl Sessions {
    /// Sessions over `store`.
    #[must_use]
    pub fn new(store: Arc<dyn SessionStore>) -> Self {
        Self { store }
    }

    /// The underlying store, for a run that appends to it.
    #[must_use]
    pub fn store(&self) -> Arc<dyn SessionStore> {
        Arc::clone(&self.store)
    }

    /// Starts an empty session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn create(&self, new: NewSession) -> seshat_core_types::Result<SessionInfo> {
        let stamp = now();
        let mut map = Map::new();
        map.insert(CREATED.to_owned(), stamp.into());
        map.insert(UPDATED.to_owned(), stamp.into());
        for (key, value) in [
            (TITLE, new.title),
            (PROJECT, new.project),
            (SOURCE, new.source),
            (PARENT, new.parent),
            (PARENT_CALL, new.parent_call),
        ] {
            if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
                map.insert(key.to_owned(), value.trim().into());
            }
        }
        let session = self.store.create(map).await?;
        Ok(SessionInfo {
            id: session.id,
            meta: SessionMeta::from_map(&session.metadata),
            message_count: 0,
        })
    }

    /// Every session, pinned first, then the most recently changed. With `project`, only that project's.
    ///
    /// # Errors
    /// The store fails.
    pub async fn list(&self, project: Option<&str>) -> seshat_core_types::Result<Vec<SessionInfo>> {
        let mut infos: Vec<SessionInfo> = self
            .store
            .list()
            .await?
            .iter()
            .map(SessionInfo::from_summary)
            .filter(|info| info.meta.parent.is_none())
            .filter(|info| project.is_none_or(|p| info.meta.project.as_deref() == Some(p)))
            .collect();
        infos.sort_by(|a, b| {
            b.meta
                .pinned
                .cmp(&a.meta.pinned)
                .then(b.meta.updated_at.cmp(&a.meta.updated_at))
                .then_with(|| b.id.as_str().cmp(a.id.as_str()))
        });
        Ok(infos)
    }

    /// The sessions whose title contains `needle`, case aside, in the order of [`list`](Self::list).
    ///
    /// # Errors
    /// The store fails.
    pub async fn search_title(&self, needle: &str) -> seshat_core_types::Result<Vec<SessionInfo>> {
        let needle = needle.trim().to_lowercase();
        Ok(self
            .list(None)
            .await?
            .into_iter()
            .filter(|info| {
                info.meta
                    .title
                    .as_deref()
                    .is_some_and(|t| t.to_lowercase().contains(&needle))
            })
            .collect())
    }

    /// The whole session, transcript included.
    ///
    /// # Errors
    /// The store fails.
    pub async fn get(&self, id: &SessionId) -> seshat_core_types::Result<Option<Session>> {
        self.store.load(id).await
    }

    /// The product fields of a session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn meta(&self, id: &SessionId) -> seshat_core_types::Result<Option<SessionMeta>> {
        Ok(self.store.load(id).await?.map(|s| SessionMeta::from_map(&s.metadata)))
    }

    /// Gives the session a title; an empty title removes it. `false` when there is no such session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn rename(&self, id: &SessionId, title: &str) -> seshat_core_types::Result<bool> {
        let title = Some(title.trim()).filter(|title| !title.is_empty());
        self.edit(id, [(TITLE, title.into())]).await
    }

    /// Pins or unpins a session. `false` when there is no such session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn set_pinned(&self, id: &SessionId, pinned: bool) -> seshat_core_types::Result<bool> {
        self.edit(id, [(PINNED, pinned.into())]).await
    }

    /// Moves a session to a project, or out of any (`None`). `false` when there is no such session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn set_project(&self, id: &SessionId, project: Option<&str>) -> seshat_core_types::Result<bool> {
        self.edit(id, [(PROJECT, project.into())]).await
    }

    /// Keeps the figures of the turn that just ended with the session: the tokens it read and wrote (`usage`), and the
    /// context figure the runtime reported as `context` -- the size of the conversation, its window, and the size it is
    /// worked on at. The composer's gauge and the overview's statistics are drawn from them after a restart, before any
    /// new turn reports its own. `false` when there is no such session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn record_usage(
        &self,
        id: &SessionId,
        usage: &Usage,
        context: (u64, u64, u64),
    ) -> seshat_core_types::Result<bool> {
        let (used, window, compact_at) = context;
        let Some(session) = self.store.load(id).await? else {
            return Ok(false);
        };
        let cache = usage.cache_read_tokens.saturating_add(usage.cache_write_tokens);
        let days = with_usage(
            session.metadata.get(USAGE_DAYS),
            &date_of(now()),
            [usage.input_tokens, usage.output_tokens, cache],
        );
        self.edit(
            id,
            [
                (USAGE_DAYS, days),
                (INPUT_TOKENS, usage.input_tokens.into()),
                (OUTPUT_TOKENS, usage.output_tokens.into()),
                (CONTEXT_USED, used.into()),
                (CONTEXT_WINDOW, window.into()),
                (CONTEXT_COMPACT_AT, compact_at.into()),
            ],
        )
        .await
    }

    /// The tokens the kept conversations spent, their sub-agents' included, by day (UTC), the oldest first (24.9).
    ///
    /// # Errors
    /// The store fails.
    pub async fn token_activity(&self) -> seshat_core_types::Result<TokenActivity> {
        let mut days: BTreeMap<String, [u64; 3]> = BTreeMap::new();
        for summary in self.store.list().await? {
            let Some(kept) = summary.metadata.get(USAGE_DAYS).and_then(Value::as_object) else {
                continue;
            };
            for (date, spent) in kept {
                let total = days.entry(date.clone()).or_default();
                for (total, spent) in total.iter_mut().zip(figures(spent)) {
                    *total = total.saturating_add(spent);
                }
            }
        }
        Ok(TokenActivity {
            today: date_of(now()),
            days: days
                .into_iter()
                .map(|(date, [input_tokens, output_tokens, cache_tokens])| TokenDay {
                    date,
                    input_tokens,
                    output_tokens,
                    cache_tokens,
                })
                .collect(),
        })
    }

    /// Keeps why the last turn ended, so the page can say so after a restart (an empty word forgets it: a turn starts).
    ///
    /// # Errors
    /// The store fails.
    pub async fn record_stop(&self, id: &SessionId, word: &str) -> seshat_core_types::Result<bool> {
        let word = Some(word).filter(|word| !word.is_empty());
        self.edit(id, [(LAST_STOP, word.into())]).await
    }

    /// Records that the session changed now: call it after a turn. `false` when there is no such session.
    ///
    /// # Errors
    /// The store fails.
    pub async fn touch(&self, id: &SessionId) -> seshat_core_types::Result<bool> {
        self.edit(id, []).await
    }

    /// Deletes a session; `false` when there was none. The files and the folder of the session are the
    /// [`Host`](crate::Host)'s to delete.
    ///
    /// # Errors
    /// The store fails.
    pub async fn delete(&self, id: &SessionId) -> seshat_core_types::Result<bool> {
        self.store.delete(id).await
    }

    /// The sub-agents kept with the conversation `parent`, the first started first (14.15). [`list`](Self::list) leaves
    /// them out.
    ///
    /// # Errors
    /// The store fails.
    pub async fn children(&self, parent: &SessionId) -> seshat_core_types::Result<Vec<ChildSession>> {
        let mut children: Vec<ChildSession> = self
            .store
            .list()
            .await?
            .iter()
            .filter(|summary| child_of(summary, parent))
            .map(ChildSession::from_summary)
            .collect();
        children.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.as_str().cmp(b.id.as_str()))
        });
        Ok(children)
    }

    /// Keeps a sub-agent's work as a session of its own, linked to `parent` and to the call that started it; the same
    /// child kept again (it carried on after a message) replaces the messages of its session. Its id.
    ///
    /// # Errors
    /// The store fails.
    pub async fn keep_child(&self, parent: &SessionId, child: KeptChild) -> seshat_core_types::Result<SessionId> {
        let existing = self.store.list().await?.into_iter().find(|summary| {
            child_of(summary, parent)
                && summary.metadata.get(PARENT_CALL).and_then(Value::as_str) == Some(child.call.as_str())
        });
        let loaded = match existing {
            Some(summary) => self.store.load(&summary.id).await?,
            None => None,
        };
        let mut session = match loaded {
            Some(session) => session,
            None => self.new_child(parent, &child).await?,
        };
        let map = &mut session.metadata;
        map.insert(AGENT_TYPE.to_owned(), child.agent_type.clone().into());
        map.insert(OUTCOME.to_owned(), child.outcome.as_str().into());
        map.insert(TURNS.to_owned(), child.turns.into());
        let tokens = |map: &Map<String, Value>, key: &str| map.get(key).and_then(Value::as_u64).unwrap_or(0);
        let input = tokens(map, INPUT_TOKENS).saturating_add(child.tokens.0);
        let output = tokens(map, OUTPUT_TOKENS).saturating_add(child.tokens.1);
        map.insert(INPUT_TOKENS.to_owned(), input.into());
        map.insert(OUTPUT_TOKENS.to_owned(), output.into());
        let days = with_usage(
            map.get(USAGE_DAYS),
            &date_of(now()),
            [child.tokens.0, child.tokens.1, 0],
        );
        map.insert(USAGE_DAYS.to_owned(), days);
        if child.started_at > 0 && !map.contains_key(STARTED) {
            map.insert(STARTED.to_owned(), child.started_at.into());
        }
        match &child.error {
            Some(error) => {
                map.insert(ERROR.to_owned(), error.clone().into());
            }
            None => {
                map.remove(ERROR);
            }
        }
        map.insert(UPDATED.to_owned(), now().into());
        session.messages = child.messages;
        self.store.replace(&session).await?;
        Ok(session.id)
    }

    async fn new_child(&self, parent: &SessionId, child: &KeptChild) -> seshat_core_types::Result<Session> {
        let stamp = now();
        let title: String = child.task.trim().chars().take(CHILD_TITLE_CHARS).collect();
        let mut map = Map::new();
        map.insert(CREATED.to_owned(), stamp.into());
        map.insert(UPDATED.to_owned(), stamp.into());
        map.insert(SOURCE.to_owned(), SUBAGENT_SOURCE.into());
        map.insert(PARENT.to_owned(), parent.as_str().into());
        map.insert(PARENT_CALL.to_owned(), child.call.clone().into());
        if !title.is_empty() {
            map.insert(TITLE.to_owned(), title.into());
        }
        self.store.create(map).await
    }

    /// Changes some of the metadata (a `null` value removes its key) and stamps the update time, in one write that
    /// leaves the rest of the session as it is: a turn may be writing it at the same time.
    async fn edit<const N: usize>(
        &self,
        id: &SessionId,
        changes: [(&str, Value); N],
    ) -> seshat_core_types::Result<bool> {
        let mut map: Map<String, Value> = changes
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        map.insert(UPDATED.to_owned(), now().into());
        self.store.update_metadata(id, map).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{USAGE_DAYS_KEPT, with_usage};

    #[test]
    fn the_days_of_a_conversation_add_up_and_the_oldest_go() {
        let first = with_usage(None, "2026-11-30", [1, 2, 3]);
        assert_eq!(first, json!({"2026-11-30": [1, 2, 3]}));
        let again = with_usage(Some(&first), "2026-11-30", [10, 20, 30]);
        assert_eq!(again, json!({"2026-11-30": [11, 22, 33]}));
        // What is not a record of days is started over.
        assert_eq!(
            with_usage(Some(&json!("x")), "2026-12-01", [1, 0, 0]),
            json!({"2026-12-01": [1, 0, 0]})
        );
        // Nothing spent keeps no day.
        assert_eq!(with_usage(None, "2026-11-30", [0, 0, 0]), json!({}));
        let mut days = Value::Null;
        for n in 0..=USAGE_DAYS_KEPT {
            days = with_usage(Some(&days), &format!("{n:05}"), [1, 0, 0]);
        }
        let days = days.as_object().unwrap();
        assert_eq!(days.len(), USAGE_DAYS_KEPT);
        assert!(
            !days.contains_key("00000") && days.contains_key("00001"),
            "the oldest went"
        );
    }
}
