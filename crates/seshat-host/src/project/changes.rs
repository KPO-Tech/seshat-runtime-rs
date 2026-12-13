//! A folder's changes against its last commit (25.1), as an editor shows them: which files are new, changed, removed
//! or renamed, and for one of them which lines were added, replaced or removed.
//!
//! `git` is run on the host and only reads: no index is refreshed, nothing is locked, nothing is fetched. What a
//! repository's own configuration could make it run is turned off (`core.fsmonitor`, hooks, external diffs, text
//! conversions, and the filters that configuration names; the person's own filters run as in their editor). No content
//! of a working file is returned: only its path, the lines marked, and the text of the last commit. What commands are
//! kept out of reading is left out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_tools_process::process::{Outcome, ProcessCommand, ProcessOutput, run};

use crate::Host;

/// The most files of a list.
const FILES: usize = 5_000;
/// The biggest file compared line by line.
const FILE_BYTES: u64 = 1024 * 1024;
/// The most read of a list, and of the changes of one file.
const LIST_BYTES: usize = 4 * 1024 * 1024;
const DIFF_BYTES: usize = 4 * 1024 * 1024;
/// The longest one `git` command may take.
const TIME: Duration = Duration::from_secs(20);
/// Where a cut output says it was cut.
const CUT: &str = "\n[... ";

/// Whether a folder can be compared with a last commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RepositoryState {
    /// It is in a repository.
    Repository,
    /// It is in none.
    #[default]
    NoRepository,
    /// `git` could not be run on this machine.
    NoGit,
}

/// What became of a file since the last commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChangeKind {
    /// It was not in the last commit.
    New,
    /// Its content differs.
    Modified,
    /// It is gone.
    Removed,
    /// It has another path, and its content may differ.
    Renamed,
}

/// One changed file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PathChange {
    /// Its path from the folder, with `/`.
    pub path: String,
    /// What became of it.
    pub kind: ChangeKind,
    /// The path it had, when renamed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// The changes of a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FolderChanges {
    /// Whether the folder can be compared.
    pub state: RepositoryState,
    /// The changed files, by path.
    pub files: Vec<PathChange>,
    /// More files changed than are listed.
    pub truncated: bool,
}

/// What happened at some lines of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MarkKind {
    /// Lines that were not there.
    Added,
    /// Lines that took the place of others.
    Replaced,
    /// Lines removed, nothing in their place.
    Removed,
}

/// One mark beside the lines of a file as it is now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct LineMark {
    /// What happened.
    pub kind: MarkKind,
    /// The first line marked, from 1; for removed lines, the line they came after (0 before the first).
    pub line: u64,
    /// How many lines are marked; none for removed ones.
    pub lines: u64,
    /// The text there was, for replaced and removed lines.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
}

/// The changes of one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FileChanges {
    /// What became of it; none when it is as in the last commit, or the folder cannot be compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChangeKind>,
    /// Its text in the last commit, for a changed or a removed file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// The marks beside its lines, from the top.
    pub marks: Vec<LineMark>,
    /// It is not text: neither the text there was nor marks are given.
    pub binary: bool,
    /// It is too big to compare line by line.
    pub too_big: bool,
}

/// Why `git` gave no answer.
enum Failed {
    /// It could not be started.
    Missing,
    /// It ended badly, and said this.
    Said(String),
    /// The person's caller left.
    Cancelled,
}

impl Failed {
    fn said(output: &ProcessOutput) -> Self {
        let said = output.stderr.trim().lines().next().unwrap_or("git failed");
        Self::Said(said.to_owned())
    }
}

impl From<Failed> for Error {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Missing => Error::new(ErrorKind::Tool, "git could not be run on this machine"),
            Failed::Said(said) => Error::new(ErrorKind::Tool, format!("git could not read the folder: {said}")),
            Failed::Cancelled => Error::cancelled(),
        }
    }
}

/// A folder being compared: where `git` runs, and what is added to turn off what its configuration names.
struct Comparing<'a> {
    folder: &'a Path,
    off: Vec<String>,
    cancel: &'a CancellationToken,
}

