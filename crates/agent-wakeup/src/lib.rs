//! The wake-up queue of the teams (phase 29, step 29.3c): what turns a message into a turn of the role it is for.
//!
//! A *wake-up* says "this role of this team has something to do". The queue holds them on disk and gives these guarantees,
//! which the host relies on:
//!
//! - **One wake-up per role.** A second one for a role that is already waiting is the same one (a flood of messages is one
//!   turn, not a hundred); one that arrives while the role's turn is running is remembered and runs after it. A role never
//!   has two turns at once.
//! - **A cap with fairness.** At most `max_running` turns run at once, and the next ones are taken team by team in rotation,
//!   so one busy team does not keep the others waiting. At most `max_waiting` wait; more are refused.
//! - **Recovery.** A wake-up that was running when the host stopped goes back to waiting when the queue is opened, and that
//!   counts as an attempt, so one that brings the host down every time gives up.
//! - **Bounded retries.** A failed wake-up waits longer each time and, after `max_attempts`, is given back to the caller to
//!   report, never retried again.
//!
//! The queue knows nothing of models or sessions: it names the role, the session the work started from and why.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// The settings of a queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// The turns that may run at once.
    pub max_running: usize,
    /// The wake-ups that may wait.
    pub max_waiting: usize,
    /// How many times a wake-up is tried before it is given up.
    pub max_attempts: u32,
    /// Seconds a failed wake-up waits before its next try, times the attempts so far.
    pub backoff_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_running: 2,
            max_waiting: 200,
            max_attempts: 3,
            backoff_secs: 30,
        }
    }
}

/// Where a wake-up is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for a place to run.
    Waiting,
    /// Its turn is running.
    Running,
}

/// A wake-up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wake {
    /// Its number.
    pub id: u64,
    /// The team of the role.
    pub team: String,
    /// The role to wake.
    pub role: String,
    /// The session the work started from, which the host links the role's session to.
    pub origin: String,
    /// Why, for the person who reads the queue.
    pub reason: String,
    /// Where it is.
    pub state: State,
    /// How many tries it has had.
    pub attempts: u32,
    /// Not before this time, in seconds since the Unix epoch.
    pub not_before: u64,
    /// Something arrived while it ran: it runs again after.
    pub again: bool,
    /// The last failure, when it failed.
    pub last_error: Option<String>,
}

/// Why the queue refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum QueueError {
    /// Too many wake-ups wait.
    #[error("{max} wake-ups already wait; this one is refused")]
    Full {
        /// The cap.
        max: usize,
    },
    /// The queue's file failed.
    #[error("the wake-up queue's file failed: {0}")]
    Io(String),
}

/// What became of a wake-up that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// It will be tried again, not before this time.
    Retry {
        /// When, in seconds since the Unix epoch.
        at: u64,
    },
    /// It was tried the most times it may be and is gone from the queue: tell whoever leads the role.
    GaveUp(Wake),
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    next: u64,
    wakes: Vec<Wake>,
}

#[derive(Debug, Default)]
struct Inner {
    saved: Saved,
    /// The teams in the order they will be served next.
    rotation: VecDeque<String>,
}

/// The queue of a host.
#[derive(Debug)]
pub struct Wakeups {
    path: PathBuf,
    config: Config,
    inner: Mutex<Inner>,
}

