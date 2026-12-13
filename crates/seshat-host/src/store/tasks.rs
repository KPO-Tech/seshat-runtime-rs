//! Long jobs (14.10d1): work the person started that goes on in the background, says how far it is, can be cancelled,
//! and is remembered across a restart. Nothing starts by itself: a task exists because someone asked for it.
//!
//! As in `SeshatOS`: a job of the same kind and subject that is still active is returned instead of a second one, at
//! most [`RUNNING`] run at once and the others wait, and the tasks are kept in a file, so one still active when the
//! app stopped is shown [`TaskStatus::Interrupted`], never resumed.

use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use seshat_model_api::CancellationToken;

use crate::util::write_atomic;

/// How many tasks run at once; the others wait their turn.
pub const RUNNING: usize = 2;
/// How many finished tasks are kept.
const KEPT: usize = 50;
/// How long a finished task is kept, in seconds (a week).
const KEPT_FOR: u64 = 7 * 24 * 3600;
/// How many lines of its log a task keeps (the last ones), and how long a line may be.
const LOG_LINES: usize = 200;
const LINE_CHARS: usize = 500;

/// Where a task stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TaskStatus {
    /// Waiting for a place.
    Queued,
    /// Running.
    Running,
    /// Done.
    Succeeded,
    /// Ended with an error.
    Failed,
    /// Stopped by the person.
    Cancelled,
    /// Still active when the app stopped.
    Interrupted,
}

impl TaskStatus {
    /// Whether the task is waiting or running.
    #[must_use]
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

/// What the interface shows of a task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TaskInfo {
    /// Its id.
    pub id: String,
    /// What kind of job it is (`skill.clone`, `skill.environment`).
    pub kind: String,
    /// What it works on (a repository's name): with the kind, at most one active task.
    pub subject: String,
    /// What the person reads.
    pub title: String,
    /// Where it stands.
    pub status: TaskStatus,
    /// The part of the job running now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Its place among the parts (from 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_index: Option<u32>,
    /// How many parts the job has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_count: Option<u32>,
    /// What it is doing now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Why it did not succeed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The last lines the job printed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
    /// When it was started, in seconds since 1970.
    pub started_at: u64,
    /// When it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
}

/// A job: it ends with `Ok`, or with the reason it failed, and stops when the reporter's token is cancelled.
pub type TaskJob = Box<dyn FnOnce(TaskReporter) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send>;

/// How a job says where it is.
#[derive(Clone)]
pub struct TaskReporter {
    tasks: Tasks,
    id: String,
    cancel: CancellationToken,
}

impl TaskReporter {
    /// The part of the job that starts (`index` from 1, of `count`).
    pub fn step(&self, index: u32, count: u32, name: &str) {
        self.tasks.update(&self.id, true, |task| {
            task.step = Some(name.to_owned());
            task.step_index = Some(index);
            task.step_count = Some(count);
            task.detail = None;
        });
    }

    /// What the job is doing now; it replaces the previous one.
    pub fn detail(&self, text: &str) {
        self.tasks.update(&self.id, false, |task| task.detail = Some(cut(text)));
    }

    /// A line the job printed (the last 200 are kept).
    pub fn log(&self, line: &str) {
        let line = cut(line.trim_end());
        if line.is_empty() {
            return;
        }
        self.tasks.update(&self.id, false, |task| {
            task.log.push(line);
            if task.log.len() > LOG_LINES {
                task.log.remove(0);
            }
        });
    }