impl Comparing<'_> {
    async fn git(&self, args: &[&str], limit: usize) -> Result<ProcessOutput, Failed> {
        let command = ProcessCommand::new("git", self.folder)
            .args([
                "--no-pager",
                "--literal-pathspecs",
                "-c",
                "core.quotepath=off",
                "-c",
                "color.ui=never",
                "-c",
                "core.fsmonitor=false",
                // A folder where no hook is.
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(self.off.iter().flat_map(|setting| ["-c", setting.as_str()]))
            .args(args.iter().copied())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            // A repository cloned in part would fetch what it misses, through what its configuration names.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "none")
            .env("LC_ALL", "C")
            .timeout(TIME)
            .output_limit(limit);
        let output = run(&command, self.cancel).await.map_err(|error| match error.kind() {
            ErrorKind::Cancelled => Failed::Cancelled,
            _ => Failed::Missing,
        })?;
        match output.outcome {
            Outcome::TimedOut => Err(Failed::Said("it took too long".to_owned())),
            _ => Ok(output),
        }
    }

    /// The output of a command that must succeed.
    async fn read(&self, args: &[&str], limit: usize) -> Result<ProcessOutput, Failed> {
        let output = self.git(args, limit).await?;
        if output.success() {
            return Ok(output);
        }
        Err(Failed::said(&output))
    }

    /// The records of a list written with `-z`, and whether the list was cut.
    async fn records(&self, args: &[&str]) -> Result<(Vec<String>, bool), Failed> {
        let output = self.read(args, LIST_BYTES).await?;
        Ok(records(&output.stdout, output.stdout_omitted > 0))
    }

    /// Whether the folder is in a repository's working tree.
    async fn in_repository(&self) -> Result<bool, Failed> {
        let output = self.git(&["rev-parse", "--is-inside-work-tree"], LIST_BYTES).await?;
        if output.success() {
            return Ok(output.stdout.trim() == "true");
        }
        if output.stderr.contains("not a git repository") {
            return Ok(false);
        }
        Err(Failed::said(&output))
    }

    /// Turns off the filters the repository's own configuration names, which reading a changed file would run: the
    /// person's own setting of the same filter takes their place.
    async fn without_local_filters(&mut self) -> Result<(), Failed> {
        let listed = self
            .git(
                &[
                    "config",
                    "--includes",
                    "--show-scope",
                    "-z",
                    "--get-regexp",
                    "^filter\\.",
                ],
                LIST_BYTES,
            )
            .await?;
        // Nothing found ends with 1.
        if listed.outcome == (Outcome::Exited { code: Some(1) }) {
            return Ok(());
        }
        if !listed.success() || listed.stdout_omitted > 0 {
            return Err(Failed::Said("its configuration could not be read".to_owned()));
        }
        self.off = without_filters(&listed.stdout).ok_or_else(|| {
            Failed::Said("a filter of its configuration has a name that cannot be turned off".to_owned())
        })?;
        Ok(())
    }

    async fn has_commit(&self) -> Result<bool, Failed> {
        Ok(self
            .git(&["rev-parse", "--verify", "--quiet", "HEAD"], LIST_BYTES)
            .await?
            .success())
    }

    /// What `git status` lists of the folder, and whether the list was cut; none for a folder in no repository's
    /// working tree. It runs the filters the configuration names: they are turned off first.
    async fn status(&self) -> Result<Option<(Status, bool)>, Failed> {
        let output = self
            .git(
                &[
                    "status",
                    "--porcelain=v2",
                    "-z",
                    "--untracked-files=all",
                    // A submodule's own commit is compared; what is inside it is not looked at, nor its configuration
                    // run.
                    "--ignore-submodules=dirty",
                    "--find-renames",
                    "--",
                    ".",
                ],
                LIST_BYTES,
            )
            .await?;
        if !output.success() {
            // The second is said inside a repository's own folder.
            let outside = ["not a git repository", "must be run in a work tree"];
            if outside.iter().any(|said| output.stderr.contains(said)) {
                return Ok(None);
            }
            return Err(Failed::said(&output));
        }
        let (records, cut) = records(&output.stdout, output.stdout_omitted > 0);
        Ok(Some((status(records), cut)))
    }

    /// Where the folder is below its repository's root, as `git` writes it before a path: empty at the root.
    async fn prefix(&self) -> Result<String, Failed> {
        // A repository's own root says so itself, with no `git` to start.
        let own = self.folder.join(".git");
        if own.is_file() || (own.join("HEAD").is_file() && own.join("objects").is_dir()) {
            return Ok(String::new());
        }
        let output = self.read(&["rev-parse", "--show-prefix"], LIST_BYTES).await?;
        Ok(output.stdout.trim_end_matches(['\r', '\n']).to_owned())
    }

    /// The tracked files that differ from the last commit, of `paths` or of the whole folder.
    async fn tracked(&self, paths: &[&str]) -> Result<(Vec<PathChange>, bool), Failed> {
        let mut args = vec![
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            // A submodule's own commit is compared; what is inside it is not looked at, nor its configuration run.
            "--ignore-submodules=dirty",
            "--relative",
            "HEAD",
            "--",
        ];
        args.extend_from_slice(paths);
        let (records, cut) = self.records(&args).await?;
        Ok((name_status(records), cut))
    }
}

/// The records of text written with `-z`; `cut` when some of it was dropped, in which case what is whole is kept.
fn records(text: &str, cut: bool) -> (Vec<String>, bool) {
    let text = if cut {
        let head = text.split(CUT).next().unwrap_or_default();
        head.rfind('\0').map_or("", |end| &head[..end])
    } else {
        text
    };
    let records = text
        .split('\0')
        .filter(|record| !record.is_empty())
        .map(str::to_owned)
        .collect();
    (records, cut)
}

/// Reads `git diff --name-status -z`: a letter, then a path, or two for a rename and a copy.
fn name_status(records: Vec<String>) -> Vec<PathChange> {
    let mut changes = Vec::new();
    let mut records = records.into_iter();
    while let Some(status) = records.next() {
        let Some(mut path) = records.next() else { break };
        let mut from = None;
        let kind = match status.chars().next() {
            Some('A') => ChangeKind::New,
            Some('D') => ChangeKind::Removed,
            Some(letter @ ('R' | 'C')) => {
                let Some(to) = records.next() else { break };
                let old = std::mem::replace(&mut path, to);
                if letter == 'R' {
                    from = Some(old);
                    ChangeKind::Renamed
                } else {
                    ChangeKind::New
                }
            }
            _ => ChangeKind::Modified,
        };
        changes.push(PathChange { path, kind, from });
    }
    changes
}

/// What `git status --porcelain=v2 -z` says, its paths from the repository's root.
#[derive(Debug, Default, PartialEq, Eq)]
struct Status {
    /// The tracked files that differ from the last commit.
    tracked: Vec<PathChange>,
    /// The files `git` does not track.
    untracked: Vec<String>,
    /// It cannot tell for one of them: staged one way and changed again, or in conflict, a file may be as the commit
    /// has it, which only comparing the two says.
    unsure: bool,
}

/// Reads those records: a kind, its fields between spaces, then the path, and for a rename the former path as a record
/// of its own.
fn status(records: Vec<String>) -> Status {
    let mut status = Status::default();
    let mut records = records.into_iter();
    while let Some(record) = records.next() {
        let Some((kind, rest)) = record.split_once(' ') else {
            continue;
        };
        // The fields before the path.
        let before = match kind {
            "?" => {
                status.untracked.push(rest.to_owned());
                continue;
            }
            "1" => 7,
            "2" => 8,
            "u" => {
                status.unsure = true;
                continue;
            }
            _ => continue,
        };
        let former = if kind == "2" { records.next() } else { None };
        let Some(path) = rest.splitn(before + 1, ' ').nth(before) else {
            continue;
        };
        let mut letters = rest.chars();
        let (Some(staged), Some(since)) = (letters.next(), letters.next()) else {
            continue;
        };
        let kind = match (staged, since) {
            // Staged new, then removed: neither in the commit nor in the folder.
            ('A', 'D') => continue,
            ('A', _) | ('C', '.') | ('.', 'A' | 'C') => ChangeKind::New,
            ('D', '.') | ('.', 'D') => ChangeKind::Removed,
            ('R', '.') | ('.', 'R') => ChangeKind::Renamed,
            (_, '.') | ('.', _) => ChangeKind::Modified,
            _ => {
                status.unsure = true;
                continue;
            }
        };
        status.tracked.push(PathChange {
            path: path.to_owned(),
            kind,
            from: former.filter(|_| kind == ChangeKind::Renamed),
        });
    }
    status
}

/// `path`, from the repository's root, as one of the folder `prefix` names; none when it is outside it.
fn below<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let head = path.get(..prefix.len())?;
    // Windows takes a folder's name whatever its case, and `git` writes the one it was given.
    let same = head == prefix || (cfg!(windows) && head.to_lowercase() == prefix.to_lowercase());
    same.then(|| &path[prefix.len()..])
}

