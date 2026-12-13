//! What a command changed in the session's folder (25.4): the folder is compared with its last commit before and after
//! a call that runs a shell or a sub-agent, and the files that differ between the two, by their list and by their size
//! and time, are the call's. Kept with the session, so that the page says it after a restart.
//!
//! Only a folder in a repository is watched, and not one with more changed files than are listed: nothing can be said
//! of a call there, so it is not read again while the app runs (25.6). A command left running in the background changes
//! files after its call was answered: those are in no call's list.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use seshat_agent_loop::hooks::{AfterTool, BeforeTool, Hook, HookCall, HookFuture};
use seshat_agent_loop::session::SessionId;
use seshat_agent_tools::ToolOutput;
use seshat_model_api::CancellationToken;

use crate::Host;
use crate::project::changes::{ChangeKind, FolderChanges, PathChange, RepositoryState, changes_of};
use crate::turn::state::SessionState;

/// The calls watched: the shells, a command run outside the sandbox, and a sub-agent waited for.
const WATCHED: [&str; 4] = [
    "bash",
    "powershell",
    crate::permissions::outside::RUN_OUTSIDE_SANDBOX,
    "agent",
];
/// The most files said of one call.
const FILES: usize = 200;
/// The most calls whose changes a session keeps.
pub(crate) const CALLS: usize = 1_000;

/// One file a call changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CallFile {
    /// Its path from the session's folder, with `/`.
    pub path: String,
    /// What the call did to it: made it, changed it or removed it.
    pub kind: ChangeKind,
}

/// The files a call changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CallChanges {
    /// By path.
    pub files: Vec<CallFile>,
    /// More changed than are listed.
    pub truncated: bool,
}

/// The folders found with more changed files than are listed, since the app started.
pub(crate) type TooLong = Arc<Mutex<HashSet<PathBuf>>>;

/// The size and the time of a file; none for one that is not there.
type Stamp = Option<(u64, Option<SystemTime>)>;

