//! What a session keeps between its turns besides the transcript: the task list, the plan mode, the file states of the
//! file tools and the tools a search found.
//!
//! The state is made the first time a turn or a call needs it and dropped with the session. Only the task list goes to
//! disk (`tasks/<session>.json`, written when a turn ends): the rest is working memory of a conversation.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use seshat_agent_loop::session::SessionId;
use seshat_agent_skills::{SkillSession, SkillSet};
use seshat_agent_team::RunningChildren;
use seshat_tools_files::fs::FileStates;
use seshat_tools_work::plan::{Plan, PlanMode, PlanSnapshot};
use seshat_tools_work::tasks::{Task, Tasks};

use crate::host::Host;
use crate::util::{safe_component, storage, write_atomic};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each update is one assignment: a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One session's working state.
pub(crate) struct SessionState {
    pub(crate) tasks: Tasks,
    pub(crate) plan: PlanMode,
    pub(crate) files: FileStates,
    /// The questions about places outside the working directory (23.4).
    pub(crate) asking: Arc<crate::permissions::access::Asking>,
    /// The sub-agents running in the session's turns, which the person can stop.
    pub(crate) children: RunningChildren,
    /// What the session's turns know of how full their context is (18.11).
    pub(crate) gauge: crate::turn::gauge::Gauge,
    loaded: Mutex<Vec<String>>,
    /// The memories the conversation was given (14.18c), in order: they open the next turn's memory block. Kept in
    /// the process only; after a restart the block is made again.
    recalled: Mutex<Vec<seshat_agent_memory::MemoryId>>,
    /// Whether an extraction runs after the session's turn (14.18d2a), so a request for its outcome waits.
    memory_running: tokio::sync::watch::Sender<bool>,
    /// The memories the session's last extraction wrote, with the number of that extraction: one that ends after a later
    /// turn began its own is not the session's last (14.21c).
    memory_written: Mutex<(u64, Vec<seshat_agent_memory::MemoryId>)>,
    skills: Mutex<Option<SkillSession>>,
    tasks_file: PathBuf,
    /// Where the plan is kept (14.20a), beside the task list: `<session>.plan.json`.
    plan_file: PathBuf,
    /// The last run of the project's checks (14.20b), as the host saw it, kept in `<session>.checks.json`.
    checks: Mutex<Option<crate::project::checks::ChecksRun>>,
    checks_file: PathBuf,
    /// The git worktree the session works in (`enter_worktree`), kept in `<session>.worktree.json` so that it outlives a turn.
    worktree: Mutex<Option<seshat_tools_code::worktree::ActiveWorktree>>,
    worktree_file: PathBuf,
    /// What each command and sub-agent call changed in the folder (25.4), the oldest first, kept in
    /// `<session>.changes.json`.
    changes: Mutex<Vec<(String, crate::project::command_changes::CallChanges)>>,
    changes_file: PathBuf,
    /// Every review verdict of the session (14.20c), the first first, kept in `<session>.reviews.json`.
    reviews: Mutex<Vec<crate::project::review::ReviewRecord>>,
    reviews_file: PathBuf,
    /// The repo map of the session's project for its prompt (14.10h2), set once when made: the map, or `None` when
    /// there is none (no source file, or the build stopped).
    repo_map: std::sync::OnceLock<Option<String>>,
    /// Whether a turn started making it (it is made in the background, once).
    repo_map_started: std::sync::atomic::AtomicBool,
    /// Woken when it is set.
    repo_map_ready: tokio::sync::Notify,
    /// Set while a workflow run without a plan step goes on in the session (14.20e1): an earlier run's plan, still the
    /// session's, is not this change's, so a review neither reads it nor names it.
    without_plan: std::sync::atomic::AtomicBool,
}

