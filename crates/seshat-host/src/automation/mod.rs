//! Scheduled jobs (18.9): a task the agent runs by itself, once, every so often or on a cron schedule, with nobody there.
//!
//! A job is a prompt, a trigger and the limits of its runs. The jobs and their last runs are kept in `automation.json`.
//! [`Host::run_automation`] looks at the clock every few seconds and starts a turn, in a session of its own, for each job
//! that is due. A run has nobody to ask: it is read-only unless the person who made the job chose `auto`, it is told it is
//! unattended, and it is stopped at its maximum duration. A job missed while the app was closed runs once at the next start
//! (`missed: once`, the default) or is skipped, the next run being the next one of its schedule (`missed: skip`). A job may be
//! **for a role** (29.3c): its run is then a message from the host in the role's inbox and a wake-up in the team's queue, so
//! the role's own turn, its limits and its retries are the queue's, not a session of the job's own.

mod schedule;
mod tools;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use seshat_agent_loop::session::SessionId;
use seshat_model_api::CancellationToken;
use tokio::sync::Notify;

pub use schedule::Trigger;
use schedule::{MIN_INTERVAL, parse_interval, show_time};

use crate::host::Host;
use crate::models::providers::Selection;
use crate::turn::{PermissionMode, TurnEvent, TurnHandle, TurnRequest};
use crate::util::{new_id, now, write_atomic};

/// The names of the automation tools, for a host that defers them behind `tool_search`.
pub const AUTOMATION_TOOLS: &[&str] = &[
    "schedule_job",
    "list_jobs",
    "update_job",
    "pause_job",
    "resume_job",
    "run_job_now",
    "delete_job",
];

/// How often the scheduler looks at the clock.
const TICK: Duration = Duration::from_secs(10);
/// How many jobs run at once; the others wait for the next look.
const RUNNING: usize = 2;
/// How many runs of each job are kept.
const RUNS_KEPT: usize = 20;
/// The longest a run takes when the job does not say, in seconds.
const MAX_DURATION: u64 = 30 * 60;
/// How many jobs there can be.
const MAX_JOBS: usize = 100;
/// How late a run may be before it counts as missed, in seconds.
const MISSED_GRACE: u64 = 120;

/// Where a job stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobStatus {
    /// It runs when its time comes.
    Active,
    /// It does not run until it is resumed.
    Paused,
    /// It will not run again: a date that passed, or the last of its runs.
    Done,
}

/// What a run may do: nobody is there to approve a change, so the choice is made when the job is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JobMode {
    /// Reads, searches and answers; every call that changes something is refused.
    ReadOnly,
    /// Does what the task asks without asking all the time (the autonomous mode). With nobody to ask, a call that would be
    /// asked about (a merge, a forced push, a protected place) is refused, and the run says so.
    Auto,
}

impl From<JobMode> for PermissionMode {
    fn from(mode: JobMode) -> Self {
        match mode {
            JobMode::ReadOnly => Self::ReadOnly,
            // Never full access: with nobody to ask, what would be asked is refused and said.
            JobMode::Auto => Self::Autonomous,
        }
    }
}

/// What a job does with a run it missed because the app was closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Missed {
    /// It runs once at the next start, then follows its schedule. The default.
    #[default]
    Once,
    /// It does not run: the next run is the next one of its schedule.
    Skip,
}

/// The role a job wakes instead of running a session of its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobRole {
    /// Its team.
    pub team: String,
    /// The role.
    pub role: String,
}

