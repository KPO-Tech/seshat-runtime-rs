//! The task list: the checklist the agent keeps while it works, and the five tools that move it.
//!
//! [`Tasks`] is the **board of one session**: build one per session, register [`Tasks::tools`] on the agent, and follow
//! the changes with [`Tasks::subscribe`]. The list is kept with the session by [`Tasks::snapshot`] and
//! [`Tasks::from_snapshot`].
//!
//! The tools are `task_create`, `task_update`, `task_get`, `task_list` and `task_stop`, with the names and fields of the Go
//! runtime. They change only the session's checklist, not the user's project, so the policy treats them as read-only:
//! no approval, and plan mode lets them through.
//!
//! ```
//! use seshat_agent_tools::ToolRegistry;
//! use seshat_tools_work::tasks::Tasks;
//!
//! # fn build() -> seshat_core_types::Result<()> {
//! let board = Tasks::new();
//! let mut tools = ToolRegistry::new();
//! for tool in board.tools() {
//!     tools.register(tool)?;
//! }
//! # Ok(())
//! # }
//! ```

mod tools;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::broadcast;

use seshat_agent_tools::Tool;

/// Where a task stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Not started.
    #[default]
    Pending,
    /// Being worked on.
    InProgress,
    /// Done and checked.
    Completed,
}

impl TaskStatus {
    /// The word the model and the frontend use.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
        }
    }
}

/// One task of the list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Task {
    /// Its id: `1`, `2`, ... in the order they were created.
    pub id: String,
    /// A brief, imperative title.
    pub subject: String,
    /// What needs to be done and why.
    pub description: String,
    /// The present continuous shown while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
    /// Where it stands.
    pub status: TaskStatus,
    /// Who works on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The ids of the tasks this one must complete before they can start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<String>,
    /// The ids of the tasks that must complete before this one can start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    /// Anything else kept with the task.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
    /// When it was created, in milliseconds since the epoch.
    pub created_at: u64,
    /// When it last changed.
    pub updated_at: u64,
}

/// A change of the list, as the host follows it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TaskEvent {
    /// A task was created.
    Created(Task),
    /// A task changed; this is its new state.
    Updated(Task),
    /// A task was removed.
    Deleted {
        /// Its id.
        id: String,
        /// Its subject.
        subject: String,
    },
}

/// What a `task_create` item asks for.
pub(crate) struct NewTask {
    pub(crate) subject: String,
    pub(crate) description: String,
    pub(crate) active_form: Option<String>,
    pub(crate) metadata: Map<String, Value>,
}

/// What a `task_update` item asks for.
#[derive(Default)]
pub(crate) struct Patch {
    pub(crate) subject: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) active_form: Option<String>,
    pub(crate) status: Option<Wanted>,
    pub(crate) owner: Option<String>,
    pub(crate) metadata: Option<Map<String, Value>>,
    pub(crate) add_blocks: Vec<String>,
    pub(crate) add_blocked_by: Vec<String>,
}

/// A status an update asks for: one of the three, or removal.
pub(crate) enum Wanted {
    Status(TaskStatus),
    Deleted,
}

/// What an update did.
pub(crate) struct Updated {
    /// The fields that changed, in the order the Go tool lists them.
    pub(crate) fields: Vec<&'static str>,
    /// The status before and after, when it changed.
    pub(crate) status: Option<(TaskStatus, TaskStatus)>,
}

type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

struct State {
    tasks: Vec<Task>,
    next: u64,
}

struct Inner {
    state: Mutex<State>,
    events: broadcast::Sender<TaskEvent>,
    clock: Clock,
}

/// The task list of one session. Cloning gives another handle on the same list.
#[derive(Clone)]
pub struct Tasks {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Tasks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tasks")
            .field("tasks", &lock(&self.inner.state).tasks.len())
            .finish()
    }
}

impl Default for Tasks {
    fn default() -> Self {
        Self::new()
    }
}