    /// Cancelled when the person stops the task: the job ends as soon as it can.
    #[must_use]
    pub fn cancelled(&self) -> &CancellationToken {
        &self.cancel
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(LINE_CHARS) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// An id no other task has: the time and a counter, readable in a file.
fn new_id(counter: u64) -> String {
    format!("task-{:x}-{counter:x}", now())
}

struct Item {
    info: TaskInfo,
    cancel: CancellationToken,
    /// The job, until it starts.
    job: Option<TaskJob>,
}

#[derive(Default)]
struct Inner {
    /// The most recent first.
    items: VecDeque<Item>,
    counter: u64,
}

/// The tasks of a host.
#[derive(Clone)]
pub struct Tasks {
    inner: Arc<Mutex<Inner>>,
    /// Where they are kept; none in memory only.
    file: Option<Arc<PathBuf>>,
}

impl std::fmt::Debug for Tasks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tasks")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl Tasks {
    /// The tasks kept in `file` by an earlier run (those still active then are now interrupted), or none.
    #[must_use]
    pub fn open(file: PathBuf) -> Self {
        let mut items: Vec<TaskInfo> = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let at = now();
        for task in &mut items {
            if task.status.is_active() {
                task.status = TaskStatus::Interrupted;
                task.error = Some("the app stopped before the task ended".to_owned());
                task.ended_at = Some(at);
            }
        }
        let tasks = Self {
            inner: Arc::new(Mutex::new(Inner {
                items: items
                    .into_iter()
                    .map(|info| Item {
                        info,
                        cancel: CancellationToken::new(),
                        job: None,
                    })
                    .collect(),
                counter: 0,
            })),
            file: Some(Arc::new(file)),
        };
        tasks.save(&mut tasks.lock());
        tasks
    }

    /// Tasks kept in memory only.
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            inner: Arc::default(),
            file: None,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Each change is whole under the lock: a poisoned lock holds consistent data.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts `job` in the background (it waits while [`RUNNING`] others run), or returns the task of the same kind
    /// and subject that is still active, with `false`. Needs a Tokio runtime.
    #[must_use = "the task, or the one already active, and whether it started"]
    pub fn start(&self, kind: &str, subject: &str, title: &str, job: TaskJob) -> (TaskInfo, bool) {
        let mut inner = self.lock();
        if let Some(active) = inner
            .items
            .iter()
            .find(|item| item.info.status.is_active() && item.info.kind == kind && item.info.subject == subject)
        {
            return (active.info.clone(), false);
        }
        inner.counter += 1;
        let info = TaskInfo {
            id: new_id(inner.counter),
            kind: kind.to_owned(),
            subject: subject.to_owned(),
            title: title.to_owned(),
            status: TaskStatus::Queued,
            step: None,
            step_index: None,
            step_count: None,
            detail: None,
            error: None,
            log: Vec::new(),
            started_at: now(),
            ended_at: None,
        };
        inner.items.push_front(Item {
            info,
            cancel: CancellationToken::new(),
            job: Some(job),
        });
        self.dispatch(&mut inner);
        let started = inner.items[0].info.clone();
        self.save(&mut inner);
        (started, true)
    }

    /// Starts the waiting tasks, oldest first, while there is a place.
    fn dispatch(&self, inner: &mut Inner) {
        loop {
            let running = inner
                .items
                .iter()
                .filter(|item| item.info.status == TaskStatus::Running)
                .count();
            if running >= RUNNING {
                return;
            }
            let Some(item) = inner
                .items
                .iter_mut()
                .rev()
                .find(|item| item.info.status == TaskStatus::Queued)
            else {
                return;
            };
            let Some(job) = item.job.take() else {
                return;
            };
            item.info.status = TaskStatus::Running;
            let reporter = TaskReporter {
                tasks: self.clone(),
                id: item.info.id.clone(),
                cancel: item.cancel.clone(),
            };
            let tasks = self.clone();
            tokio::spawn(async move {
                let id = reporter.id.clone();
                let cancel = reporter.cancel.clone();
                let ended = job(reporter).await;
                tasks.finish(&id, &cancel, ended);
            });
        }
    }

    fn finish(&self, id: &str, cancel: &CancellationToken, ended: Result<(), String>) {
        let mut inner = self.lock();
        if let Some(item) = inner.items.iter_mut().find(|item| item.info.id == id) {
            item.info.ended_at = Some(now());
            item.info.detail = None;
            match ended {
                _ if cancel.is_cancelled() => item.info.status = TaskStatus::Cancelled,
                Ok(()) => item.info.status = TaskStatus::Succeeded,
                Err(error) => {
                    item.info.status = TaskStatus::Failed;
                    item.info.error = Some(cut(&error));
                }
            }
        }
        self.dispatch(&mut inner);
        self.save(&mut inner);
    }

    fn update(&self, id: &str, persist: bool, change: impl FnOnce(&mut TaskInfo)) {
        let mut inner = self.lock();
        if let Some(item) = inner.items.iter_mut().find(|item| item.info.id == id) {
            change(&mut item.info);
        }
        if persist {
            self.save(&mut inner);
        }
    }

    /// Forgets the oldest finished tasks, and those kept for too long, then writes the rest down. A file that cannot
    /// be written leaves the tasks in memory: they still work.
    fn save(&self, inner: &mut Inner) {
        let at = now();
        let mut finished = 0;
        inner.items.retain(|item| {
            if item.info.status.is_active() {
                return true;
            }
            finished += 1;
            finished <= KEPT
                && item
                    .info
                    .ended_at
                    .is_none_or(|ended| at.saturating_sub(ended) <= KEPT_FOR)
        });
        if let Some(file) = &self.file {
            let list: Vec<&TaskInfo> = inner.items.iter().map(|item| &item.info).collect();
            if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
                let _ = write_atomic(file, &bytes);
            }
        }
    }

    /// Every task, the most recent first.
    #[must_use]
    pub fn list(&self) -> Vec<TaskInfo> {
        self.lock().items.iter().map(|item| item.info.clone()).collect()
    }

    /// One task.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<TaskInfo> {
        self.lock()
            .items
            .iter()
            .find(|item| item.info.id == id)
            .map(|item| item.info.clone())
    }

    /// Stops a task that is waiting or running: one that waits is over at once, one that runs once its job has
    /// returned (its token is cancelled). `None` when there is no such task.
    #[must_use]
    pub fn cancel(&self, id: &str) -> Option<TaskInfo> {
        let mut inner = self.lock();
        let item = inner.items.iter_mut().find(|item| item.info.id == id)?;
        item.cancel.cancel();
        if item.info.status == TaskStatus::Queued {
            item.job = None;
            item.info.status = TaskStatus::Cancelled;
            item.info.ended_at = Some(now());
        }
        let info = item.info.clone();
        self.save(&mut inner);
        Some(info)
    }

    /// Forgets a task that is over; `false` for one still active or that does not exist.
    #[must_use]
    pub fn forget(&self, id: &str) -> bool {
        let mut inner = self.lock();
        let before = inner.items.len();
        inner
            .items
            .retain(|item| item.info.id != id || item.info.status.is_active());
        let forgotten = inner.items.len() < before;
        if forgotten {
            self.save(&mut inner);
        }
        forgotten
    }
}