/// A scheduled job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Job {
    /// Its id.
    pub id: String,
    /// A short name.
    pub name: String,
    /// What it is for.
    #[serde(default)]
    pub description: String,
    /// When it fires.
    pub trigger: Trigger,
    /// The prompt each run is given.
    pub task: String,
    /// The model to use, `provider:model`; the person's chosen model when absent.
    #[serde(default)]
    pub model: Option<String>,
    /// An agent preset to run as.
    #[serde(default)]
    pub agent: Option<String>,
    /// What a run may do.
    pub mode: JobMode,
    /// The longest a run takes, in seconds.
    pub max_duration: u64,
    /// The most runs before the job is done; none when absent.
    #[serde(default)]
    pub max_runs: Option<u32>,
    /// How many runs there were.
    #[serde(default)]
    pub run_count: u32,
    /// Where it stands.
    pub status: JobStatus,
    /// When it last started.
    #[serde(default)]
    pub last_run_at: Option<u64>,
    /// How its last run ended: `success` or `error`.
    #[serde(default)]
    pub last_status: Option<String>,
    /// The session of its last run, where the person reads what it did.
    #[serde(default)]
    pub last_session: Option<String>,
    /// When it runs next.
    #[serde(default)]
    pub next_run_at: Option<u64>,
    /// The person asked for a run now (a paused job runs too).
    #[serde(default)]
    pub run_requested: bool,
    /// The role it wakes, when it is for a role.
    #[serde(default)]
    pub role: Option<JobRole>,
    /// What it does with a run missed while the app was closed.
    #[serde(default)]
    pub missed: Missed,
    /// The conversation a job for a role hangs its role's session from (made at its first run).
    #[serde(default)]
    pub home: Option<String>,
    /// When it was made.
    pub created_at: u64,
    /// When it last changed.
    pub updated_at: u64,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunStatus {
    /// Going on.
    Running,
    /// Done.
    Success,
    /// Failed, or stopped.
    Error,
}

/// One run of a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct JobRun {
    /// Its id.
    pub id: String,
    /// The job.
    pub job_id: String,
    /// When it started.
    pub started_at: u64,
    /// When it ended.
    #[serde(default)]
    pub ended_at: Option<u64>,
    /// How it stands.
    pub status: RunStatus,
    /// Its session.
    #[serde(default)]
    pub session: Option<String>,
    /// Why it failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// What a new job is made of.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct NewJob {
    /// A short name.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// When it fires.
    pub trigger: Trigger,
    /// The prompt of each run.
    pub task: String,
    /// The model, `provider:model`.
    pub model: Option<String>,
    /// An agent preset.
    pub agent: Option<String>,
    /// What a run may do.
    pub mode: JobMode,
    /// The longest a run takes, in seconds.
    pub max_duration: Option<u64>,
    /// The most runs.
    pub max_runs: Option<u32>,
    /// The role it wakes.
    pub role: Option<JobRole>,
    /// What it does with a missed run.
    pub missed: Missed,
}

impl NewJob {
    /// A read-only job with the limits it is given by default.
    #[must_use]
    pub fn new(name: impl Into<String>, trigger: Trigger, task: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: String::new(),
            trigger,
            task: task.into(),
            model: None,
            agent: None,
            mode: JobMode::ReadOnly,
            max_duration: None,
            max_runs: None,
            role: None,
            missed: Missed::Once,
        }
    }

    /// What it does with a run missed while the app was closed.
    #[must_use]
    pub fn missing(mut self, missed: Missed) -> Self {
        self.missed = missed;
        self
    }
}

/// What changes in a job; an absent field stays.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct JobPatch {
    /// A new name.
    pub name: Option<String>,
    /// A new description.
    pub description: Option<String>,
    /// A new trigger.
    pub trigger: Option<Trigger>,
    /// A new prompt.
    pub task: Option<String>,
    /// A new model.
    pub model: Option<String>,
    /// A new agent preset.
    pub agent: Option<String>,
    /// A new mode.
    pub mode: Option<JobMode>,
    /// A new longest duration, in seconds.
    pub max_duration: Option<u64>,
    /// A new most runs.
    pub max_runs: Option<u32>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    jobs: Vec<Job>,
    #[serde(default)]
    runs: Vec<JobRun>,
}

struct Inner {
    file: PathBuf,
    saved: Mutex<Saved>,
    /// The jobs that are running now.
    running: Mutex<HashSet<String>>,
    wake: Notify,
}