impl Wakeups {
    /// Opens the queue kept in `path` (made when it is first saved). What was running when the host stopped goes back to
    /// waiting, one attempt used.
    ///
    /// # Errors
    /// The file exists and cannot be read as a queue.
    pub fn open(path: impl Into<PathBuf>, config: Config) -> Result<Self, QueueError> {
        let path = path.into();
        let mut saved = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<Saved>(&text).map_err(|error| QueueError::Io(error.to_string()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(error) => return Err(QueueError::Io(error.to_string())),
        };
        let mut recovered = false;
        for wake in &mut saved.wakes {
            if wake.state == State::Running {
                wake.state = State::Waiting;
                wake.attempts += 1;
                wake.last_error = Some("it was running when the host stopped".to_owned());
                recovered = true;
            }
        }
        // A wake-up that cannot be tried again after being cut off is dropped by the first claim's look at attempts.
        let queue = Self {
            path,
            config,
            inner: Mutex::new(Inner {
                saved,
                rotation: VecDeque::new(),
            }),
        };
        if recovered {
            queue.save(&queue.lock())?;
        }
        Ok(queue)
    }

    /// Opens the queue, or, when its file cannot be read as one, keeps that file beside it as `.broken` and starts empty: the
    /// messages the wake-ups were for wait in the mailbox, so nothing is lost but the order of waking.
    #[must_use]
    pub fn open_or_reset(path: impl Into<PathBuf>, config: Config) -> Self {
        let path = path.into();
        Self::open(path.clone(), config).unwrap_or_else(|_| {
            let _ = fs::rename(&path, path.with_extension("broken"));
            Self {
                path,
                config,
                inner: Mutex::new(Inner::default()),
            }
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, inner: &Inner) -> Result<(), QueueError> {
        let text = serde_json::to_string(&inner.saved).map_err(|error| QueueError::Io(error.to_string()))?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| QueueError::Io(error.to_string()))?;
        }
        let temporary = self.path.with_extension("tmp");
        fs::write(&temporary, text).map_err(|error| QueueError::Io(error.to_string()))?;
        fs::rename(&temporary, &self.path).map_err(|error| QueueError::Io(error.to_string()))
    }

    /// Asks for the role to be woken. A wake-up already waiting for the role is that one; one running for it is remembered
    /// to run again after. Returns the wake-up's number.
    ///
    /// # Errors
    /// Too many wait, or the file fails.
    pub fn enqueue(&self, team: &str, role: &str, origin: &str, reason: &str, now: u64) -> Result<u64, QueueError> {
        let mut inner = self.lock();
        if let Some(existing) = inner
            .saved
            .wakes
            .iter_mut()
            .find(|wake| wake.team == team && wake.role == role)
        {
            if existing.state == State::Running {
                existing.again = true;
            }
            let id = existing.id;
            self.save(&inner)?;
            return Ok(id);
        }
        let waiting = inner.saved.wakes.iter().filter(|w| w.state == State::Waiting).count();
        if waiting >= self.config.max_waiting {
            return Err(QueueError::Full {
                max: self.config.max_waiting,
            });
        }
        inner.saved.next += 1;
        let id = inner.saved.next;
        inner.saved.wakes.push(Wake {
            id,
            team: team.to_owned(),
            role: role.to_owned(),
            origin: origin.to_owned(),
            reason: reason.to_owned(),
            state: State::Waiting,
            attempts: 0,
            not_before: now,
            again: false,
            last_error: None,
        });
        self.save(&inner)?;
        Ok(id)
    }

    /// Takes the wake-ups that may run now, up to the cap, marking them running: those whose time has come, one per role, the
    /// teams in turn and each team's oldest first. A wake-up that has already used its tries is dropped and returned in the
    /// second list for the caller to report.
    ///
    /// # Errors
    /// The file fails.
    pub fn claim(&self, now: u64) -> Result<(Vec<Wake>, Vec<Wake>), QueueError> {
        let mut inner = self.lock();
        let mut spent = Vec::new();
        let max = self.config.max_attempts;
        inner.saved.wakes.retain(|wake| {
            let gone = wake.state == State::Waiting && wake.attempts >= max;
            if gone {
                spent.push(wake.clone());
            }
            !gone
        });
        let running = inner.saved.wakes.iter().filter(|w| w.state == State::Running).count();
        let mut slots = self.config.max_running.saturating_sub(running);
        let mut chosen: Vec<u64> = Vec::new();
        if slots > 0 {
            let mut by_team: HashMap<&str, VecDeque<u64>> = HashMap::new();
            let mut teams: Vec<&str> = Vec::new();
            for wake in inner
                .saved
                .wakes
                .iter()
                .filter(|w| w.state == State::Waiting && w.not_before <= now)
            {
                if !by_team.contains_key(wake.team.as_str()) {
                    teams.push(wake.team.as_str());
                }
                by_team.entry(wake.team.as_str()).or_default().push_back(wake.id);
            }
            // The teams served longest ago go first.
            let rank = |team: &str| inner.rotation.iter().position(|t| t == team).unwrap_or(usize::MAX);
            teams.sort_by_key(|team| rank(team));
            while slots > 0 && !by_team.values().all(VecDeque::is_empty) {
                for team in &teams {
                    if slots == 0 {
                        break;
                    }
                    if let Some(id) = by_team.get_mut(team).and_then(VecDeque::pop_front) {
                        chosen.push(id);
                        slots -= 1;
                    }
                }
            }
        }
        let served: HashSet<String> = inner
            .saved
            .wakes
            .iter()
            .filter(|w| chosen.contains(&w.id))
            .map(|w| w.team.clone())
            .collect();
        for team in &served {
            inner.rotation.retain(|t| t != team);
            inner.rotation.push_back(team.clone());
        }
        let mut claimed = Vec::new();
        for wake in &mut inner.saved.wakes {
            if chosen.contains(&wake.id) {
                wake.state = State::Running;
                claimed.push(wake.clone());
            }
        }
        if !claimed.is_empty() || !spent.is_empty() {
            self.save(&inner)?;
        }
        Ok((claimed, spent))
    }

    /// The turn of a running wake-up ended well: it leaves the queue, or waits again when something arrived while it ran.
    ///
    /// # Errors
    /// The file fails.
    pub fn done(&self, id: u64, now: u64) -> Result<(), QueueError> {
        let mut inner = self.lock();
        if let Some(position) = inner.saved.wakes.iter().position(|w| w.id == id) {
            if inner.saved.wakes[position].again {
                let wake = &mut inner.saved.wakes[position];
                wake.state = State::Waiting;
                wake.again = false;
                wake.attempts = 0;
                wake.last_error = None;
                wake.not_before = now;
            } else {
                inner.saved.wakes.remove(position);
            }
            self.save(&inner)?;
        }
        Ok(())
    }

    /// The turn of a running wake-up failed: it waits longer for another try, or gives up after its last.
    ///
    /// # Errors
    /// The file fails.
    pub fn failed(&self, id: u64, error: &str, now: u64) -> Result<Option<Failed>, QueueError> {
        let mut inner = self.lock();
        let Some(position) = inner.saved.wakes.iter().position(|w| w.id == id) else {
            return Ok(None);
        };
        let wake = &mut inner.saved.wakes[position];
        wake.attempts += 1;
        wake.last_error = Some(error.to_owned());
        let outcome = if wake.attempts >= self.config.max_attempts {
            Failed::GaveUp(inner.saved.wakes.remove(position))
        } else {
            wake.state = State::Waiting;
            wake.not_before = now + self.config.backoff_secs * u64::from(wake.attempts);
            Failed::Retry { at: wake.not_before }
        };
        self.save(&inner)?;
        Ok(Some(outcome))
    }

    /// Every wake-up, in the order they were asked for: what the person reads.
    #[must_use]
    pub fn list(&self) -> Vec<Wake> {
        self.lock().saved.wakes.clone()
    }
}