fn stamp(folder: &Path, path: &str) -> Stamp {
    let metadata = folder.join(path).symlink_metadata().ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

/// The files that differ from the last commit at one moment, each with what it was on disk.
type Snapshot = BTreeMap<String, (ChangeKind, Stamp)>;

fn snapshot(listed: &[PathChange], stamp: impl Fn(&str) -> Stamp) -> Snapshot {
    let mut files = Snapshot::new();
    for change in listed {
        // A file renamed is one gone and one come.
        if let Some(from) = &change.from {
            files.insert(from.clone(), (ChangeKind::Removed, stamp(from)));
        }
        files.insert(change.path.clone(), (change.kind, stamp(&change.path)));
    }
    files
}

/// What happened between two snapshots, `now` saying what a file that left the list is on disk.
fn between(before: &Snapshot, after: &Snapshot, now: impl Fn(&str) -> Stamp) -> CallChanges {
    let mut changed = BTreeMap::new();
    for path in before.keys().chain(after.keys()) {
        if changed.contains_key(path) {
            continue;
        }
        let (was, is) = (before.get(path), after.get(path));
        let held = match is {
            Some((_, stamp)) => *stamp,
            None => now(path),
        };
        let existed = match (was, is) {
            (Some((_, stamp)), _) => stamp.is_some(),
            // Not listed before: it was as in the last commit, unless the commit does not have it.
            (None, Some((kind, _))) => !matches!(kind, ChangeKind::New | ChangeKind::Renamed),
            (None, None) => false,
        };
        let kind = match (existed, held.is_some()) {
            (false, true) => ChangeKind::New,
            (true, false) => ChangeKind::Removed,
            // Listed before with the same size and time: a commit or a `git add` moved it in the list, no more.
            (true, true) if was.is_none_or(|(_, stamp)| *stamp != held) => ChangeKind::Modified,
            _ => continue,
        };
        changed.insert(path.clone(), kind);
    }
    let truncated = changed.len() > FILES;
    CallChanges {
        files: changed
            .into_iter()
            .take(FILES)
            .map(|(path, kind)| CallFile { path, kind })
            .collect(),
        truncated,
    }
}

/// The hook of a turn's main agent: the folder before each watched call, and after it what changed.
pub(crate) struct Watch {
    folder: PathBuf,
    kept_out: Vec<PathBuf>,
    state: Arc<SessionState>,
    too_long: TooLong,
    before: Mutex<HashMap<String, Snapshot>>,
}

impl Watch {
    pub(crate) fn new(folder: PathBuf, kept_out: Vec<PathBuf>, state: Arc<SessionState>, too_long: TooLong) -> Self {
        Self {
            folder,
            kept_out,
            state,
            too_long,
            before: Mutex::default(),
        }
    }

    /// The folder now; none when it cannot be compared whole, in which case nothing is said of the call.
    async fn look(&self) -> Option<Snapshot> {
        if self.too_long().contains(&self.folder) {
            return None;
        }
        let listed: FolderChanges = changes_of(&self.folder, &self.kept_out, &CancellationToken::new())
            .await
            .ok()?;
        if listed.truncated {
            self.too_long().insert(self.folder.clone());
            return None;
        }
        (listed.state == RepositoryState::Repository).then(|| snapshot(&listed.files, |path| stamp(&self.folder, path)))
    }

    fn too_long(&self) -> std::sync::MutexGuard<'_, HashSet<PathBuf>> {
        // Each use is one lookup or insert: a poisoned lock holds consistent data.
        self.too_long.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<String, Snapshot>> {
        // Each use is one insert or remove: a poisoned lock holds consistent data.
        self.before.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Hook for Watch {
    fn before_tool<'a>(&'a self, call: &'a HookCall) -> HookFuture<'a, BeforeTool> {
        Box::pin(async move {
            if WATCHED.contains(&call.name.as_str())
                && let Some(seen) = self.look().await
            {
                self.held().insert(call.tool_use_id.as_str().to_owned(), seen);
            }
            BeforeTool::Continue
        })
    }

    fn after_tool<'a>(&'a self, call: &'a HookCall, _output: &'a ToolOutput) -> HookFuture<'a, AfterTool> {
        Box::pin(async move {
            if !WATCHED.contains(&call.name.as_str()) {
                return AfterTool::Continue;
            }
            let id = call.tool_use_id.as_str();
            let before = self.held().remove(id);
            let changed = match before {
                Some(before) => self
                    .look()
                    .await
                    .map(|after| between(&before, &after, |path| stamp(&self.folder, path)))
                    .filter(|changed| !changed.files.is_empty()),
                None => None,
            };
            // A note that cannot be written is lost: the turn goes on.
            let _ = self.state.record_changes(id, changed);
            AfterTool::Continue
        })
    }
}

impl Host {
    /// What each command and sub-agent call of the session changed in its folder, by the call's id.
    ///
    /// # Errors
    /// The id is not a plain id.
    pub fn call_changes(&self, session: &SessionId) -> seshat_core_types::Result<HashMap<String, CallChanges>> {
        Ok(self.state(session)?.call_changes().into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{CallChanges, ChangeKind, PathChange, between, snapshot};

    /// A file of `size` bytes written at `second`.
    fn at(size: u64, second: u64) -> (u64, Option<SystemTime>) {
        (size, Some(SystemTime::UNIX_EPOCH + Duration::from_secs(second)))
    }

    fn change(path: &str, kind: ChangeKind) -> PathChange {
        PathChange {
            path: path.to_owned(),
            kind,
            from: None,
        }
    }

    fn said(changed: &CallChanges) -> Vec<(String, ChangeKind)> {
        changed.files.iter().map(|f| (f.path.clone(), f.kind)).collect()
    }

    #[test]
    fn what_a_call_did_is_what_differs_between_before_and_after() {
        use ChangeKind::{Modified, New, Removed, Renamed};
        let before = snapshot(
            &[
                change("edited-again", Modified),
                change("left-alone", Modified),
                change("untracked-dropped", New),
                change("committed", Modified),
                change("put-back", Modified),
                change("was-removed", Removed),
            ],
            |path| (path != "was-removed").then(|| at(1, 1)),
        );
        let mut renamed = change("moved-to", Renamed);
        renamed.from = Some("moved-from".to_owned());
        let after = snapshot(
            &[
                change("edited-again", Modified),
                change("left-alone", Modified),
                change("made", New),
                change("changed", Modified),
                change("deleted", Removed),
                change("was-removed", Modified),
                renamed,
            ],
            |path| match path {
                "edited-again" => Some(at(2, 9)),
                "deleted" | "moved-from" => None,
                _ => Some(at(1, 1)),
            },
        );
        let changed = between(&before, &after, |path| match path {
            "untracked-dropped" => None,
            "put-back" => Some(at(1, 9)),
            _ => Some(at(1, 1)),
        });
        assert_eq!(
            said(&changed),
            [
                ("changed".to_owned(), Modified),
                ("deleted".to_owned(), Removed),
                ("edited-again".to_owned(), Modified),
                ("made".to_owned(), New),
                ("moved-from".to_owned(), Removed),
                ("moved-to".to_owned(), New),
                ("put-back".to_owned(), Modified),
                ("untracked-dropped".to_owned(), Removed),
                ("was-removed".to_owned(), New),
            ]
        );
        assert!(!changed.truncated);
    }

    #[test]
    fn a_call_that_changed_nothing_says_nothing_and_a_long_list_is_cut() {
        let listed = [change("a", ChangeKind::Modified), change("b", ChangeKind::Removed)];
        let seen = snapshot(&listed, |path| (path != "b").then(|| at(1, 1)));
        assert!(between(&seen, &seen.clone(), |_| None).files.is_empty());
        let many: Vec<PathChange> = (0..205).map(|n| change(&format!("f{n:03}"), ChangeKind::New)).collect();
        let changed = between(&super::Snapshot::new(), &snapshot(&many, |_| Some(at(1, 1))), |_| None);
        assert_eq!(changed.files.len(), 200);
        assert!(changed.truncated);
    }
}