/// The jobs of the host. Cloning gives another handle on the same jobs.
#[derive(Clone)]
pub struct Automation {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Automation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Automation").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Automation {
    /// The jobs kept in `file`. A run still marked as going on was cut by the end of the app, and is said so.
    #[must_use]
    pub fn open(file: PathBuf) -> Self {
        let mut saved: Saved = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let cut = now();
        for run in &mut saved.runs {
            if run.status == RunStatus::Running {
                run.status = RunStatus::Error;
                run.ended_at = Some(cut);
                run.error = Some("the app stopped during the run".to_owned());
            }
        }
        // A run missed while the app was closed is skipped by a job that says so; the others run once, at the next look.
        for job in &mut saved.jobs {
            let late = job.next_run_at.is_some_and(|next| next + MISSED_GRACE < cut);
            if job.status == JobStatus::Active
                && job.missed == Missed::Skip
                && late
                && !matches!(job.trigger, Trigger::Once { .. })
            {
                job.next_run_at = job.trigger.next_after(cut);
            }
        }
        Self {
            inner: Arc::new(Inner {
                file,
                saved: Mutex::new(saved),
                running: Mutex::new(HashSet::new()),
                wake: Notify::new(),
            }),
        }
    }

    fn save(&self, saved: &Saved) {
        // A job that could not be written is still in memory; the next change writes it again.
        if let Ok(bytes) = serde_json::to_vec_pretty(saved) {
            let _ = write_atomic(&self.inner.file, &bytes);
        }
    }

    /// Every job, oldest first.
    #[must_use]
    pub fn jobs(&self) -> Vec<Job> {
        lock(&self.inner.saved).jobs.clone()
    }

    /// One job.
    #[must_use]
    pub fn job(&self, id: &str) -> Option<Job> {
        lock(&self.inner.saved).jobs.iter().find(|job| job.id == id).cloned()
    }

    /// The last runs of a job, newest first.
    #[must_use]
    pub fn runs(&self, id: &str) -> Vec<JobRun> {
        lock(&self.inner.saved)
            .runs
            .iter()
            .rev()
            .filter(|run| run.job_id == id)
            .cloned()
            .collect()
    }

    /// Makes a job.
    ///
    /// # Errors
    ///
    /// The name or task is empty, a model is not written `provider:model`, there are too many jobs, or the trigger never fires.
    pub fn create(&self, new: NewJob) -> Result<Job, String> {
        let name = new.name.trim().to_owned();
        let task = new.task.trim().to_owned();
        if name.is_empty() || task.is_empty() {
            return Err("a job needs a name and a task".to_owned());
        }
        check_model(new.model.as_deref())?;
        let time = now();
        let next = new.trigger.next_after(time);
        if next.is_none() {
            return Err(format!(
                "the trigger ({}) never fires after now",
                new.trigger.describe()
            ));
        }
        let job = Job {
            id: new_id("job"),
            name,
            description: new.description.trim().to_owned(),
            trigger: new.trigger,
            task,
            model: new.model,
            agent: new.agent,
            mode: new.mode,
            max_duration: new.max_duration.unwrap_or(MAX_DURATION).clamp(MIN_INTERVAL, 24 * 3600),
            max_runs: new.max_runs.filter(|n| *n > 0),
            run_count: 0,
            status: JobStatus::Active,
            last_run_at: None,
            last_status: None,
            last_session: None,
            next_run_at: next,
            run_requested: false,
            role: new.role,
            missed: new.missed,
            home: None,
            created_at: time,
            updated_at: time,
        };
        let mut saved = lock(&self.inner.saved);
        if saved.jobs.len() >= MAX_JOBS {
            return Err(format!("there are already {MAX_JOBS} jobs: delete one first"));
        }
        saved.jobs.push(job.clone());
        self.save(&saved);
        drop(saved);
        self.inner.wake.notify_one();
        Ok(job)
    }

