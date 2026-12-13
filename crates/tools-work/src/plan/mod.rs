//! Plan mode: the agent designs an approach without changing anything, puts the plan in front of the person, and waits.
//!
//! [`PlanMode`] is the state of one session. Its tools are `enter_plan_mode`, `submit_plan` and `exit_plan_mode`, with the
//! names of the Go runtime. Plan mode itself is a [`Switch`]: build the agent's policy with
//! `Policy::read_only_while(&plan.switch())` (in `seshat-agent-loop`) and, while it is on, every call that is not read-only is
//! denied, from the very next call.
//!
//! `submit_plan` does not wait for the person: it stores the plan, tells the host ([`PlanEvent::Submitted`]) and tells the
//! model to stop its turn. The person's answer is the next message of the conversation; the host records it with
//! [`PlanMode::approve`] or [`PlanMode::request_changes`]. The tools are read-only to the policy (they change only the plan
//! state), which is what lets them run in plan mode.
//!
//! ```
//! use seshat_agent_tools::ToolRegistry;
//! use seshat_tools_work::plan::PlanMode;
//!
//! # fn build() -> seshat_core_types::Result<()> {
//! let plan = PlanMode::new();
//! let mut tools = ToolRegistry::new();
//! for tool in plan.tools() {
//!     tools.register(tool)?;
//! }
//! let switch = plan.switch(); // for `Policy::read_only_while(&switch)`
//! # let _ = switch;
//! # Ok(())
//! # }
//! ```

mod tools;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use seshat_agent_tools::{Switch, Tool};

/// Where the current plan stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    /// Submitted, waiting for the person's decision.
    Pending,
    /// The person asked for changes; the model revises it and submits it again.
    ChangesRequested,
    /// The person approved it.
    Approved,
}

impl PlanStatus {
    /// The word the frontend uses.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::ChangesRequested => "changes_requested",
            Self::Approved => "approved",
        }
    }
}

/// A plan, as submitted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Plan {
    /// Its id: `plan-1`, `plan-2`, ...
    pub id: String,
    /// The kebab-case name the model gave it.
    pub slug: String,
    /// `slug.md`, the name a host can save it under.
    pub filename: String,
    /// 1 for the plan as first submitted, one more for each revision.
    pub version: u32,
    /// The plan, in markdown.
    pub content: String,
    /// Where it stands.
    pub status: PlanStatus,
}

/// What the host follows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlanEvent {
    /// A plan (or a new version of one) was submitted and waits for the person.
    Submitted(Plan),
    /// Plan mode was entered or left.
    Mode {
        /// Whether plan mode is on now.
        planning: bool,
    },
    /// The person decided: the plan's new status.
    Decided(Plan),
}

/// Why `exit_plan_mode` is refused.
pub(crate) enum Refusal {
    NotPlanning,
    UnderReview,
}

#[derive(Default)]
struct State {
    current: Option<Plan>,
    /// The versions of the current plan, the first first, each as it was decided (14.20a).
    versions: Vec<Plan>,
    next: u64,
}

/// What a session's plan mode holds, to keep it across a restart (14.20a): whether it is planning, the plan, its
/// versions, and the number of the next plan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PlanSnapshot {
    /// Whether the session is in plan mode.
    pub planning: bool,
    /// The current plan.
    pub current: Option<Plan>,
    /// Its versions, the first first.
    #[serde(default)]
    pub versions: Vec<Plan>,
    /// The number the next new plan takes.
    pub next: u64,
}

impl PlanSnapshot {
    /// Whether there is nothing to keep.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.planning && self.current.is_none() && self.next == 0
    }
}

struct Inner {
    state: Mutex<State>,
    switch: Switch,
    events: broadcast::Sender<PlanEvent>,
    /// Added to every plan id, so two sessions never name a plan alike (`plan-1-<session>`).
    suffix: Option<String>,
}

/// The plan mode of one session. Cloning gives another handle on the same state.
#[derive(Clone)]
pub struct PlanMode {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for PlanMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanMode")
            .field("planning", &self.is_planning())
            .finish_non_exhaustive()
    }
}