impl SessionState {
    pub(crate) fn open(tasks_file: PathBuf, deny_read: Vec<PathBuf>) -> Self {
        // A list that cannot be read is left alone on disk and the session starts with none: it is a to-do list, not
        // something worth refusing a conversation for.
        let saved: Vec<Task> = std::fs::read_to_string(&tasks_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // The plan too (14.20a): it was kept in memory only, so a restart lost it and the person's decision. Named after
        // the session, so a plan id alone says where it is.
        let session = tasks_file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        let plan_file = tasks_file.with_extension("plan.json");
        let plan = PlanMode::for_session(&session);
        if let Some(snapshot) = std::fs::read_to_string(&plan_file)
            .ok()
            .and_then(|text| serde_json::from_str::<PlanSnapshot>(&text).ok())
        {
            plan.restore(snapshot);
        }
        let checks_file = tasks_file.with_extension("checks.json");
        let checks = std::fs::read_to_string(&checks_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let worktree_file = tasks_file.with_extension("worktree.json");
        let worktree = std::fs::read_to_string(&worktree_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        let changes_file = tasks_file.with_extension("changes.json");
        let changes = std::fs::read_to_string(&changes_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let reviews_file = tasks_file.with_extension("reviews.json");
        let reviews = std::fs::read_to_string(&reviews_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            tasks: Tasks::from_snapshot(saved),
            plan,
            // The profile is never granted whole, though no folder in it is kept out of reach.
            files: FileStates::default()
                .denying(deny_read)
                .never_whole(std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)),
            asking: Arc::default(),
            children: RunningChildren::new(),
            gauge: crate::turn::gauge::Gauge::default(),
            loaded: Mutex::new(Vec::new()),
            recalled: Mutex::new(Vec::new()),
            memory_running: tokio::sync::watch::Sender::new(false),
            memory_written: Mutex::new((0, Vec::new())),
            skills: Mutex::new(None),
            tasks_file,
            plan_file,
            checks: Mutex::new(checks),
            checks_file,
            worktree: Mutex::new(worktree),
            worktree_file,
            changes: Mutex::new(changes),
            changes_file,
            reviews: Mutex::new(reviews),
            reviews_file,
            repo_map: std::sync::OnceLock::new(),
            repo_map_started: std::sync::atomic::AtomicBool::new(false),
            repo_map_ready: tokio::sync::Notify::new(),
            without_plan: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The worktree the session works in, if it is in one.
    pub(crate) fn worktree(&self) -> Option<seshat_tools_code::worktree::ActiveWorktree> {
        lock(&self.worktree).clone()
    }

    /// Keeps the worktree the session works in (`None`: it left it). A file that cannot be written is left: the turn goes on.
    pub(crate) fn set_worktree(&self, active: Option<&seshat_tools_code::worktree::ActiveWorktree>) {
        *lock(&self.worktree) = active.cloned();
        match active {
            Some(active) => {
                if let Ok(bytes) = serde_json::to_vec_pretty(active) {
                    let _ = write_atomic(&self.worktree_file, &bytes);
                }
            }
            None => {
                let _ = std::fs::remove_file(&self.worktree_file);
            }
        }
    }

    /// Marks whether a run without a plan step goes on in the session.
    pub(crate) fn set_without_plan(&self, on: bool) {
        self.without_plan.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// The plan a review compares a change with: the session's, unless the change being reviewed has none.
    pub(crate) fn review_plan(&self) -> Option<Plan> {
        if self.without_plan.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        self.plan.current()
    }

    /// Whether the repo map is made (with a map or without one).
    pub(crate) fn repo_map_made(&self) -> bool {
        self.repo_map.get().is_some()
    }

    /// Whether this call is the first to start making the repo map (later ones only wait for it).
    pub(crate) fn start_repo_map(&self) -> bool {
        !self.repo_map_started.swap(true, std::sync::atomic::Ordering::SeqCst)
    }

    /// What wakes when the repo map is set.
    pub(crate) fn repo_map_ready(&self) -> &tokio::sync::Notify {
        &self.repo_map_ready
    }

    /// The repo map kept for the prompt, when there is one.
    pub(crate) fn repo_map(&self) -> Option<String> {
        self.repo_map.get().cloned().flatten()
    }

    /// Keeps what making the repo map came to, and wakes who waits for it.
    pub(crate) fn set_repo_map(&self, map: Option<String>) {
        let _ = self.repo_map.set(map);
        self.repo_map_ready.notify_waiters();
    }

    /// The last run of the project's checks, when they ran.
    pub(crate) fn last_checks(&self) -> Option<crate::project::checks::ChecksRun> {
        lock(&self.checks).clone()
    }

    /// Keeps a run of the checks as the last one, on disk too.
    pub(crate) fn record_checks(&self, run: crate::project::checks::ChecksRun) -> seshat_core_types::Result<()> {
        let bytes = serde_json::to_vec_pretty(&run).map_err(|e| storage("the checks could not be encoded", e))?;
        *lock(&self.checks) = Some(run);
        write_atomic(&self.checks_file, &bytes)
    }

    /// What each call of the session changed, the oldest first.
    pub(crate) fn call_changes(&self) -> Vec<(String, crate::project::command_changes::CallChanges)> {
        lock(&self.changes).clone()
    }

    /// Keeps what the call `id` changed (nothing: an earlier call of the same id no longer says it did), on disk too;
    /// the oldest are dropped past the most kept.
    pub(crate) fn record_changes(
        &self,
        id: &str,
        by_call: Option<crate::project::command_changes::CallChanges>,
    ) -> seshat_core_types::Result<()> {
        let mut changes = lock(&self.changes);
        let held = changes.len();
        changes.retain(|(call, _)| call != id);
        if by_call.is_none() && changes.len() == held {
            return Ok(());
        }
        changes.extend(by_call.map(|changed| (id.to_owned(), changed)));
        let over = changes.len().saturating_sub(crate::project::command_changes::CALLS);
        changes.drain(..over);
        let bytes = serde_json::to_vec(&*changes).map_err(|e| storage("the changes could not be encoded", e))?;
        write_atomic(&self.changes_file, &bytes)
    }

    /// The session's verdicts, the first first.
    pub(crate) fn reviews(&self) -> Vec<crate::project::review::ReviewRecord> {
        lock(&self.reviews).clone()
    }

    /// Keeps a verdict after the others, on disk too.
    pub(crate) fn record_review(&self, record: crate::project::review::ReviewRecord) -> seshat_core_types::Result<()> {
        let mut reviews = lock(&self.reviews);
        reviews.push(record);
        let bytes = serde_json::to_vec_pretty(&*reviews).map_err(|e| storage("the reviews could not be encoded", e))?;
        write_atomic(&self.reviews_file, &bytes)
    }

    /// Writes the plan beside the task list, or removes the file when there is nothing to keep.
    pub(crate) fn save_plan(&self) -> seshat_core_types::Result<()> {
        let snapshot = self.plan.snapshot();
        if snapshot.is_empty() {
            let _ = std::fs::remove_file(&self.plan_file);
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(&snapshot).map_err(|e| storage("the plan could not be encoded", e))?;
        write_atomic(&self.plan_file, &bytes)
    }

    /// Writes the task list (or removes the file when the list is empty).
    pub(crate) fn save_tasks(&self) -> seshat_core_types::Result<()> {
        let tasks = self.tasks.snapshot();
        if tasks.is_empty() {
            let _ = std::fs::remove_file(&self.tasks_file);
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(&tasks).map_err(|e| storage("the task list could not be encoded", e))?;
        write_atomic(&self.tasks_file, &bytes)
    }

    /// The session of skills for `set`: the one already started while the set has not changed, else a new one. `None`
    /// when there is no skill.
    pub(crate) fn skill_session(&self, set: SkillSet) -> Option<SkillSession> {
        let mut slot = lock(&self.skills);
        if set.is_empty() {
            *slot = None;
            return None;
        }
        if let Some(current) = slot.as_ref()
            && current.skills() == &set
        {
            return Some(current.clone());
        }
        let session = SkillSession::new(Arc::new(set));
        *slot = Some(session.clone());
        Some(session)
    }

    /// The deferred tools found so far.
    pub(crate) fn loaded(&self) -> Vec<String> {
        lock(&self.loaded).clone()
    }

    pub(crate) fn set_loaded(&self, names: Vec<String>) {
        *lock(&self.loaded) = names;
    }

    /// The memories the conversation was given, in order.
    pub(crate) fn recalled(&self) -> Vec<seshat_agent_memory::MemoryId> {
        lock(&self.recalled).clone()
    }

    /// Keeps the memories of the latest block as the ones the conversation was given.
    pub(crate) fn set_recalled(&self, ids: Vec<seshat_agent_memory::MemoryId>) {
        *lock(&self.recalled) = ids;
    }

    /// An extraction will run after this turn: what the last one wrote is forgotten until it ends. Returns its number,
    /// which [`memory_finished`](Self::memory_finished) is given back.
    pub(crate) fn memory_started(&self) -> u64 {
        let mut written = lock(&self.memory_written);
        written.0 += 1;
        written.1.clear();
        self.memory_running.send_replace(true);
        written.0
    }

    /// The extraction `number` ended, having written `written`. One a later turn's extraction has replaced is ignored:
    /// what it wrote is not what the later turn asks about, and that one is still running (14.21c).
    pub(crate) fn memory_finished(&self, number: u64, written: Vec<seshat_agent_memory::MemoryId>) {
        let mut last = lock(&self.memory_written);
        if last.0 != number {
            return;
        }
        last.1 = written;
        self.memory_running.send_replace(false);
    }

    /// What the last extraction wrote, once it has ended or `wait` has passed (then what is known so far: nothing
    /// while one runs).
    pub(crate) async fn memory_written(&self, wait: std::time::Duration) -> Vec<seshat_agent_memory::MemoryId> {
        let mut running = self.memory_running.subscribe();
        let _ = tokio::time::timeout(wait, running.wait_for(|running| !*running)).await;
        lock(&self.memory_written).1.clone()
    }
}

/// The states of the sessions that have one.
#[derive(Default)]
pub(crate) struct States {
    map: Mutex<HashMap<String, Arc<SessionState>>>,
}

impl States {
    pub(crate) fn get(
        &self,
        tasks_dir: &std::path::Path,
        session: &SessionId,
        deny_read: &[PathBuf],
    ) -> seshat_core_types::Result<Arc<SessionState>> {
        let id = safe_component(session.as_str())?;
        let mut map = lock(&self.map);
        Ok(Arc::clone(map.entry(id.to_owned()).or_insert_with(|| {
            Arc::new(SessionState::open(
                tasks_dir.join(format!("{id}.json")),
                deny_read.to_vec(),
            ))
        })))
    }

    /// The state of a session that has one already.
    pub(crate) fn existing(&self, session: &SessionId) -> Option<Arc<SessionState>> {
        lock(&self.map).get(session.as_str()).cloned()
    }

    pub(crate) fn forget(&self, session: &SessionId) -> Option<Arc<SessionState>> {
        lock(&self.map).remove(session.as_str())
    }

    /// The folders any session is granted for writing now.
    pub(crate) fn writable(&self) -> Vec<PathBuf> {
        lock(&self.map)
            .values()
            .flat_map(|state| state.files.writable_folders())
            .collect()
    }
}

impl Host {
    pub(crate) fn state(&self, session: &SessionId) -> seshat_core_types::Result<Arc<SessionState>> {
        let mut deny = self.sandbox_settings().map(|s| s.deny_read).unwrap_or_default();
        // The files that hold the person's secrets are never the file tools' to read or write, with a sandbox or without:
        // not even a folder holding them can be granted.
        deny.extend(self.secret_files());
        self.states.get(&self.data_dir.join("tasks"), session, &deny)
    }

    /// Stops the sub-agent of `session` running under `id`: the id of the call that started it, or a background one's
    /// agent id. Whether one was running.
    #[must_use]
    pub fn cancel_subagent(&self, session: &SessionId, id: &str) -> bool {
        self.states
            .existing(session)
            .is_some_and(|state| state.children.cancel(id))
    }

    /// The folders a session works in: its project's, if it has one, then its own (created when it is not there yet).
    ///
    /// # Errors
    /// The id is not a plain id, or the session's folder cannot be created.
    pub async fn session_folders(&self, session: &SessionId) -> seshat_core_types::Result<Vec<PathBuf>> {
        let meta = self.sessions.meta(session).await?.unwrap_or_default();
        let mut folders = Vec::new();
        if let Some(id) = &meta.project
            && let Some(project) = self.projects.get(id)?
        {
            folders.push(project.path);
        }
        folders.push(self.workspace.session_dir(session)?);
        Ok(folders)
    }

    /// The task list of a session.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn tasks(&self, session: &SessionId) -> seshat_core_types::Result<Vec<Task>> {
        Ok(self.state(session)?.tasks.snapshot())
    }

    /// The plan of a session, if one was submitted.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn plan(&self, session: &SessionId) -> seshat_core_types::Result<Option<Plan>> {
        Ok(self.state(session)?.plan.current())
    }

    /// Whether a session is in plan mode (read only, whatever the permission mode).
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn is_planning(&self, session: &SessionId) -> seshat_core_types::Result<bool> {
        Ok(self.state(session)?.plan.is_planning())
    }

    /// Turns plan mode on or off for a session (the person's toggle; the model has its own tools for it).
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn set_plan_mode(&self, session: &SessionId, planning: bool) -> seshat_core_types::Result<()> {
        let state = self.state(session)?;
        if planning {
            state.plan.enter();
        } else {
            state.plan.exit();
        }
        state.save_plan()
    }

    /// The versions of a session's plan, the first first, each with how it was decided (14.20a).
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn plan_versions(&self, session: &SessionId) -> seshat_core_types::Result<Vec<Plan>> {
        Ok(self.state(session)?.plan.versions())
    }

    /// Approves the submitted plan; with `exit` plan mode ends, so the agent can carry it out. `None` when no plan was submitted.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn approve_plan(&self, session: &SessionId, exit: bool) -> seshat_core_types::Result<Option<Plan>> {
        let state = self.state(session)?;
        let plan = state.plan.approve(exit);
        state.save_plan()?;
        Ok(plan)
    }

    /// Replaces the content of the submitted plan with the person's edit (a new version, still waiting). `None` when no
    /// plan was submitted.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn edit_plan(&self, session: &SessionId, content: &str) -> seshat_core_types::Result<Option<Plan>> {
        let state = self.state(session)?;
        let plan = state.plan.revise(content);
        state.save_plan()?;
        Ok(plan)
    }

    /// Sends the submitted plan back for changes. `None` when no plan was submitted.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn request_plan_changes(&self, session: &SessionId) -> seshat_core_types::Result<Option<Plan>> {
        let state = self.state(session)?;
        let plan = state.plan.request_changes();
        state.save_plan()?;
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use seshat_agent_loop::session::SessionId;
    use seshat_agent_memory::MemoryId;

    use super::SessionState;
    use crate::host::Host;

    #[test]
    fn the_hosts_secret_files_stay_out_of_the_file_tools_reach_without_a_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path()).unwrap();
        for name in ["secrets.json", "chatgpt.json", "notes.txt"] {
            std::fs::write(dir.path().join(name), "{}").unwrap();
        }
        let state = host.state(&SessionId::new("s1")).unwrap();
        for held in [
            dir.path().join("secrets.json"),
            dir.path().join("chatgpt.json"),
            dir.path().to_path_buf(),
        ] {
            let refused = state.files.grant(&held, false, true).unwrap_err();
            assert!(refused.contains("kept out of reach"), "{refused}");
        }
        assert!(state.files.grant(&dir.path().join("notes.txt"), false, true).is_ok());
    }

    #[tokio::test]
    async fn an_extraction_a_later_turn_replaced_does_not_answer_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let state = SessionState::open(dir.path().join("tasks.json"), Vec::new());
        let first = state.memory_started();
        // A second turn begins before the first turn's extraction ends (14.21c).
        let second = state.memory_started();
        state.memory_finished(first, vec![MemoryId(1)]);
        assert!(
            state.memory_written(Duration::from_millis(50)).await.is_empty(),
            "the first extraction's memories are not the second turn's, which is still running"
        );
        state.memory_finished(second, vec![MemoryId(2)]);
        assert_eq!(state.memory_written(Duration::ZERO).await, [MemoryId(2)]);
    }
}