    /// Changes a job.
    ///
    /// # Errors
    ///
    /// The job does not exist, the change is not valid, or the new trigger never fires.
    pub fn update(&self, id: &str, patch: JobPatch) -> Result<Job, String> {
        check_model(patch.model.as_deref())?;
        let mut saved = lock(&self.inner.saved);
        let job = saved
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or_else(|| not_found(id))?;
        let time = now();
        if let Some(name) = patch.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()) {
            job.name = name;
        }
        if let Some(description) = patch.description {
            description.trim().clone_into(&mut job.description);
        }
        if let Some(task) = patch.task.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
            job.task = task;
        }
        if let Some(trigger) = patch.trigger {
            let next = trigger
                .next_after(time)
                .ok_or_else(|| format!("the trigger ({}) never fires after now", trigger.describe()))?;
            job.trigger = trigger;
            if job.status != JobStatus::Paused {
                job.next_run_at = Some(next);
                job.status = JobStatus::Active;
            }
        }
        if patch.model.is_some() {
            job.model = patch.model;
        }
        if patch.agent.is_some() {
            job.agent = patch.agent;
        }
        if let Some(mode) = patch.mode {
            job.mode = mode;
        }
        if let Some(seconds) = patch.max_duration {
            job.max_duration = seconds.clamp(MIN_INTERVAL, 24 * 3600);
        }
        if let Some(runs) = patch.max_runs {
            job.max_runs = (runs > 0).then_some(runs);
        }
        job.updated_at = time;
        let job = job.clone();
        self.save(&saved);
        drop(saved);
        self.inner.wake.notify_one();
        Ok(job)
    }

    /// Removes a job and its runs.
    ///
    /// # Errors
    ///
    /// The job does not exist.
    pub fn delete(&self, id: &str) -> Result<Job, String> {
        let mut saved = lock(&self.inner.saved);
        let at = saved
            .jobs
            .iter()
            .position(|job| job.id == id)
            .ok_or_else(|| not_found(id))?;
        let job = saved.jobs.remove(at);
        saved.runs.retain(|run| run.job_id != id);
        self.save(&saved);
        Ok(job)
    }

    /// Stops a job from running until it is resumed.
    ///
    /// # Errors
    ///
    /// The job does not exist, or it is done.
    pub fn pause(&self, id: &str) -> Result<Job, String> {
        self.change(id, |job, _| {
            if job.status == JobStatus::Done {
                return Err(format!("job `{}` is done: it will not run again", job.name));
            }
            job.status = JobStatus::Paused;
            job.next_run_at = None;
            Ok(())
        })
    }

    /// Lets a paused job run again, at the next time of its schedule.
    ///
    /// # Errors
    ///
    /// The job does not exist, is not paused, or its schedule never fires again.
    pub fn resume(&self, id: &str) -> Result<Job, String> {
        let job = self.change(id, |job, time| {
            if job.status != JobStatus::Paused {
                return Err(format!("job `{}` is not paused", job.name));
            }
            let next = job
                .trigger
                .next_after(time)
                .ok_or_else(|| format!("the schedule of `{}` has no next time: it is done", job.name))?;
            job.status = JobStatus::Active;
            job.next_run_at = Some(next);
            Ok(())
        })?;
        self.inner.wake.notify_one();
        Ok(job)
    }

    /// Asks for a run now, on top of the schedule.
    ///
    /// # Errors
    ///
    /// The job does not exist, or a run of it is going on.
    pub fn run_now(&self, id: &str) -> Result<Job, String> {
        if lock(&self.inner.running).contains(id) {
            return Err("a run of this job is going on".to_owned());
        }
        let job = self.change(id, |job, _| {
            job.run_requested = true;
            Ok(())
        })?;
        self.inner.wake.notify_one();
        Ok(job)
    }

    fn change(&self, id: &str, apply: impl FnOnce(&mut Job, u64) -> Result<(), String>) -> Result<Job, String> {
        let mut saved = lock(&self.inner.saved);
        let job = saved
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or_else(|| not_found(id))?;
        let time = now();
        apply(job, time)?;
        job.updated_at = time;
        let job = job.clone();
        self.save(&saved);
        Ok(job)
    }

    /// The jobs to start now, at most as many as there are places.
    fn due(&self, time: u64) -> Vec<Job> {
        let running = lock(&self.inner.running);
        let places = RUNNING.saturating_sub(running.len());
        lock(&self.inner.saved)
            .jobs
            .iter()
            .filter(|job| !running.contains(&job.id))
            .filter(|job| {
                job.run_requested
                    || (job.status == JobStatus::Active && job.next_run_at.is_some_and(|next| next <= time))
            })
            .take(places)
            .cloned()
            .collect()
    }

    /// Notes that a run of the job started.
    fn begin(&self, job: &Job, time: u64) -> JobRun {
        lock(&self.inner.running).insert(job.id.clone());
        let run = JobRun {
            id: new_id("run"),
            job_id: job.id.clone(),
            started_at: time,
            ended_at: None,
            status: RunStatus::Running,
            session: None,
            error: None,
        };
        let mut saved = lock(&self.inner.saved);
        if let Some(stored) = saved.jobs.iter_mut().find(|j| j.id == job.id) {
            stored.run_requested = false;
            stored.last_run_at = Some(time);
            stored.run_count += 1;
            stored.last_status = None;
            // A run that fails or hangs does not make the schedule run again at once.
            stored.next_run_at = match stored.status {
                JobStatus::Active => stored.trigger.next_after(time),
                _ => None,
            };
        }
        saved.runs.push(run.clone());
        self.save(&saved);
        run
    }

    /// Remembers the conversation a job for a role works under.
    pub(crate) fn set_home(&self, id: &str, home: &str) {
        let mut saved = lock(&self.inner.saved);
        if let Some(job) = saved.jobs.iter_mut().find(|job| job.id == id) {
            job.home = Some(home.to_owned());
        }
        self.save(&saved);
    }

    fn started_session(&self, run: &str, session: &SessionId) {
        let mut saved = lock(&self.inner.saved);
        if let Some(stored) = saved.runs.iter_mut().find(|r| r.id == run) {
            stored.session = Some(session.as_str().to_owned());
        }
        let job = saved.runs.iter().find(|r| r.id == run).map(|r| r.job_id.clone());
        if let Some(stored) = saved.jobs.iter_mut().find(|j| Some(&j.id) == job.as_ref()) {
            stored.last_session = Some(session.as_str().to_owned());
        }
        self.save(&saved);
    }

    /// Notes how a run ended, and makes the job done when it has no further time or no further runs.
    fn end(&self, run_id: &str, error: Option<&str>) {
        let time = now();
        let mut saved = lock(&self.inner.saved);
        let job_id = saved.runs.iter().find(|r| r.id == run_id).map(|r| r.job_id.clone());
        if let Some(run) = saved.runs.iter_mut().find(|r| r.id == run_id) {
            run.ended_at = Some(time);
            run.status = if error.is_some() {
                RunStatus::Error
            } else {
                RunStatus::Success
            };
            run.error = error.map(str::to_owned);
        }
        if let Some(job) = saved.jobs.iter_mut().find(|j| Some(&j.id) == job_id.as_ref()) {
            job.last_status = Some(if error.is_some() { "error" } else { "success" }.to_owned());
            let spent = job.max_runs.is_some_and(|max| job.run_count >= max);
            if job.status == JobStatus::Active && (spent || job.next_run_at.is_none()) {
                job.status = JobStatus::Done;
                job.next_run_at = None;
            }
        }
        // Only the last runs of each job are kept.
        if let Some(id) = job_id {
            let mut seen = 0;
            let mut keep = Vec::with_capacity(saved.runs.len());
            for run in saved.runs.drain(..).rev() {
                if run.job_id == id {
                    seen += 1;
                    if seen > RUNS_KEPT {
                        continue;
                    }
                }
                keep.push(run);
            }
            keep.reverse();
            saved.runs = keep;
            lock(&self.inner.running).remove(&id);
        }
        self.save(&saved);
    }
}