impl Status {
    /// The same with its paths from the folder `prefix` names. A file renamed from outside it is new there.
    fn in_folder(self, prefix: &str) -> Self {
        let tracked = self.tracked.into_iter().filter_map(|mut change| {
            change.path = below(&change.path, prefix)?.to_owned();
            if let Some(former) = change.from.take() {
                match below(&former, prefix) {
                    Some(former) => change.from = Some(former.to_owned()),
                    None => change.kind = ChangeKind::New,
                }
            }
            Some(change)
        });
        let untracked = self
            .untracked
            .iter()
            .filter_map(|path| below(path, prefix).map(str::to_owned));
        Self {
            tracked: tracked.collect(),
            untracked: untracked.collect(),
            unsure: self.unsure,
        }
    }
}

/// The `-c` settings that turn off the filters named by the repository's own configuration, from
/// `git config --show-scope -z`: a scope, then a key and its value on two lines. Each takes back the value the person
/// set for it elsewhere, and none when they set none. `None` when a filter has a name `-c` cannot carry.
fn without_filters(listed: &str) -> Option<Vec<String>> {
    let mut own = BTreeSet::new();
    let mut persons = BTreeMap::new();
    let mut fields = listed.split('\0');
    while let (Some(scope), Some(setting)) = (fields.next(), fields.next()) {
        let (key, value) = setting.split_once('\n').unwrap_or((setting, "true"));
        let Some((driver, name)) = key.strip_prefix("filter.").and_then(|rest| rest.rsplit_once('.')) else {
            continue;
        };
        if matches!(scope, "local" | "worktree") {
            if driver.contains('=') {
                return None;
            }
            own.insert(driver);
        } else {
            // The last one listed is the one git keeps.
            persons.insert((driver, name), value);
        }
    }
    let mut settings = Vec::new();
    for driver in own {
        for (name, none) in [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")] {
            let value = persons.get(&(driver, name)).copied().unwrap_or(none);
            settings.push(format!("filter.{driver}.{name}={value}"));
        }
    }
    Some(settings)
}