fn system_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update is a few field writes, so a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Tasks {
    /// An empty list, timed by the system clock.
    #[must_use]
    pub fn new() -> Self {
        Self::build(Vec::new(), Arc::new(system_clock))
    }

    /// The same list timed by `clock` (milliseconds since the epoch), for tests and replays.
    #[must_use]
    pub fn with_clock(self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        let tasks = lock(&self.inner.state).tasks.clone();
        Self::build(tasks, Arc::new(clock))
    }

    /// A list that starts with `tasks`, as [`Tasks::snapshot`] returned them; new ids go on after the highest one.
    #[must_use]
    pub fn from_snapshot(tasks: Vec<Task>) -> Self {
        Self::build(tasks, Arc::new(system_clock))
    }

    fn build(tasks: Vec<Task>, clock: Clock) -> Self {
        let next = tasks.iter().filter_map(|t| t.id.parse::<u64>().ok()).max().unwrap_or(0) + 1;
        let (events, _) = broadcast::channel(64);
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State { tasks, next }),
                events,
                clock,
            }),
        }
    }

    /// The tasks, in the order they were created.
    #[must_use]
    pub fn snapshot(&self) -> Vec<Task> {
        lock(&self.inner.state).tasks.clone()
    }

    /// One task.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Task> {
        lock(&self.inner.state).tasks.iter().find(|task| task.id == id).cloned()
    }

    /// The changes of the list from now on. A receiver that falls 64 events behind misses some; [`Tasks::snapshot`]
    /// gives the whole list again.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<TaskEvent> {
        self.inner.events.subscribe()
    }

    /// The five tools, sharing this list.
    #[must_use]
    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools::all(self)
    }

    fn emit(&self, event: TaskEvent) {
        // No receiver is not a problem: nobody follows the list.
        let _ = self.inner.events.send(event);
    }

    // ---- what the tools do ----

    /// Creates the tasks, in order. They are all created, or none.
    pub(crate) fn create(&self, items: Vec<NewTask>) -> Vec<Task> {
        let now = (self.inner.clock)();
        let created: Vec<Task> = {
            let mut state = lock(&self.inner.state);
            items
                .into_iter()
                .map(|item| {
                    let task = Task {
                        id: state.next.to_string(),
                        subject: item.subject,
                        description: item.description,
                        active_form: item.active_form,
                        status: TaskStatus::Pending,
                        owner: None,
                        blocks: Vec::new(),
                        blocked_by: Vec::new(),
                        metadata: item.metadata,
                        created_at: now,
                        updated_at: now,
                    };
                    state.next += 1;
                    state.tasks.push(task.clone());
                    task
                })
                .collect()
        };
        for task in &created {
            self.emit(TaskEvent::Created(task.clone()));
        }
        created
    }

    /// Applies one update, or says why it cannot be: the task is not there, or a link points nowhere. An update with an
    /// error changes nothing.
    pub(crate) fn update(&self, id: &str, patch: &Patch) -> Result<Updated, String> {
        let now = (self.inner.clock)();
        let mut state = lock(&self.inner.state);
        let Some(at) = state.tasks.iter().position(|task| task.id == id) else {
            return Err(format!("task #{id} does not exist"));
        };
        for target in patch.add_blocks.iter().chain(&patch.add_blocked_by) {
            if target == id {
                return Err(format!("task #{id} cannot be linked to itself"));
            }
            if !state.tasks.iter().any(|task| &task.id == target) {
                return Err(format!(
                    "task #{target} does not exist, so #{id} cannot be linked to it"
                ));
            }
        }
        if matches!(patch.status, Some(Wanted::Deleted)) {
            let (removed, neighbours) = remove(&mut state.tasks, at, now);
            drop(state);
            self.emit(TaskEvent::Deleted {
                id: removed.id,
                subject: removed.subject,
            });
            for neighbour in neighbours {
                self.emit(TaskEvent::Updated(neighbour));
            }
            return Ok(Updated {
                fields: vec!["deleted"],
                status: None,
            });
        }
        let (mut fields, moved) = change(&mut state.tasks[at], patch);
        for blocked in &patch.add_blocks {
            link(&mut state.tasks, id, blocked);
        }
        if !patch.add_blocks.is_empty() {
            fields.push("blocks");
        }
        for blocker in &patch.add_blocked_by {
            link(&mut state.tasks, blocker, id);
        }
        if !patch.add_blocked_by.is_empty() {
            fields.push("blockedBy");
        }
        let linked: Vec<&String> = patch.add_blocks.iter().chain(&patch.add_blocked_by).collect();
        let mut touched = Vec::new();
        for task in &mut state.tasks {
            if task.id == id || linked.contains(&&task.id) {
                task.updated_at = now;
                touched.push(task.clone());
            }
        }
        drop(state);
        // The task itself first, then the ones it was linked to.
        touched.sort_by_key(|task| task.id != id);
        for task in touched {
            self.emit(TaskEvent::Updated(task));
        }
        Ok(Updated { fields, status: moved })
    }
}

/// Removes the task at `at` and the links to it; returns it, and the tasks whose links changed.
fn remove(tasks: &mut Vec<Task>, at: usize, now: u64) -> (Task, Vec<Task>) {
    let removed = tasks.remove(at);
    let mut neighbours = Vec::new();
    for task in tasks.iter_mut() {
        let linked = task
            .blocks
            .iter()
            .chain(&task.blocked_by)
            .any(|other| *other == removed.id);
        task.blocks.retain(|other| *other != removed.id);
        task.blocked_by.retain(|other| *other != removed.id);
        if linked {
            task.updated_at = now;
            neighbours.push(task.clone());
        }
    }
    (removed, neighbours)
}

/// Applies the text, status, owner and metadata changes of a patch; returns the fields that changed, and the status
/// before and after when it moved.
fn change(task: &mut Task, patch: &Patch) -> (Vec<&'static str>, Option<(TaskStatus, TaskStatus)>) {
    let mut fields = Vec::new();
    let mut moved = None;
    if let Some(subject) = patch.subject.clone().filter(|s| !s.is_empty() && *s != task.subject) {
        task.subject = subject;
        fields.push("subject");
    }
    if let Some(description) = patch.description.clone().filter(|d| *d != task.description) {
        task.description = description;
        fields.push("description");
    }
    if let Some(form) = patch
        .active_form
        .clone()
        .filter(|f| Some(f) != task.active_form.as_ref())
    {
        task.active_form = Some(form).filter(|f| !f.is_empty());
        fields.push("activeForm");
    }
    if let Some(Wanted::Status(status)) = patch.status
        && status != task.status
    {
        moved = Some((task.status, status));
        task.status = status;
        fields.push("status");
    }
    if let Some(owner) = patch.owner.clone().filter(|o| Some(o) != task.owner.as_ref()) {
        task.owner = Some(owner).filter(|o| !o.is_empty());
        fields.push("owner");
    }
    if let Some(metadata) = &patch.metadata {
        for (key, value) in metadata {
            if value.is_null() {
                task.metadata.remove(key);
            } else {
                task.metadata.insert(key.clone(), value.clone());
            }
        }
        fields.push("metadata");
    }
    (fields, moved)
}

/// `first` must complete before `second` can start, recorded on both.
fn link(tasks: &mut [Task], first: &str, second: &str) {
    for task in tasks.iter_mut() {
        if task.id == first && !task.blocks.iter().any(|id| id == second) {
            task.blocks.push(second.to_owned());
        }
        if task.id == second && !task.blocked_by.iter().any(|id| id == first) {
            task.blocked_by.push(first.to_owned());
        }
    }
}