fn not_found(id: &str) -> String {
    format!("job `{id}` does not exist (list_jobs shows the ids)")
}

fn check_model(model: Option<&str>) -> Result<(), String> {
    match model {
        Some(text) if text.split_once(':').is_none_or(|(p, m)| p.is_empty() || m.is_empty()) => Err(format!(
            "the model `{text}` is not written provider:model (for example zai:glm-4.6)"
        )),
        _ => Ok(()),
    }
}

/// What a run is told beside its system prompt.
fn run_instructions(job: &Job) -> String {
    format!(
        "This is a scheduled run of the job \"{}\", started by the clock: nobody is here to answer. Do not ask the person \
         questions: decide, do the task, and end with a short report of what you did and found. {}",
        job.name,
        match job.mode {
            JobMode::ReadOnly => "You can read and search but not change anything: say what you would change instead.",
            JobMode::Auto => "You may change files and run commands the task needs.",
        }
    )
}

impl Host {
    /// The scheduled jobs.
    #[must_use]
    pub fn automation(&self) -> &Automation {
        &self.automation
    }

    /// Runs the scheduler until `stop` is cancelled: every few seconds, or when a job changes, each job that is due starts a
    /// turn in a session of its own.
    pub async fn run_automation(self: Arc<Self>, stop: CancellationToken) {
        let jobs = self.automation.clone();
        while !stop.is_cancelled() {
            for job in jobs.due(now()) {
                let run = jobs.begin(&job, now());
                let host = Arc::clone(&self);
                tokio::spawn(async move { host.execute_job(job, run).await });
            }
            let _ = tokio::time::timeout(TICK, jobs.inner.wake.notified()).await;
        }
    }

