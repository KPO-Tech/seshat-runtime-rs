//! The ledger of web searches: today's count for the quota and the last searches, in one small file.
//!
//! Every search of the model is recorded (found, from the cache, refused, failed); the quota counts the ones that asked
//! a provider, by day of UTC. The file holds at most [`KEPT`] searches and is written whole, atomically, after each:
//! a search takes seconds, a write of a few tens of kilobytes is nothing beside it.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use seshat_web_search::{SearchEnd, SearchOutcome};

use crate::util::{now, write_atomic};

/// The most searches the log keeps; the oldest goes first.
pub(crate) const KEPT: usize = 200;

const DAY: u64 = 24 * 60 * 60;

/// How a search ended, as the log keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SearchLogStatus {
    /// A provider answered with results.
    Found,
    /// The results came from the cache.
    Cached,
    /// The settings refused it (domains, the daily limit).
    Refused,
    /// No provider gave results.
    Failed,
}

/// One search of the model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SearchLogEntry {
    /// When, in seconds since the Unix epoch.
    pub at: u64,
    /// The query.
    pub query: String,
    /// The provider that answered, if one did.
    pub provider: Option<String>,
    /// How it ended.
    pub status: SearchLogStatus,
    /// How many results were shown.
    pub results: usize,
    /// How long the providers took, in milliseconds.
    pub duration_ms: u64,
    /// Why it was refused or failed.
    pub error: Option<String>,
    /// The domains it was kept to.
    pub allowed_domains: Vec<String>,
    /// The domains it left out.
    pub blocked_domains: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Ledger {
    /// The day (days since the epoch, UTC) `used` counts.
    day: u64,
    used: u32,
    log: VecDeque<SearchLogEntry>,
}

/// The ledger of a host, shared by its turns.
pub(crate) struct SearchLedger {
    path: PathBuf,
    clock: fn() -> u64,
    state: Mutex<Ledger>,
}

impl std::fmt::Debug for SearchLedger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchLedger")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl SearchLedger {
    /// The ledger kept in `path`, read when it is there (a file that cannot be read starts an empty one: it is a log,
    /// not something to refuse a search for).
    pub(crate) fn open(path: PathBuf) -> Self {
        Self::with_clock(path, now)
    }

    pub(crate) fn with_clock(path: PathBuf, clock: fn() -> u64) -> Self {
        let state = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            clock,
            state: Mutex::new(state),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Ledger> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The searches that asked a provider today (UTC).
    pub(crate) fn used_today(&self) -> u32 {
        let today = (self.clock)() / DAY;
        let state = self.lock();
        if state.day == today { state.used } else { 0 }
    }

    /// The last `limit` searches, the latest first.
    pub(crate) fn entries(&self, limit: usize) -> Vec<SearchLogEntry> {
        self.lock().log.iter().rev().take(limit).cloned().collect()
    }

    /// Records one search and saves the ledger. A ledger that cannot be written is not an error of the search.
    pub(crate) fn record(&self, outcome: &SearchOutcome) {
        let at = (self.clock)();
        let (status, provider, results, error) = match &outcome.end {
            SearchEnd::Found { provider, results } => (SearchLogStatus::Found, Some(provider.clone()), *results, None),
            SearchEnd::Cached { provider, results } => {
                (SearchLogStatus::Cached, Some(provider.clone()), *results, None)
            }
            SearchEnd::Refused(reason) => (SearchLogStatus::Refused, None, 0, Some(reason.clone())),
            SearchEnd::Failed(reason) => (SearchLogStatus::Failed, None, 0, Some(reason.clone())),
            // A kind of end this host does not know yet is kept as a failure, so it is not lost.
            _ => (SearchLogStatus::Failed, None, 0, None),
        };
        let entry = SearchLogEntry {
            at,
            query: outcome.query.query.clone(),
            provider,
            status,
            results,
            duration_ms: u64::try_from(outcome.duration.as_millis()).unwrap_or(u64::MAX),
            error,
            allowed_domains: outcome.query.allowed_domains.clone(),
            blocked_domains: outcome.query.blocked_domains.clone(),
        };
        let bytes = {
            let mut state = self.lock();
            let today = at / DAY;
            if state.day != today {
                state.day = today;
                state.used = 0;
            }
            if outcome.end.asked_a_provider() {
                state.used = state.used.saturating_add(1);
            }
            state.log.push_back(entry);
            while state.log.len() > KEPT {
                state.log.pop_front();
            }
            serde_json::to_vec(&*state)
        };
        if let Ok(bytes) = bytes {
            let _ = write_atomic(&self.path, &bytes);
        }
    }
}