impl Default for PlanMode {
    fn default() -> Self {
        Self::new()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update is a few field writes, so a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PlanMode {
    /// A session that is not in plan mode and has no plan.
    #[must_use]
    pub fn new() -> Self {
        Self::build(None)
    }

    /// As [`new`](Self::new), for the session `session`: its plans are named `plan-<n>-<session>`, so a plan id alone
    /// says which session it is in (14.20a: `plan-1` was every session's first plan).
    #[must_use]
    pub fn for_session(session: &str) -> Self {
        Self::build(Some(session.to_owned()))
    }

    fn build(suffix: Option<String>) -> Self {
        let (events, _) = broadcast::channel(32);
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State::default()),
                switch: Switch::new(),
                events,
                suffix,
            }),
        }
    }

    /// What it holds, to save.
    #[must_use]
    pub fn snapshot(&self) -> PlanSnapshot {
        let state = lock(&self.inner.state);
        PlanSnapshot {
            planning: self.is_planning(),
            current: state.current.clone(),
            versions: state.versions.clone(),
            next: state.next,
        }
    }

    /// Takes back what [`snapshot`](Self::snapshot) gave, without sending events.
    pub fn restore(&self, snapshot: PlanSnapshot) {
        let mut state = lock(&self.inner.state);
        state.current = snapshot.current;
        state.versions = snapshot.versions;
        state.next = snapshot.next;
        self.inner.switch.set(snapshot.planning);
    }

    /// The versions of the current plan, the first first, each with the status it was given; empty without a plan.
    #[must_use]
    pub fn versions(&self) -> Vec<Plan> {
        lock(&self.inner.state).versions.clone()
    }

    /// The flag that is on while the session is in plan mode: give it to `Policy::read_only_while`.
    #[must_use]
    pub fn switch(&self) -> Switch {
        self.inner.switch.clone()
    }

    /// Whether the session is in plan mode.
    #[must_use]
    pub fn is_planning(&self) -> bool {
        self.inner.switch.is_on()
    }

    /// The plan the model last submitted, with its status.
    #[must_use]
    pub fn current(&self) -> Option<Plan> {
        lock(&self.inner.state).current.clone()
    }

    /// The events from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<PlanEvent> {
        self.inner.events.subscribe()
    }

    /// The three tools, sharing this state.
    #[must_use]
    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools::all(self)
    }

    /// Enters plan mode (the host can do it too, for a session the person wants to start in plan mode).
    pub fn enter(&self) {
        self.set_planning(true);
    }

    /// Leaves plan mode and forgets the plan.
    pub fn exit(&self) {
        {
            let mut state = lock(&self.inner.state);
            state.current = None;
            state.versions.clear();
        }
        self.set_planning(false);
    }

    /// The person approved the plan. With `exit`, plan mode is left too, which is how a host does it for the model (the
    /// approval message then says so). Returns the plan, or `None` when none was submitted.
    #[must_use]
    pub fn approve(&self, exit: bool) -> Option<Plan> {
        let plan = self.decide(PlanStatus::Approved)?;
        if exit {
            self.set_planning(false);
        }
        Some(plan)
    }

    /// The person asked for changes: the model revises the plan and submits it again. Returns the plan, or `None` when
    /// none was submitted.
    #[must_use]
    pub fn request_changes(&self) -> Option<Plan> {
        self.decide(PlanStatus::ChangesRequested)
    }

    /// The person edited the plan: the current plan takes `content` as a new version, still waiting for a decision.
    /// Returns it, or `None` when none was submitted.
    #[must_use]
    pub fn revise(&self, content: &str) -> Option<Plan> {
        let mut state = lock(&self.inner.state);
        let plan = state.current.as_mut()?;
        content.clone_into(&mut plan.content);
        plan.version += 1;
        plan.status = PlanStatus::Pending;
        let plan = plan.clone();
        state.versions.push(plan.clone());
        Some(plan)
    }

    fn decide(&self, status: PlanStatus) -> Option<Plan> {
        let plan = {
            let mut state = lock(&self.inner.state);
            let plan = state.current.as_mut()?;
            plan.status = status;
            let plan = plan.clone();
            // The last version takes the decision too, so the history says how each version ended.
            if let Some(last) = state.versions.last_mut() {
                last.status = status;
            }
            plan
        };
        let _ = self.inner.events.send(PlanEvent::Decided(plan.clone()));
        Some(plan)
    }

    fn set_planning(&self, on: bool) -> bool {
        let changed = self.inner.switch.is_on() != on;
        self.inner.switch.set(on);
        if changed {
            let _ = self.inner.events.send(PlanEvent::Mode { planning: on });
        }
        changed
    }

    // ---- what the tools do ----

    /// Stores a plan: a new one, or a new version of the current one when `plan_id` names it.
    pub(crate) fn submit(&self, slug: &str, content: String, plan_id: Option<&str>) -> Result<Plan, String> {
        let slug = clean_slug(slug);
        if slug.is_empty() {
            return Err("slug is required: a short kebab-case name for the plan".to_owned());
        }
        if content.trim().is_empty() {
            return Err("content is required: the full plan, in markdown".to_owned());
        }
        let plan = {
            let mut state = lock(&self.inner.state);
            let (id, version) = match (plan_id, state.current.as_ref()) {
                (Some(wanted), Some(current)) if current.id == wanted => (current.id.clone(), current.version + 1),
                (Some(wanted), _) => return Err(format!("there is no plan `{wanted}` to revise")),
                (None, _) => {
                    state.next += 1;
                    let id = match &self.inner.suffix {
                        Some(suffix) => format!("plan-{}-{suffix}", state.next),
                        None => format!("plan-{}", state.next),
                    };
                    (id, 1)
                }
            };
            let plan = Plan {
                id,
                filename: format!("{slug}.md"),
                slug,
                version,
                content,
                status: PlanStatus::Pending,
            };
            if version == 1 {
                state.versions.clear();
            }
            state.versions.push(plan.clone());
            state.current = Some(plan.clone());
            plan
        };
        let _ = self.inner.events.send(PlanEvent::Submitted(plan.clone()));
        Ok(plan)
    }

    /// Whether the model may leave plan mode now, and the plan that goes with it.
    pub(crate) fn check_exit(&self) -> Result<Option<Plan>, Refusal> {
        if !self.is_planning() {
            return Err(Refusal::NotPlanning);
        }
        let current = self.current();
        if current.as_ref().is_some_and(|plan| plan.status == PlanStatus::Pending) {
            return Err(Refusal::UnderReview);
        }
        Ok(current)
    }
}

/// A plan's name as a file name: lower case, `a-z`, `0-9` and single hyphens, at most 80 characters.
fn clean_slug(raw: &str) -> String {
    let mut slug = String::new();
    for c in raw.trim().to_lowercase().chars() {
        let c = if c == ' ' || c == '_' { '-' } else { c };
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if c == '-' && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    slug.chars().take(80).collect::<String>().trim_matches('-').to_owned()
}