/// The start and the count of one side of a hunk, such as `12,3` or `12`.
fn side(text: &str) -> Option<(u64, u64)> {
    match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// The marks of a diff made with no context.
fn marks(diff: &str) -> Vec<LineMark> {
    let mut marks = Vec::new();
    let mut lines = diff.split('\n');
    while let Some(line) = lines.next() {
        let Some(header) = line.strip_prefix("@@ -") else {
            continue;
        };
        let Some((old, rest)) = header.split_once(" +") else {
            continue;
        };
        let new = rest.split(' ').next().unwrap_or_default();
        let (Some((_, removed)), Some((start, added))) = (side(old), side(new)) else {
            continue;
        };
        // The lines taken out come first, as many as the header says.
        let mut before = String::new();
        let mut taken = 0;
        while taken < removed {
            let Some(line) = lines.next() else { break };
            if let Some(text) = line.strip_prefix('-') {
                before.push_str(text.trim_end_matches('\r'));
                before.push('\n');
                taken += 1;
            }
        }
        let kind = match (removed, added) {
            (0, _) => MarkKind::Added,
            (_, 0) => MarkKind::Removed,
            _ => MarkKind::Replaced,
        };
        marks.push(LineMark {
            kind,
            line: start,
            lines: added,
            before,
        });
    }
    marks
}

/// `path` as one of the folder: relative, and going nowhere above it.
fn inside(path: &str) -> seshat_core_types::Result<&str> {
    let plain = !path.is_empty()
        && !path.contains('\0')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if plain {
        Ok(path)
    } else {
        Err(Error::new(ErrorKind::InvalidInput, "this is not a file of the folder"))
    }
}

/// Whether the folder has something at `path`: the entry itself, a link not followed.
fn there(folder: &Path, path: &str) -> bool {
    folder.join(path).symlink_metadata().is_ok()
}

/// A path's parts as they are compared: on Windows, whatever the case and the `\\?\` a canonical path starts with.
fn parts(path: &Path) -> Vec<String> {
    path.components()
        .map(|part| {
            let part = part.as_os_str().to_string_lossy();
            if cfg!(windows) {
                part.strip_prefix(r"\\?\").unwrap_or(&part).to_lowercase()
            } else {
                part.into_owned()
            }
        })
        .collect()
}

/// What is kept out of reading, asked about the files of one folder.
struct Refused {
    paths: Vec<Vec<String>>,
    /// The folder as named, and as what its links lead to.
    roots: [PathBuf; 2],
}

impl Refused {
    /// Whether `name`, a path of the folder (empty for the folder itself), is kept out of reading.
    fn holds(&self, name: &str) -> bool {
        self.roots.iter().any(|root| {
            let there = parts(&root.join(name));
            self.paths.iter().any(|refused| there.starts_with(refused))
        })
    }
}

/// What commands are kept out of reading, seen from `folder`.
fn unread(folder: &Path, kept_out: &[PathBuf]) -> Refused {
    let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    Refused {
        paths: kept_out
            .iter()
            .map(|path| parts(path))
            .filter(|path| !path.is_empty())
            .collect(),
        roots: [folder.to_path_buf(), real],
    }
}

/// A folder that may be compared: a real one, not one kept out of reach.
fn comparable<'a>(
    folder: &'a Path,
    kept_out: &[PathBuf],
    cancel: &'a CancellationToken,
) -> seshat_core_types::Result<(Comparing<'a>, Refused)> {
    if !folder.is_absolute() || !folder.is_dir() {
        return Err(Error::new(ErrorKind::InvalidInput, "this is not a folder"));
    }
    let refused = unread(folder, kept_out);
    if refused.holds("") {
        return Err(Error::new(ErrorKind::Denied, "this folder is kept out of reach"));
    }
    let comparing = Comparing {
        folder,
        off: Vec::new(),
        cancel,
    };
    Ok((comparing, refused))
}

/// The files of `folder` that differ from its last commit, what is in `kept_out` left out.
pub(crate) async fn changes_of(
    folder: &Path,
    kept_out: &[PathBuf],
    cancel: &CancellationToken,
) -> seshat_core_types::Result<FolderChanges> {
    let (mut comparing, refused) = comparable(folder, kept_out, cancel)?;
    let nothing = |state| FolderChanges {
        state,
        ..FolderChanges::default()
    };
    // Two `git` for a list (25.6): a command waits for two lists.
    match comparing.without_local_filters().await {
        Ok(()) => {}
        Err(Failed::Missing) => return Ok(nothing(RepositoryState::NoGit)),
        Err(failed) => return Err(failed.into()),
    }
    let Some((mut status, mut truncated)) = comparing.status().await? else {
        return Ok(nothing(RepositoryState::NoRepository));
    };
    if !status.tracked.is_empty() || !status.untracked.is_empty() {
        let prefix = comparing.prefix().await?;
        status = status.in_folder(&prefix);
    }
    let tracked = if status.unsure {
        let (compared, cut) = comparing.tracked(&["."]).await?;
        truncated |= cut;
        compared
    } else {
        status.tracked
    };
    // A repository inside this one is listed as a folder; its files are its own.
    let untracked = status.untracked.into_iter().filter(|path| !path.ends_with('/'));
    let mut files: BTreeMap<String, PathChange> = tracked
        .into_iter()
        .map(|change| (change.path.clone(), change))
        .collect();
    for path in untracked {
        files
            .entry(path.clone())
            // Taken out of the index and still there: it is there, and may differ.
            .and_modify(|change| {
                if change.kind == ChangeKind::Removed {
                    change.kind = ChangeKind::Modified;
                }
            })
            .or_insert(PathChange {
                path,
                kind: ChangeKind::New,
                from: None,
            });
    }
    let mut files: Vec<PathChange> = files
        .into_values()
        .filter(|change| !refused.holds(&change.path) && !change.from.as_deref().is_some_and(|f| refused.holds(f)))
        .collect();
    truncated |= files.len() > FILES;
    files.truncate(FILES);
    Ok(FolderChanges {
        state: RepositoryState::Repository,
        files,
        truncated,
    })
}

impl Host {
    /// What commands are kept out of reading: what the person listed, and the host's secrets.
    pub(crate) fn kept_out_of_changes(&self) -> Vec<PathBuf> {
        let mut kept_out: Vec<PathBuf> = self.sandbox_settings().map(|s| s.deny_read).unwrap_or_default();
        kept_out.extend(self.secret_files());
        kept_out
    }

    /// The files of `folder` that differ from its last commit, files `git` does not track included; before a first
    /// commit, every file is new. `state` says when there is nothing to compare with.
    ///
    /// # Errors
    /// `folder` is not a folder or is kept out of reach, `git` cannot read it, or `cancel`.
    pub async fn folder_changes(
        &self,
        folder: &Path,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<FolderChanges> {
        changes_of(folder, &self.kept_out_of_changes(), cancel).await
    }

    /// What changed in the file `path` of `folder` since the last commit; `from` is the path a renamed file had.
    ///
    /// # Errors
    /// `folder` or `path` is not one that may be read, `git` cannot read it, or `cancel`.
    pub async fn file_changes(
        &self,
        folder: &Path,
        path: &str,
        from: Option<&str>,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<FileChanges> {
        let (mut comparing, refused) = comparable(folder, &self.kept_out_of_changes(), cancel)?;
        let path = inside(path)?;
        let from = from.map(inside).transpose()?;
        if refused.holds(path) || from.is_some_and(|from| refused.holds(from)) {
            return Err(Error::new(ErrorKind::Denied, "this file is kept out of reach"));
        }
        match comparing.in_repository().await {
            Ok(true) => {}
            Ok(false) | Err(Failed::Missing) => return Ok(FileChanges::default()),
            Err(failed) => return Err(failed.into()),
        }
        comparing.without_local_filters().await?;
        let of = |kind| FileChanges {
            kind: Some(kind),
            ..FileChanges::default()
        };
        let names: Vec<&str> = from.into_iter().chain([path]).collect();
        let committed = comparing.has_commit().await?;
        let tracked = if committed {
            comparing.tracked(&names).await?.0
        } else {
            Vec::new()
        };
        let Some(change) = tracked.into_iter().find(|change| change.path == path) else {
            // Not among what differs: new if git does not know it, or if there is no commit yet; else unchanged.
            let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z"];
            if !committed {
                args.push("--cached");
            }
            args.extend(["--", path]);
            let (known, _) = comparing.records(&args).await?;
            return Ok(if known.iter().any(|name| name == path) && there(folder, path) {
                of(ChangeKind::New)
            } else {
                FileChanges::default()
            });
        };
        if change.kind == ChangeKind::New {
            return Ok(of(ChangeKind::New));
        }
        // Taken out of the index and still there: changed as far as the list says, with no line `git` can mark.
        let unindexed = change.kind == ChangeKind::Removed && there(folder, path);
        let mut answer = of(if unindexed { ChangeKind::Modified } else { change.kind });
        let old = format!("HEAD:./{}", change.from.as_deref().unwrap_or(path));
        let kept = comparing.read(&["cat-file", "-s", &old], LIST_BYTES).await?;
        let kept: u64 = kept.stdout.trim().parse().unwrap_or(u64::MAX);
        // The link itself, not what it leads to.
        let now = std::fs::symlink_metadata(folder.join(path)).map_or(0, |metadata| metadata.len());
        if kept > FILE_BYTES || now > FILE_BYTES {
            answer.too_big = true;
            return Ok(answer);
        }
        let text = comparing
            .read(&["show", "--no-textconv", &old], DIFF_BYTES)
            .await?
            .stdout;
        if text.contains('\0') {
            answer.binary = true;
            return Ok(answer);
        }
        answer.before = Some(text);
        if change.kind == ChangeKind::Removed {
            return Ok(answer);
        }
        let mut args = vec![
            "diff",
            "--unified=0",
            // The person's configuration could join hunks or colour them.
            "--inter-hunk-context=0",
            "--no-color",
            "--find-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=dirty",
            "--relative",
            "HEAD",
            "--",
        ];
        args.extend(names);
        let diff = comparing.read(&args, DIFF_BYTES).await?;
        if diff.stdout_omitted > 0 {
            answer.too_big = true;
        } else if diff.stdout.contains("\nBinary files ") {
            answer.binary = true;
            answer.before = None;
        } else {
            answer.marks = marks(&diff.stdout);
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChangeKind, MarkKind, PathChange, Status, below, inside, marks, name_status, records, status, without_filters,
    };

    fn tracked(path: &str, kind: ChangeKind, from: Option<&str>) -> PathChange {
        PathChange {
            path: path.to_owned(),
            kind,
            from: from.map(str::to_owned),
        }
    }

    /// The record of a tracked file of `letters`, as `git status --porcelain=v2` writes it.
    fn entry(letters: &str, path: &str) -> String {
        format!("1 {letters} N... 100644 100644 100644 aaa bbb {path}")
    }

    #[test]
    fn a_status_says_what_became_of_each_file_since_the_commit() {
        use ChangeKind::{Modified, New, Removed, Renamed};
        let renamed = |letters: &str, score: &str, path: &str| {
            format!("2 {letters} N... 100644 100644 100644 aaa bbb {score} {path}")
        };
        let records = [
            entry("M.", "staged"),
            entry(".M", "a name with spaces"),
            entry("A.", "added"),
            entry("AM", "added then changed"),
            entry(".A", "to be added"),
            entry("AD", "added then removed"),
            entry("D.", "taken out"),
            entry(".D", "gone"),
            entry("T.", "now a link"),
            renamed("R.", "R100", "moved to"),
            "moved from".to_owned(),
            renamed("C.", "C75", "copy"),
            "copied".to_owned(),
            "? loose file".to_owned(),
            "! ignored".to_owned(),
            "# branch.head main".to_owned(),
        ];
        let read = status(records.to_vec());
        assert_eq!(
            read,
            Status {
                tracked: vec![
                    tracked("staged", Modified, None),
                    tracked("a name with spaces", Modified, None),
                    tracked("added", New, None),
                    tracked("added then changed", New, None),
                    tracked("to be added", New, None),
                    tracked("taken out", Removed, None),
                    tracked("gone", Removed, None),
                    tracked("now a link", Modified, None),
                    tracked("moved to", Renamed, Some("moved from")),
                    tracked("copy", New, None),
                ],
                untracked: vec!["loose file".to_owned()],
                unsure: false,
            }
        );
        // Staged one way and changed again, or in conflict: only comparing says.
        for record in [
            entry("MM", "x"),
            entry("MD", "x"),
            entry("RM", "x"),
            entry("DA", "x"),
            "u UU N... 100644 100644 100644 100644 a b c x".to_owned(),
        ] {
            let mut records = vec![record.clone()];
            if record.contains("RM") {
                records = vec![renamed("RM", "R90", "x"), "y".to_owned()];
            }
            records.push("? after".to_owned());
            let read = status(records);
            assert!(read.unsure, "{record}");
            assert_eq!(read.untracked, ["after"], "{record}");
        }
    }

    #[test]
    fn a_status_is_read_from_the_folder_asked() {
        let read = Status {
            tracked: vec![
                tracked("sub/a", ChangeKind::Modified, None),
                tracked("sub/b", ChangeKind::Renamed, Some("sub/c")),
                tracked("sub/d", ChangeKind::Renamed, Some("outside")),
                tracked("other/e", ChangeKind::Modified, None),
            ],
            untracked: vec!["sub/f".to_owned(), "subway".to_owned()],
            unsure: false,
        };
        let from = read.in_folder("sub/");
        assert_eq!(
            from.tracked,
            [
                tracked("a", ChangeKind::Modified, None),
                tracked("b", ChangeKind::Renamed, Some("c")),
                tracked("d", ChangeKind::New, None),
            ]
        );
        assert_eq!(from.untracked, ["f"]);
        assert_eq!(below("Sub/a", "sub/"), cfg!(windows).then_some("a"));
        assert_eq!(below("é", "ab"), None);
        assert_eq!(below("a", ""), Some("a"));
    }

    #[test]
    fn a_list_cut_short_keeps_what_is_whole() {
        let whole = "M\0a\0D\0b\0";
        assert_eq!(records(whole, false).0, ["M", "a", "D", "b"]);
        let cut = "M\0a\0D\0unfini\n[... 12 bytes omitted ...]\nd\0M\0c\0";
        assert_eq!(
            records(cut, true),
            (vec!["M".to_owned(), "a".to_owned(), "D".to_owned()], true)
        );
    }

    #[test]
    fn each_status_letter_says_what_became_of_a_file() {
        let listed = [
            "M", "m", "A", "a", "D", "d", "R087", "old", "new", "C100", "src", "copy", "T", "t",
        ];
        let read = name_status(listed.map(str::to_owned).to_vec());
        let said: Vec<(&str, ChangeKind, Option<&str>)> = read
            .iter()
            .map(|change| (change.path.as_str(), change.kind, change.from.as_deref()))
            .collect();
        assert_eq!(
            said,
            [
                ("m", ChangeKind::Modified, None),
                ("a", ChangeKind::New, None),
                ("d", ChangeKind::Removed, None),
                ("new", ChangeKind::Renamed, Some("old")),
                ("copy", ChangeKind::New, None),
                ("t", ChangeKind::Modified, None),
            ]
        );
        assert!(name_status(vec!["R100".to_owned(), "only".to_owned()]).is_empty());
    }

    #[test]
    fn a_diff_with_no_context_becomes_marks() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-one\r\n+uno\r\n@@ -3,0 +4,2 @@ fn x\n+a\n+b\n\
                    @@ -6,2 +8,0 @@\n--- not a header\n-six\n\\ No newline at end of file\n";
        let read: Vec<(MarkKind, u64, u64, String)> = marks(diff)
            .into_iter()
            .map(|mark| (mark.kind, mark.line, mark.lines, mark.before))
            .collect();
        assert_eq!(
            read,
            [
                (MarkKind::Replaced, 1, 1, "one\n".to_owned()),
                (MarkKind::Added, 4, 2, String::new()),
                (MarkKind::Removed, 8, 0, "-- not a header\nsix\n".to_owned()),
            ]
        );
    }

    #[test]
    fn only_the_repositorys_own_filters_are_turned_off() {
        let listed = "global\0filter.lfs.clean\ngit-lfs clean\0global\0filter.lfs.required\ntrue\0\
                      global\0filter.other.clean\nkept\0local\0filter.lfs.clean\nrun\0local\0filter.a.b.process\nrun\0\
                      worktree\0filter.x.required\ntrue\0";
        assert_eq!(
            without_filters(listed).unwrap(),
            [
                "filter.a.b.clean=",
                "filter.a.b.smudge=",
                "filter.a.b.process=",
                "filter.a.b.required=false",
                "filter.lfs.clean=git-lfs clean",
                "filter.lfs.smudge=",
                "filter.lfs.process=",
                "filter.lfs.required=true",
                "filter.x.clean=",
                "filter.x.smudge=",
                "filter.x.process=",
                "filter.x.required=false",
            ]
        );
        assert!(without_filters("local\0filter.a=b.clean\nrun\0").is_none());
        assert!(without_filters("global\0filter.a=b.clean\nrun\0").unwrap().is_empty());
    }

    #[test]
    fn a_file_stays_inside_its_folder() {
        for good in ["a", "a/b c.rs", "é/ü.txt", ".env"] {
            assert_eq!(inside(good).unwrap(), good);
        }
        for bad in ["", "..", "../a", "a/../../b", "/etc/passwd", "./a", "a\0b"] {
            assert!(inside(bad).is_err(), "{bad:?}");
        }
        #[cfg(windows)]
        for bad in [r"C:\x", r"\x", r"..\a", r"\\server\share"] {
            assert!(inside(bad).is_err(), "{bad:?}");
        }
    }
}