    async fn execute_job(self: Arc<Self>, job: Job, run: JobRun) {
        let error = if job.role.is_some() {
            // A job for a role hands its task to the role's inbox and queue; the queue runs the turn.
            self.wake_role_for_job(&job).await.err()
        } else {
            self.run_job_turn(&job, &run).await.err()
        };
        self.automation.end(&run.id, error.as_deref());
    }

    async fn run_job_turn(&self, job: &Job, run: &JobRun) -> Result<(), String> {
        let mut request = TurnRequest::new(job.task.clone())
            .with_mode(job.mode.into())
            .with_instructions(run_instructions(job));
        if let Some((provider, model)) = job.model.as_deref().and_then(|m| m.split_once(':')) {
            request = request.with_selection(Selection::new(provider, model));
        }
        if let Some(agent) = &job.agent {
            request = request.with_agent(agent.clone());
        }
        let handle = self.start_turn(request).await.map_err(|e| e.message().to_owned())?;
        self.automation.started_session(&run.id, &handle.session);
        self.follow_unattended(handle, job.max_duration).await
    }

    /// Follows a turn nobody watches to its end, at most `seconds`. A question it asks is answered as unanswered at
    /// once: left waiting, it held the run until its time limit.
    pub(crate) async fn follow_unattended(&self, mut handle: TurnHandle, seconds: u64) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        let mut failure = None;
        loop {
            match tokio::time::timeout_at(deadline, handle.events.recv()).await {
                Ok(Some(TurnEvent::Finished { error, .. })) => failure = error,
                Ok(Some(TurnEvent::QuestionAsked { request_id, .. })) => {
                    self.answer(&request_id, seshat_core_human::Answer::Cancelled);
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    self.interrupt(&handle.session);
                    return Err(format!("stopped: the run took longer than {seconds} s"));
                }
            }
        }
        failure.map_or(Ok(()), |error| Err(format!("the turn failed: {error}")))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use seshat_model_api::{ScriptedModel, Turn};

    use crate::host::Host;
    use crate::turn::{PermissionMode, TurnRequest};

    #[test]
    fn a_job_that_skips_a_missed_run_waits_for_its_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("automation.json");
        let jobs = super::Automation::open(file.clone());
        let every = super::Trigger::Every { seconds: 3600 };
        let once = jobs.create(super::NewJob::new("keeps", every.clone(), "x")).unwrap();
        let skip = jobs
            .create(super::NewJob::new("skips", every, "x").missing(super::Missed::Skip))
            .unwrap();
        // The app was closed for a day: both runs are late.
        let mut saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let late = crate::util::now() - 86_400;
        for job in saved["jobs"].as_array_mut().unwrap() {
            job["next_run_at"] = late.into();
        }
        std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
        let reopened = super::Automation::open(file);
        let at = |id: &str| reopened.job(id).unwrap().next_run_at.unwrap();
        assert_eq!(
            at(&once.id),
            late,
            "the default makes the run up once, at the next look"
        );
        assert!(
            at(&skip.id) > crate::util::now(),
            "a skipping job goes on to its next time"
        );
    }

    #[tokio::test]
    async fn a_question_nobody_can_answer_does_not_hold_an_unattended_turn() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path().join("data")).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let file = outside.join("report.txt");
        let model = Arc::new(ScriptedModel::new(vec![
            Turn::tool_call("c1", "write_file", json!({"path": file, "content": "x"})),
            Turn::text("done"),
        ]));
        let request = TurnRequest::new("write it")
            .with_mode(PermissionMode::Autonomous)
            .with_model(model);
        let handle = host.start_turn(request).await.unwrap();
        // Far less than the limit: the card of the write is answered at once.
        let ended = tokio::time::timeout(std::time::Duration::from_secs(30), host.follow_unattended(handle, 600)).await;
        assert_eq!(ended.expect("the run waits for a person"), Ok(()));
        assert!(!file.exists());
    }
}
