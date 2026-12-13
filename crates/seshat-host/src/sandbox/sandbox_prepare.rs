//! Preparing folders for the sandbox, apart from any command (23.2), and taking their marks back (23.4). Marking a
//! folder walks all it holds, so it is done once, in the background, from the moment its project is opened or at the
//! latest with the first command; every command waits for it, and for nothing else, so the wait is never part of a
//! command's time limit.
//!
//! A folder prepared to the end before, and still marked, is taken as it is: nothing is walked again at each launch,
//! only after a command is refused an access in it. A folder commands work in that holds build output or dependencies is
//! prepared in parts, those folders only when a command needs to write them (23.10, [`staged`]).
//!
//! A folder marked because the person granted it is recorded apart, before it is marked, and released once no grant of
//! any conversation covers it. A folder commands work in is not released while the sandbox is on.
//!
//! Every folder commands are given is also listed, before anything is written there, so that switching the sandbox off
//! takes back all of it (23.6): the marks, what guards the files that run later, and the entry giving the account full
//! control where marking added one.

mod staged;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use seshat_core_types::Error;
use seshat_model_api::CancellationToken;
use seshat_tools_process::process::{ExecFuture, Executor, Outcome, ProcessCommand, ProcessOutput};
use tokio::sync::watch;
use tokio::time::Instant;

/// How long marking a folder, or taking its mark back, may take: millions of files, on a slow disk.
const PREPARE_LIMIT: Duration = Duration::from_mins(30);
/// How long looking at a folder may take.
const LOOK_LIMIT: Duration = Duration::from_mins(1);
/// A folder where an access was refused is marked again at most this often.
const AGAIN_AFTER: Duration = Duration::from_mins(5);

/// The answer to a question about a folder.
pub(crate) type FolderAnswer<'a> = Pin<Box<dyn Future<Output = seshat_core_types::Result<Value>> + Send + 'a>>;

/// What answers `check` and `prepare` about a folder, and releases it: the sidecar.
pub(crate) trait Folders: Send + Sync {
    fn ask<'a>(&'a self, verb: &'static str, folder: &'a Path) -> FolderAnswer<'a>;

    /// Takes the mark off `folder`, leaving the `kept` folders inside it, with what guards its files that run later;
    /// and, with `entry`, the entry marking added for the account.
    fn release<'a>(&'a self, folder: &'a Path, kept: &'a [PathBuf], entry: bool) -> FolderAnswer<'a>;

    /// Whether a folder is marked here, so that a file moved into one may be refused until it is marked again.
    fn marks(&self) -> bool;
}

/// The sidecar.
pub(crate) struct Sidecar {
    pub(crate) program: PathBuf,
    /// The identifier its guard of a folder names (Windows).
    pub(crate) capability_sid: Option<String>,
}

impl Folders for Sidecar {
    fn ask<'a>(&'a self, verb: &'static str, folder: &'a Path) -> FolderAnswer<'a> {
        let limit = if verb.starts_with("prepare") {
            PREPARE_LIMIT
        } else {
            LOOK_LIMIT
        };
        Box::pin(crate::sandbox::sandbox_folder::ask(&self.program, verb, folder, limit))
    }

    fn release<'a>(&'a self, folder: &'a Path, kept: &'a [PathBuf], entry: bool) -> FolderAnswer<'a> {
        Box::pin(async move {
            let mut more: Vec<PathBuf> = entry.then(|| PathBuf::from("--entry")).into_iter().collect();
            more.extend_from_slice(kept);
            let released =
                crate::sandbox::sandbox_folder::ask_with(&self.program, "release", folder, &more, PREPARE_LIMIT)
                    .await?;
            if let Some(sid) = &self.capability_sid {
                let folders = [folder.to_path_buf()];
                crate::sandbox::run_sidecar(&self.program, "unguard", sid, &folders).await?;
            }
            Ok(released)
        })
    }

    fn marks(&self) -> bool {
        cfg!(windows)
    }
}

/// A folder commands were given: where the sandbox may have written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Listed {
    folder: PathBuf,
    /// Whether marking it added the account's entry.
    #[serde(default)]
    entry: bool,
}

/// A folder's parts as they are compared: on Windows, whatever the separators, the case of letters, and the `\\?\` a
/// canonical path starts with.
fn parts(folder: &Path) -> Vec<String> {
    folder
        .components()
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

/// Why a folder is prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    /// Commands work in it: a project, a conversation's folder. Its mark stays.
    Work,
    /// The person granted it: its mark is taken back once no grant covers it.
    Granted,
}

/// Where a preparation stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Commands wait.
    Waiting,
    /// Commands may run there.
    Ready,
    /// It could not be prepared, and why.
    Failed(String),
}

/// One folder of this run.
#[derive(Clone)]
struct Entry {
    usage: Use,
    folder: PathBuf,
    mark: watch::Receiver<Mark>,
}

#[derive(Default)]
struct Held {
    /// By folder, why it was prepared and where that stands. A folder that could not be prepared is not kept.
    folders: HashMap<Vec<String>, Entry>,
    /// The folders being released: `true` once done.
    releasing: Vec<(Vec<String>, watch::Receiver<bool>)>,
    /// The sidecar that releases, and whether commands are confined now (when not, no grant needs a mark).
    sidecar: Option<(Arc<dyn Folders>, bool)>,
    /// When each folder was last marked again after a refusal.
    again: HashMap<Vec<String>, Instant>,
    /// The folders commands are kept out of: nothing in them is prepared (24.10).
    refused: Vec<Vec<String>>,
    /// The folders of tools the sandbox prepared by itself: left alone when one has become a link (24.15).
    tools: Vec<Vec<String>>,
}

impl Held {
    /// Whether the folder of these parts is, or is inside, one commands are kept out of.
    fn refuses(&self, folder: &[String]) -> bool {
        self.refused.iter().any(|refused| folder.starts_with(refused))
    }
}

/// Why nothing is prepared in a refused folder.
const KEPT_OUT: &str = "this folder is kept out of reach: nothing is prepared there";

/// The folders of one run of the app, and the records of those marked.
pub(crate) struct Preparations {
    /// The folders ever prepared to the end for commands to work in: they make nobody wait, and keep their mark.
    record: PathBuf,
    /// The folders marked because of a grant, and not released yet.
    places: PathBuf,
    /// Every folder commands were given and not released since.
    listed: PathBuf,
    held: Mutex<Held>,
}

impl Preparations {
    /// `record` is the file of the folders commands work in; the other records are kept beside it.
    pub(crate) fn new(record: PathBuf) -> Self {
        Self {
            places: record.with_file_name("sandbox-places.json"),
            listed: record.with_file_name("sandbox-marked.json"),
            record,
            held: Mutex::default(),
        }
    }

    /// The lock also keeps two writers of a record file apart.
    fn held(&self) -> MutexGuard<'_, Held> {
        // Only whole entries are put in and taken out under it.
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(file: &Path) -> Vec<PathBuf> {
        std::fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Adds `folder` to the record in `file`, under the lock. A record that cannot be written only costs a wait, or a
    /// mark left behind.
    fn add(_held: &MutexGuard<'_, Held>, file: &Path, folder: &Path) {
        let mut recorded = Self::read(file);
        let wanted = parts(folder);
        if recorded.iter().any(|done| parts(done) == wanted) {
            return;
        }
        recorded.push(folder.to_path_buf());
        Self::write(file, &recorded);
    }

    fn remove(_held: &MutexGuard<'_, Held>, file: &Path, folder: &Path) {
        let mut recorded = Self::read(file);
        let (unwanted, before) = (parts(folder), recorded.len());
        recorded.retain(|done| parts(done) != unwanted);
        if recorded.len() != before {
            Self::write(file, &recorded);
        }
    }

    fn write(file: &Path, folders: &[PathBuf]) {
        if let Ok(bytes) = serde_json::to_vec_pretty(folders) {
            let _ = std::fs::write(file, bytes);
        }
    }

    fn read_listed(&self) -> Vec<Listed> {
        std::fs::read(&self.listed)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_listed(&self, _held: &MutexGuard<'_, Held>, listed: &[Listed]) {
        if let Ok(bytes) = serde_json::to_vec_pretty(listed) {
            let _ = std::fs::write(&self.listed, bytes);
        }
    }

    /// Lists `folder`, if it is not, and says with `entry` that marking it added the account's entry.
    fn list(&self, held: &MutexGuard<'_, Held>, folder: &Path, entry: bool) {
        // Nothing is written in a refused folder, so nothing there is to be taken back.
        if !entry && held.refuses(&parts(folder)) {
            return;
        }
        let mut listed = self.read_listed();
        let wanted = parts(folder);
        match listed.iter_mut().find(|one| parts(&one.folder) == wanted) {
            Some(one) if one.entry || !entry => return,
            Some(one) => one.entry = true,
            None => listed.push(Listed {
                folder: folder.to_path_buf(),
                entry,
            }),
        }
        self.write_listed(held, &listed);
    }

    /// Every folder the sandbox may have written to, and not released since.
    fn marked_by(&self, held: &MutexGuard<'_, Held>) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = self.read_listed().into_iter().map(|one| one.folder).collect();
        found.extend(Self::read(&self.record));
        found.extend(Self::read(&self.places));
        found.extend(held.folders.values().map(|entry| entry.folder.clone()));
        let mut seen = std::collections::HashSet::new();
        found.retain(|folder| seen.insert(parts(folder)));
        found.sort();
        found
    }

    /// The folders the sandbox has marked, for the person to see.
    pub(crate) fn marked(&self) -> Vec<PathBuf> {
        self.marked_by(&self.held())
    }

    /// Takes back everything written in every folder, when commands are not confined: the sandbox was switched off.
    /// A folder that cannot be released stays listed, and is tried again at the next occasion.
    pub(crate) fn release_all(self: &Arc<Self>) {
        let (sidecar, folders) = {
            let held = self.held();
            let Some((sidecar, false)) = held.sidecar.clone() else {
                return;
            };
            let mut folders = self.marked_by(&held);
            folders.retain(|folder| {
                let key = parts(folder);
                !held.releasing.iter().any(|(other, _)| *other == key)
            });
            (sidecar, folders)
        };
        for folder in folders {
            self.release(Arc::clone(&sidecar), folder, Vec::new());
        }
    }

    /// Marks the folder that covers `folder` again, behind the command that was refused an access in it, unless that
    /// was done lately; the next commands there wait for it. Whether it started.
    pub(crate) fn again(self: &Arc<Self>, sidecar: Arc<dyn Folders>, folder: &Path) -> bool {
        let wanted = parts(folder);
        let (sender, receiver) = watch::channel(Mark::Waiting);
        let (key, folder, usage) = {
            let mut held = self.held();
            let Some((key, entry)) = held
                .folders
                .iter()
                .find(|(other, entry)| wanted.starts_with(other) && *entry.mark.borrow() == Mark::Ready)
                .map(|(key, entry)| (key.clone(), entry.clone()))
            else {
                return false;
            };
            if held.again.get(&key).is_some_and(|when| when.elapsed() < AGAIN_AFTER) {
                return false;
            }
            held.again.insert(key.clone(), Instant::now());
            let waiting = Entry {
                mark: receiver,
                ..entry.clone()
            };
            held.folders.insert(key.clone(), waiting);
            (key, entry.folder, entry.usage)
        };
        let preparations = Arc::clone(self);
        tokio::spawn(async move {
            match preparations.mark(&*sidecar, &folder, usage, true).await {
                Ok(()) => {
                    let _ = sender.send(Mark::Ready);
                }
                Err(error) => preparations.failed(&key, &sender, error.message().to_owned()),
            }
        });
        true
    }

    /// Takes the sidecar that releases folders from now on; `confining` says whether commands are confined by it.
    pub(crate) fn use_sidecar(&self, sidecar: Option<Arc<dyn Folders>>, confining: bool) {
        self.held().sidecar = sidecar.map(|sidecar| (sidecar, confining));
    }

    /// Whether `folder`, or one that holds it, is being prepared and commands still wait.
    pub(crate) fn preparing(&self, folder: &Path) -> bool {
        let wanted = parts(folder);
        self.held()
            .folders
            .iter()
            .any(|(held, entry)| wanted.starts_with(held) && *entry.mark.borrow() == Mark::Waiting)
    }

    /// Starts preparing `folder` unless it, or a folder that holds it, is prepared or being prepared; the channel says
    /// when commands may run there. A folder being released is prepared once that is done.
    pub(crate) fn start(
        self: &Arc<Self>,
        sidecar: Arc<dyn Folders>,
        folder: &Path,
        usage: Use,
    ) -> watch::Receiver<Mark> {
        let key = parts(folder);
        let (sender, receiver) = watch::channel(Mark::Waiting);
        let releasing: Vec<watch::Receiver<bool>> = {
            let mut held = self.held();
            // Marking would give the account an entry read before the refusal that comes from above (24.10).
            if held.refuses(&key) {
                let _ = sender.send(Mark::Failed(KEPT_OUT.to_owned()));
                return receiver;
            }
            let covering = held
                .folders
                .iter()
                .find(|(other, _)| key.starts_with(other))
                .map(|(_, entry)| entry.clone());
            // A folder commands work in keeps its mark, though it was first marked, or covered, by a grant.
            if usage == Use::Work
                && (covering.as_ref().is_some_and(|entry| entry.usage == Use::Granted)
                    || Self::read(&self.places)
                        .iter()
                        .any(|place| key.starts_with(&parts(place))))
            {
                Self::add(&held, &self.record, folder);
            }
            if let Some(entry) = covering {
                return entry.mark;
            }
            let entry = Entry {
                usage,
                folder: folder.to_path_buf(),
                mark: receiver.clone(),
            };
            held.folders.insert(key.clone(), entry);
            // Before anything is written there.
            self.list(&held, folder, false);
            held.releasing
                .iter()
                .filter(|(other, _)| key.starts_with(other) || other.starts_with(&key))
                .map(|(_, done)| done.clone())
                .collect()
        };
        let (preparations, folder) = (Arc::clone(self), folder.to_path_buf());
        tokio::spawn(async move {
            for mut done in releasing {
                let _ = done.wait_for(|done| *done).await;
            }
            let looked = match sidecar.ask("check", &folder).await {
                Ok(answer) if answer["state"] == "ready" => Ok(answer["prepared"] == true),
                Ok(answer) => Err(answer["reason"].as_str().unwrap_or("it cannot be used").to_owned()),
                Err(error) => Err(error.message().to_owned()),
            };
            let marked = match looked {
                Ok(marked) => marked,
                Err(why) => return preparations.failed(&key, &sender, why),
            };
            if marked && Self::read(&preparations.record).iter().any(|done| parts(done) == key) {
                let _ = sender.send(Mark::Ready);
                return;
            }
            if usage == Use::Work && !marked {
                // Found unmarked, it is no longer prepared to the end: cut short now, it goes on at the next launch.
                Self::remove(&preparations.held(), &preparations.record, &folder);
            }
            if usage == Use::Granted && !marked {
                // Before the mark is written, so that one the app does not live to finish is still taken back.
                let held = preparations.held();
                let kept = Self::read(&preparations.record)
                    .iter()
                    .any(|work| key.starts_with(&parts(work)));
                if !kept {
                    Self::add(&held, &preparations.places, &folder);
                }
            }
            // Found unmarked, nothing recorded as done there counts.
            match preparations.mark(&*sidecar, &folder, usage, !marked).await {
                Ok(()) => {
                    if usage == Use::Work {
                        Self::add(&preparations.held(), &preparations.record, &folder);
                    }
                    let _ = sender.send(Mark::Ready);
                }
                Err(error) => preparations.failed(&key, &sender, error.message().to_owned()),
            }
        });
        receiver
    }

    /// Forgets a preparation that failed, so that the next command or opening tries again, and says why.
    fn failed(&self, key: &[String], sender: &watch::Sender<Mark>, why: String) {
        self.held().folders.remove(key);
        let _ = sender.send(Mark::Failed(why));
    }

    /// Prepares a folder a tool of the person's writes to, so that commands can run that tool: made if it is not there,
    /// and never when it is a link, which preparing would follow (24.15). Its mark stays while the sandbox is on.
    pub(crate) fn tool(self: &Arc<Self>, sidecar: Arc<dyn Folders>, folder: &Path) {
        self.held().tools.push(parts(folder));
        if is_link(folder) || std::fs::create_dir_all(folder).is_err() {
            return;
        }
        // The preparation goes on by itself; a command meets the tool's own refusal if it failed.
        drop(self.start(sidecar, folder, Use::Work));
    }

    /// Takes the folders commands are kept out of from now on, and takes back what was marked in them, the account's
    /// entry included: until then it would still be read through that entry (24.10).
    pub(crate) fn keep_out(self: &Arc<Self>, refused: &[PathBuf]) {
        let (sidecar, folders) = {
            let mut held = self.held();
            held.refused = refused
                .iter()
                .map(|folder| parts(folder))
                .filter(|folder| !folder.is_empty())
                .collect();
            let Some((sidecar, true)) = held.sidecar.clone() else {
                return;
            };
            let mut folders = self.marked_by(&held);
            folders.retain(|folder| {
                let key = parts(folder);
                held.refuses(&key) && !held.releasing.iter().any(|(other, _)| *other == key)
            });
            (sidecar, folders)
        };
        for folder in folders {
            self.release(Arc::clone(&sidecar), folder, Vec::new());
        }
    }

    /// Takes back the marks of the granted folders that none of `live` covers: all of them when commands are not
    /// confined. Folders commands work in, and those still granted inside a released one, keep theirs.
    pub(crate) fn release_unused(self: &Arc<Self>, live: &[PathBuf]) {
        let mut releases = Vec::new();
        let sidecar = {
            let held = self.held();
            let Some((sidecar, confining)) = held.sidecar.clone() else {
                return;
            };
            let live: &[PathBuf] = if confining { live } else { &[] };
            // Those being prepared for work are not recorded yet, and are kept all the same.
            let mut work = Self::read(&self.record);
            work.extend(
                held.folders
                    .values()
                    .filter(|entry| entry.usage == Use::Work)
                    .map(|entry| entry.folder.clone()),
            );
            for place in Self::read(&self.places) {
                let key = parts(&place);
                if live.iter().any(|grant| key.starts_with(&parts(grant)))
                    || held.releasing.iter().any(|(other, _)| *other == key)
                {
                    continue;
                }
                if work.iter().any(|folder| key.starts_with(&parts(folder))) {
                    Self::remove(&held, &self.places, &place);
                    continue;
                }
                let inside = |folder: &&PathBuf| parts(folder).starts_with(&key);
                // What is granted inside stays marked, and is now a granted folder of its own.
                for grant in live.iter().filter(inside) {
                    Self::add(&held, &self.places, grant);
                }
                let mut kept: Vec<PathBuf> = Vec::new();
                for folder in work.iter().chain(live).filter(inside) {
                    if !kept.iter().any(|other| parts(other) == parts(folder)) {
                        kept.push(folder.clone());
                    }
                }
                releases.push((place, kept));
            }
            sidecar
        };
        for (place, kept) in releases {
            self.release(Arc::clone(&sidecar), place, kept);
        }
    }

    fn release(self: &Arc<Self>, sidecar: Arc<dyn Folders>, folder: PathBuf, kept: Vec<PathBuf>) {
        let key = parts(&folder);
        {
            let held = self.held();
            // A command made this folder of a tool a link: taking a mark back there would walk where it leads.
            if held.tools.contains(&key) && is_link(&folder) {
                Self::remove(&held, &self.record, &folder);
                let mut listed = self.read_listed();
                listed.retain(|one| parts(&one.folder) != key);
                self.write_listed(&held, &listed);
                return;
            }
        }
        let (sender, done) = watch::channel(false);
        let preparing: Vec<watch::Receiver<Mark>> = {
            let mut held = self.held();
            let kept: Vec<Vec<String>> = kept.iter().map(|folder| parts(folder)).collect();
            let gone =
                |other: &Vec<String>| other.starts_with(&key) && !kept.iter().any(|kept| other.starts_with(kept));
            let preparing = held
                .folders
                .iter()
                .filter(|(other, _)| gone(other))
                .map(|(_, entry)| entry.mark.clone())
                .collect();
            held.folders.retain(|other, _| !gone(other));
            held.again.retain(|other, _| !gone(other));
            held.releasing.push((key.clone(), done));
            preparing
        };
        let preparations = Arc::clone(self);
        tokio::spawn(async move {
            // A preparation still under way would mark again behind the release.
            for mut mark in preparing {
                let _ = mark.wait_for(|mark| *mark != Mark::Waiting).await;
            }
            let entry = preparations
                .read_listed()
                .iter()
                .any(|one| one.entry && parts(&one.folder) == key);
            // One that fails stays recorded, and is tried again at the next occasion.
            let released = sidecar.release(&folder, &kept, entry).await.is_ok();
            let mut held = preparations.held();
            if released {
                Self::remove(&held, &preparations.places, &folder);
                Self::remove(&held, &preparations.record, &folder);
                preparations.forget_parted(&held, &folder);
                let mut listed = preparations.read_listed();
                listed.retain(|one| parts(&one.folder) != key);
                preparations.write_listed(&held, &listed);
            }
            held.releasing.retain(|(other, _)| *other != key);
            drop(held);
            let _ = sender.send(true);
        });
    }
}

/// Whether `folder` is a symbolic link or, on Windows, a junction.
fn is_link(folder: &Path) -> bool {
    std::fs::symlink_metadata(folder).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

/// Waits until the folder `mark` speaks of is no longer being prepared, or `cancel`.
async fn wait(mut mark: watch::Receiver<Mark>, cancel: &CancellationToken) -> seshat_core_types::Result<Mark> {
    tokio::select! {
        // A preparation that ended without a word (the app is closing) does not hold the command back.
        mark = mark.wait_for(|mark| *mark != Mark::Waiting) => Ok(mark.map_or(Mark::Ready, |mark| mark.clone())),
        () = cancel.cancelled() => Err(Error::cancelled()),
    }
}

/// An executor whose commands wait for their folders to be prepared.
pub(crate) struct PreparedFirst {
    pub(crate) inner: Arc<dyn Executor>,
    pub(crate) preparations: Arc<Preparations>,
    pub(crate) sidecar: Arc<dyn Folders>,
}

impl Executor for PreparedFirst {
    fn execute<'a>(&'a self, command: &'a ProcessCommand, cancel: &'a CancellationToken) -> ExecFuture<'a> {
        Box::pin(async move {
            // A command let out needs no folder marked: it runs where the sandbox cannot work in the folder too.
            if command.is_unconfined() {
                let mut output = self.inner.execute(command, cancel).await?;
                self.say_limits(&mut output);
                return Ok(output);
            }
            // A working folder that could not be prepared is left to the command, which gets the sidecar's refusal.
            let work = self
                .preparations
                .start(Arc::clone(&self.sidecar), command.working_dir(), Use::Work);
            wait(work, cancel).await?;
            if self.sidecar.marks() {
                self.heavy_ready(command, cancel).await?;
            }
            // Listed, a folder inside a prepared one included: its files that run later are guarded for this command.
            {
                let held = self.preparations.held();
                self.preparations.list(&held, command.working_dir(), false);
                for folder in command.writable_folders() {
                    self.preparations.list(&held, folder, false);
                }
            }
            if command.writable_folders().is_empty() {
                let mut output = self.inner.execute(command, cancel).await?;
                self.say_limits(&mut output);
                self.after_a_refusal(command, &mut output);
                return Ok(output);
            }
            // A granted folder that cannot be prepared is left out, and said: the command does not fail for it.
            let (mut given, mut left) = (Vec::new(), Vec::new());
            for folder in command.writable_folders() {
                let mark = self.preparations.start(Arc::clone(&self.sidecar), folder, Use::Granted);
                match wait(mark, cancel).await? {
                    Mark::Failed(why) => left.push(format!("commands cannot write {}: {why}", folder.display())),
                    Mark::Ready | Mark::Waiting => given.push(folder.clone()),
                }
            }
            let command = command.clone().writable(given);
            let mut output = self.inner.execute(&command, cancel).await?;
            output.violations.extend(left);
            self.say_limits(&mut output);
            self.after_a_refusal(&command, &mut output);
            Ok(output)
        })
    }
}

impl PreparedFirst {
    /// Waits for the heavy folders `command` works in, or is given to write, to be prepared (23.10).
    async fn heavy_ready(&self, command: &ProcessCommand, cancel: &CancellationToken) -> seshat_core_types::Result<()> {
        loop {
            let heavy: Vec<PathBuf> = std::iter::once(command.working_dir())
                .chain(command.writable_folders().iter().map(PathBuf::as_path))
                .flat_map(|folder| self.preparations.holding(folder))
                .collect();
            let Some((mark, ours)) = self.preparations.needed(Arc::clone(&self.sidecar), heavy) else {
                return Ok(());
            };
            wait(mark, cancel).await?;
            if ours {
                return Ok(());
            }
        }
    }

    /// Says what the command met that cannot work here: on Windows (where folders are marked), and on Linux.
    fn say_limits(&self, output: &mut ProcessOutput) {
        if self.sidecar.marks() {
            output.violations.extend(crate::sandbox::sandbox_limits::met(output));
        } else if cfg!(target_os = "linux") {
            output
                .violations
                .extend(crate::sandbox::sandbox_limits::met_on_linux(output));
        }
    }

    /// When `command` failed on an access refusal where folders are marked, prepares the heavy folders it needs
    /// (23.10), or else marks its working folder again, and says to run it again: a file moved into a marked folder keeps
    /// no mark until then.
    fn after_a_refusal(&self, command: &ProcessCommand, output: &mut ProcessOutput) {
        if !self.sidecar.marks() || !refused_an_access(output) {
            return;
        }
        let elsewhere = refused_elsewhere(output, command.working_dir());
        let wanted = self.preparations.wanted_after(command.working_dir(), output, elsewhere);
        let names: Vec<String> = wanted.iter().map(|folder| folder.display().to_string()).collect();
        if self.preparations.needed(Arc::clone(&self.sidecar), wanted).is_some() {
            output.violations.push(format!(
                "an access was refused: these folders are being prepared: {}. Run the command again: it waits until \
                 that is done",
                names.join(", ")
            ));
            return;
        }
        if !elsewhere
            && self
                .preparations
                .again(Arc::clone(&self.sidecar), command.working_dir())
        {
            output.violations.push(
                "an access was refused: the working folder is being prepared again, in case a file moved into it had \
                 not been. If the refusal was about one of its files, run the command again. A file moved here from \
                 elsewhere may keep rights of its own: replace it with a copy of itself (copy it to a new name, then \
                 move the copy over it); for a folder, rename it aside and copy it back"
                    .to_owned(),
            );
        }
    }
}

/// Whether the lines that speak of a refusal name places, all of them outside `folder`: marking it again could change
/// nothing there, and saying so would mislead (24.6). A line that names no place, or one read from the folder, may speak
/// of the folder.
fn refused_elsewhere(output: &ProcessOutput, folder: &Path) -> bool {
    let folder = slashed(&folder.to_string_lossy());
    let mut elsewhere = false;
    for text in [&output.stderr, &output.stdout] {
        for line in text.lines().map(slashed).filter(|line| speaks_of_refusal(line)) {
            for start in drives(&line) {
                let rest = &line[start..];
                // The folder itself or inside it, and not a neighbour whose name begins with its own.
                let inside = rest.strip_prefix(folder.as_str()).is_some_and(|after| {
                    after
                        .chars()
                        .next()
                        .is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.'))
                });
                if inside {
                    return false;
                }
                elsewhere = true;
            }
            if names_from_the_folder(&line) {
                return false;
            }
        }
    }
    elsewhere
}

/// `text` in lower case with single forward slashes, a drive as Git Bash names it (`/c/x`) written `c:/x`, and the prefix
/// of Windows' long paths left out.
fn slashed(text: &str) -> String {
    let mut out = text.to_lowercase().replace('\\', "/");
    while out.contains("//") {
        out = out.replace("//", "/");
    }
    let out = out.replace("/?/", "");
    let chars: Vec<char> = out.chars().collect();
    let mut result = String::with_capacity(out.len());
    let mut at = 0;
    while at < chars.len() {
        let begins = at == 0 || matches!(chars[at - 1], ' ' | '\'' | '"' | '(' | '=');
        if begins
            && chars[at] == '/'
            && chars.get(at + 1).is_some_and(char::is_ascii_alphabetic)
            && chars.get(at + 2) == Some(&'/')
        {
            result.push(chars[at + 1]);
            result.push_str(":/");
            at += 3;
        } else {
            result.push(chars[at]);
            at += 1;
        }
    }
    result
}

/// Where a path of a drive begins in a line already [`slashed`]: a letter, a colon and a slash, not the end of a longer
/// word (as in `https:/`).
fn drives(line: &str) -> impl Iterator<Item = usize> + '_ {
    line.match_indices(":/").filter_map(|(colon, _)| {
        let mut before = line[..colon].chars().rev();
        let letter = before.next().filter(char::is_ascii_alphabetic)?;
        before
            .next()
            .is_none_or(|c| !c.is_alphanumeric())
            .then(|| colon - letter.len_utf8())
    })
}

/// Whether a line quotes a name that is not a path of a drive, which would be read from the working folder.
fn names_from_the_folder(line: &str) -> bool {
    ['\'', '"'].into_iter().any(|quote| {
        // An odd count is an apostrophe of the text (as in French), not a quotation.
        line.matches(quote).count() % 2 == 0
            && line
                .split(quote)
                .skip(1)
                .step_by(2)
                .any(|quoted| drives(quoted).next() != Some(0))
    })
}

/// Whether a line, in lower case, says an access was refused.
fn speaks_of_refusal(text: &str) -> bool {
    const SAID: [&str; 8] = [
        "permission denied",
        "access is denied",
        "access to the path",
        "eacces",
        "eperm",
        "os error 5",
        "unauthorizedaccess",
        "est refusé",
    ];
    // `cmd` says it with an accent its code page may lose.
    SAID.iter().any(|said| text.contains(said)) || (text.contains("acc") && text.contains("s refus"))
}

/// Whether a command ended in failure saying an access was refused, as the shells, Windows (in English and in French),
/// .NET, Node and Rust word it.
fn refused_an_access(output: &ProcessOutput) -> bool {
    if !matches!(output.outcome, Outcome::Exited { code: Some(code) } if code != 0) {
        return false;
    }
    [&output.stderr, &output.stdout]
        .into_iter()
        .any(|text| speaks_of_refusal(&text.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use seshat_core_types::{Error, ErrorKind};
    use seshat_model_api::CancellationToken;
    use seshat_tools_process::process::{ExecFuture, Executor, Outcome, ProcessCommand, ProcessOutput};
    use tokio::sync::Semaphore;

    use super::{FolderAnswer, Folders, Mark, Preparations, PreparedFirst, Use, refused_an_access, refused_elsewhere};

    /// A sidecar that says what it is told, records what it is asked, and finishes a preparation when allowed.
    struct Told {
        marked: bool,
        fails: bool,
        asked: Mutex<Vec<&'static str>>,
        released: Mutex<Vec<(PathBuf, Vec<PathBuf>)>>,
        /// The folders released with the account's entry.
        entries: Mutex<Vec<PathBuf>>,
        allowed: Semaphore,
        /// What `plan` answers: no heavy folder unless a test says so.
        plan: Mutex<serde_json::Value>,
        /// What was asked of which folder.
        about: Mutex<Vec<(&'static str, PathBuf)>>,
        /// A folder whose preparation fails.
        fails_on: Mutex<Option<PathBuf>>,
    }

    impl Told {
        fn new(marked: bool, fails: bool) -> Arc<Self> {
            Arc::new(Self {
                marked,
                fails,
                asked: Mutex::default(),
                released: Mutex::default(),
                entries: Mutex::default(),
                allowed: Semaphore::new(0),
                plan: Mutex::new(json!({"alone": [], "parts": [], "later": []})),
                about: Mutex::default(),
                fails_on: Mutex::default(),
            })
        }

        /// The folders `verb` was asked about.
        fn about(&self, verb: &str) -> Vec<PathBuf> {
            let about = self.about.lock().unwrap();
            about
                .iter()
                .filter(|(asked, _)| *asked == verb)
                .map(|(_, folder)| folder.clone())
                .collect()
        }

        /// Waits for a permit, not for ever: a test that gave too few fails instead of hanging.
        async fn wait_to_be_allowed(&self) -> seshat_core_types::Result<()> {
            let permit = tokio::time::timeout(std::time::Duration::from_secs(20), self.allowed.acquire()).await;
            permit
                .map_err(|_| Error::new(ErrorKind::Tool, "never allowed"))?
                .unwrap()
                .forget();
            Ok(())
        }

        fn asked(&self) -> Vec<&'static str> {
            self.asked.lock().unwrap().clone()
        }

        fn released(&self) -> Vec<(PathBuf, Vec<PathBuf>)> {
            self.released.lock().unwrap().clone()
        }
    }

    impl Folders for Told {
        fn ask<'a>(&'a self, verb: &'static str, folder: &'a Path) -> FolderAnswer<'a> {
            Box::pin(async move {
                self.asked.lock().unwrap().push(verb);
                self.about.lock().unwrap().push((verb, folder.to_path_buf()));
                if verb == "check" {
                    return Ok(json!({"state": "ready", "prepared": self.marked}));
                }
                if verb == "plan" {
                    return Ok(self.plan.lock().unwrap().clone());
                }
                self.wait_to_be_allowed().await?;
                if self.fails || self.fails_on.lock().unwrap().as_deref() == Some(folder) {
                    return Err(Error::new(ErrorKind::Tool, "no"));
                }
                // A folder named `foreign` needs the account's entry to be marked.
                let entry = folder.ends_with("foreign");
                Ok(json!({"state": "prepared", "entry": entry}))
            })
        }

        fn release<'a>(&'a self, folder: &'a Path, kept: &'a [PathBuf], entry: bool) -> FolderAnswer<'a> {
            Box::pin(async move {
                if entry {
                    self.entries.lock().unwrap().push(folder.to_path_buf());
                }
                self.released
                    .lock()
                    .unwrap()
                    .push((folder.to_path_buf(), kept.to_vec()));
                self.wait_to_be_allowed().await?;
                Ok(json!({"state": "released"}))
            })
        }

        fn marks(&self) -> bool {
            true
        }
    }

    /// Keeps the folders each command it ran could write.
    #[derive(Default)]
    struct Runs(Mutex<Vec<Vec<PathBuf>>>);

    impl Executor for Runs {
        fn execute<'a>(&'a self, command: &'a ProcessCommand, _cancel: &'a CancellationToken) -> ExecFuture<'a> {
            self.0.lock().unwrap().push(command.writable_folders().to_vec());
            Box::pin(async {
                Ok(ProcessOutput::new(
                    Outcome::Exited { code: Some(0) },
                    String::new(),
                    String::new(),
                ))
            })
        }
    }

    fn ended(mark: &Mark) -> bool {
        *mark != Mark::Waiting
    }

    /// The folders a record file lists.
    fn listed(file: &Path) -> Vec<PathBuf> {
        std::fs::read(file)
            .ok()
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
            .unwrap_or_default()
    }

    /// Preparations over `dir` that release with `sidecar`.
    fn confining(dir: &Path, sidecar: &Arc<Told>) -> Arc<Preparations> {
        let preparations = Arc::new(Preparations::new(dir.join("sandbox-prepared.json")));
        preparations.use_sidecar(Some(Arc::clone(sidecar) as _), true);
        preparations
    }

    async fn prepared(preparations: &Arc<Preparations>, sidecar: &Arc<Told>, folder: &Path, usage: Use) -> Mark {
        let mut mark = preparations.start(Arc::clone(sidecar) as _, folder, usage);
        mark.wait_for(ended).await.unwrap().clone()
    }

    /// Lets the spawned preparation go as far as it can.
    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    #[tokio::test]
    async fn commands_wait_for_one_preparation_and_a_folder_inside_it_shares_it() {
        let dir = tempfile::tempdir().unwrap();
        let preparations = Arc::new(Preparations::new(dir.path().join("prepared.json")));
        let sidecar = Told::new(false, false);
        let runs = Arc::new(Runs::default());
        let executor = Arc::new(PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        });
        let project = dir.path().join("project");
        let _first = preparations.start(Arc::clone(&sidecar) as _, &project, Use::Work);
        let commands: Vec<_> = [project.clone(), project.join("src")]
            .into_iter()
            .map(|folder| {
                let executor = Arc::clone(&executor);
                tokio::spawn(async move {
                    let command = ProcessCommand::new("x", &folder);
                    executor.execute(&command, &CancellationToken::new()).await
                })
            })
            .collect();
        settle().await;
        assert_eq!(
            runs.0.lock().unwrap().len(),
            0,
            "no command runs before its folder is prepared"
        );
        assert!(preparations.preparing(&project.join("src")));
        assert_eq!(sidecar.asked(), ["check", "plan", "prepare"]);

        // One that is cancelled while it waits runs nothing.
        let cancel = CancellationToken::new();
        cancel.cancel();
        let command = ProcessCommand::new("x", &project);
        let cancelled = executor.execute(&command, &cancel).await.unwrap_err();
        assert_eq!(cancelled.kind(), ErrorKind::Cancelled);

        sidecar.allowed.add_permits(1);
        for command in commands {
            command.await.unwrap().unwrap();
        }
        assert_eq!(runs.0.lock().unwrap().len(), 2);
        assert!(!preparations.preparing(&project));
        assert_eq!(sidecar.asked(), ["check", "plan", "prepare"], "once for all");
    }

    #[tokio::test]
    async fn a_folder_prepared_before_and_still_marked_makes_nobody_wait() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("prepared.json");
        let project = dir.path().join("project");
        // A first run of the app prepares it to the end.
        let first = Told::new(false, false);
        first.allowed.add_permits(1);
        let preparations = Arc::new(Preparations::new(record.clone()));
        let mut ready = preparations.start(Arc::clone(&first) as _, &project, Use::Work);
        ready.wait_for(ended).await.unwrap();

        // The next one lets commands go at once, and walks nothing (23.10).
        let next = Told::new(true, false);
        let preparations = Arc::new(Preparations::new(record.clone()));
        let mut ready = preparations.start(Arc::clone(&next) as _, &project, Use::Work);
        ready.wait_for(ended).await.unwrap();
        settle().await;
        assert_eq!(next.asked(), ["check"], "nothing is walked again");

        // Marked but never prepared to the end (the app closed half-way): waited for.
        let half = Told::new(true, false);
        let preparations = Arc::new(Preparations::new(dir.path().join("other.json")));
        let ready = preparations.start(Arc::clone(&half) as _, &project, Use::Work);
        settle().await;
        assert_eq!(*ready.borrow(), Mark::Waiting);
    }

    #[tokio::test]
    async fn a_preparation_that_fails_stops_no_command_and_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let preparations = Arc::new(Preparations::new(dir.path().join("prepared.json")));
        let sidecar = Told::new(false, true);
        sidecar.allowed.add_permits(2);
        let project = dir.path().join("project");
        for _ in 0..2 {
            let mut ready = preparations.start(Arc::clone(&sidecar) as _, &project, Use::Work);
            ready.wait_for(ended).await.unwrap();
        }
        assert_eq!(
            sidecar.asked(),
            ["check", "plan", "prepare", "check", "plan", "prepare"]
        );
        assert!(!dir.path().join("prepared.json").exists(), "nothing is recorded");
    }

    #[tokio::test]
    async fn a_granted_folder_is_marked_once_and_released_when_no_grant_covers_it() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(10);
        let preparations = confining(dir.path(), &sidecar);
        let places = dir.path().join("sandbox-places.json");
        let place = dir.path().join("place");
        let runs = Arc::new(Runs::default());
        let executor = PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let work = dir.path().join("work");
        let command = ProcessCommand::new("x", &work).writable([place.clone()]);
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert_eq!(runs.0.lock().unwrap()[0], std::slice::from_ref(&place));
        assert_eq!(listed(&places), std::slice::from_ref(&place), "marked for a grant");

        // Granted still, or a folder inside it: nothing is released.
        preparations.release_unused(std::slice::from_ref(&place));
        preparations.release_unused(&[dir.path().to_path_buf()]);
        settle().await;
        assert!(sidecar.released().is_empty());

        preparations.release_unused(&[]);
        settle().await;
        assert_eq!(sidecar.released(), [(place.clone(), Vec::new())]);
        assert!(listed(&places).is_empty());

        // Granted again: prepared again, not taken as still marked.
        let before = sidecar.asked().len();
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert_eq!(sidecar.asked()[before..], ["check", "prepare"]);
    }

    #[tokio::test]
    async fn a_folder_commands_work_in_is_never_released() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(20);
        let preparations = confining(dir.path(), &sidecar);
        let places = dir.path().join("sandbox-places.json");
        let outer = dir.path().join("outer");
        let (project, granted) = (outer.join("project"), outer.join("granted"));
        // A project, then a folder that holds it, granted: released, it leaves the project and what is granted inside.
        prepared(&preparations, &sidecar, &project, Use::Work).await;
        prepared(&preparations, &sidecar, &outer, Use::Granted).await;
        preparations.release_unused(std::slice::from_ref(&granted));
        settle().await;
        assert_eq!(
            sidecar.released(),
            [(outer.clone(), vec![project.clone(), granted.clone()])]
        );
        assert_eq!(
            listed(&places),
            std::slice::from_ref(&granted),
            "what stays marked is recorded"
        );
        // The project is still prepared: nobody asks about it again.
        let before = sidecar.asked().len();
        prepared(&preparations, &sidecar, &project, Use::Work).await;
        assert_eq!(sidecar.asked().len(), before);

        // A folder granted first and worked in afterwards stays marked.
        let later = dir.path().join("later");
        prepared(&preparations, &sidecar, &later, Use::Granted).await;
        prepared(&preparations, &sidecar, &later.join("sub"), Use::Work).await;
        preparations.release_unused(&[]);
        settle().await;
        let released: Vec<PathBuf> = sidecar.released().into_iter().map(|(folder, _)| folder).collect();
        assert_eq!(released, [outer, granted, later.clone()]);
        assert_eq!(sidecar.released()[2].1, [later.join("sub")]);

        // A folder already marked when granted is not the app's to unmark.
        let marked = Told::new(true, false);
        marked.allowed.add_permits(5);
        let preparations = confining(&dir.path().join("none"), &marked);
        prepared(&preparations, &marked, &dir.path().join("theirs"), Use::Granted).await;
        preparations.release_unused(&[]);
        settle().await;
        assert!(marked.released().is_empty());
    }

    #[tokio::test]
    async fn with_no_confinement_every_granted_folder_is_released_and_a_preparation_waits_for_a_release() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(2);
        let preparations = confining(dir.path(), &sidecar);
        let place = dir.path().join("place");
        prepared(&preparations, &sidecar, &place, Use::Granted).await;
        // The sandbox switched off: the grant stays, its mark does not.
        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), false);
        preparations.release_unused(std::slice::from_ref(&place));
        settle().await;
        assert_eq!(sidecar.released().len(), 1);
        // The release is not allowed to end yet: a preparation of the folder waits for it.
        sidecar.allowed.forget_permits(10);
        let mark = preparations.start(Arc::clone(&sidecar) as _, &place, Use::Granted);
        settle().await;
        assert_eq!(*mark.borrow(), Mark::Waiting);
    }

    #[tokio::test]
    async fn switched_off_the_sandbox_takes_back_every_folder_commands_were_given() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(20);
        let preparations = confining(dir.path(), &sidecar);
        let runs = Arc::new(Runs::default());
        let executor = PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let (work, foreign) = (dir.path().join("work"), dir.path().join("foreign"));
        let place = dir.path().join("place");
        let command = ProcessCommand::new("x", &work).writable([place.clone()]);
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        prepared(&preparations, &sidecar, &foreign, Use::Work).await;
        // A folder inside a prepared one: not prepared on its own, listed all the same.
        let inside = work.join("sub");
        let command = ProcessCommand::new("x", &inside);
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        let all = [foreign.clone(), place.clone(), work.clone(), inside.clone()];
        assert_eq!(preparations.marked(), all);

        // While commands are confined, nothing of it.
        preparations.release_all();
        settle().await;
        assert!(sidecar.released().is_empty());

        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), false);
        preparations.release_all();
        settle().await;
        let mut released: Vec<PathBuf> = sidecar.released().into_iter().map(|(folder, _)| folder).collect();
        released.sort();
        assert_eq!(released, all);
        assert_eq!(*sidecar.entries.lock().unwrap(), std::slice::from_ref(&foreign));
        assert!(preparations.marked().is_empty());
        assert!(listed(&dir.path().join("sandbox-prepared.json")).is_empty());

        // The next run of the app finds nothing to take back.
        let next = Told::new(false, false);
        let preparations = Arc::new(Preparations::new(dir.path().join("sandbox-prepared.json")));
        preparations.use_sidecar(Some(Arc::clone(&next) as _), false);
        preparations.release_all();
        settle().await;
        assert!(next.released().is_empty());
    }

    /// Fails every command, saying what it is told.
    struct Fails(&'static str);

    impl Executor for Fails {
        fn execute<'a>(&'a self, _command: &'a ProcessCommand, _cancel: &'a CancellationToken) -> ExecFuture<'a> {
            Box::pin(async {
                Ok(ProcessOutput::new(
                    Outcome::Exited { code: Some(1) },
                    String::new(),
                    self.0.to_owned(),
                ))
            })
        }
    }

    /// [`Told`] as a sidecar that marks no folder: Linux's.
    #[cfg(target_os = "linux")]
    struct Unmarking(Arc<Told>);

    #[cfg(target_os = "linux")]
    impl Folders for Unmarking {
        fn ask<'a>(&'a self, verb: &'static str, folder: &'a Path) -> FolderAnswer<'a> {
            self.0.ask(verb, folder)
        }

        fn release<'a>(&'a self, folder: &'a Path, kept: &'a [PathBuf], entry: bool) -> FolderAnswer<'a> {
            self.0.release(folder, kept, entry)
        }

        fn marks(&self) -> bool {
            false
        }
    }

    /// 23.8d: on Linux, a command that could not write Cargo's folder is told why.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_command_on_linux_that_cargo_could_not_write_for_is_told_so() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(1);
        let executor = PreparedFirst {
            inner: Arc::new(Fails(
                "error: failed to open `/home/a/.cargo/registry/cache/x.crate`\n  Permission denied (os error 13)",
            )),
            preparations: confining(dir.path(), &sidecar),
            sidecar: Arc::new(Unmarking(Arc::clone(&sidecar))),
        };
        let command = ProcessCommand::new("cargo build", dir.path().join("work"));
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert!(
            output.violations.len() == 1 && output.violations[0].contains("cargo fetch"),
            "{:?}",
            output.violations
        );
    }

    #[tokio::test]
    async fn a_command_refused_an_access_has_its_folder_marked_again_once_and_the_next_one_waits() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(1);
        let preparations = confining(dir.path(), &sidecar);
        let executor = PreparedFirst {
            inner: Arc::new(Fails("sh: x: Permission denied")),
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let work = dir.path().join("work");
        let command = ProcessCommand::new("x", &work);
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert!(
            output.violations.len() == 1 && output.violations[0].contains("run the command again"),
            "{:?}",
            output.violations
        );
        settle().await;
        assert_eq!(sidecar.asked(), ["check", "plan", "prepare", "plan", "prepare"]);
        assert!(preparations.preparing(&work), "the next command waits for it");
        sidecar.allowed.add_permits(1);
        // Not again for five minutes.
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert!(output.violations.is_empty(), "{:?}", output.violations);
        assert_eq!(sidecar.asked().len(), 5);
    }

    #[test]
    fn only_a_failure_that_speaks_of_a_refused_access_is_taken_for_one() {
        let output = |code, stderr: &str| {
            ProcessOutput::new(Outcome::Exited { code: Some(code) }, String::new(), stderr.to_owned())
        };
        for said in [
            "bash: out.txt: Permission denied",
            "Access is denied.",
            "npm ERR! code EPERM",
            "error: could not write (os error 5)",
            "L'accès au chemin « D:\\x » est refusé.",
            "Acc\u{fffd}s refus\u{fffd}.",
        ] {
            assert!(refused_an_access(&output(1, said)), "{said}");
            assert!(!refused_an_access(&output(0, said)), "{said}");
        }
        assert!(!refused_an_access(&output(1, "error: no such file")));
        assert!(!refused_an_access(&output(1, "the proposal was refused")));
    }

    #[test]
    fn a_refusal_that_names_places_all_elsewhere_is_not_the_folders() {
        let folder = Path::new(r"C:\Users\a\proj");
        let output = |text: &str| ProcessOutput::new(Outcome::Exited { code: Some(1) }, String::new(), text.to_owned());
        for elsewhere in [
            "touch: cannot touch '/c/Windows/x.txt': Permission denied",
            "bash: /d/other/x: Permission denied",
            "Set-Content : Access to the path 'C:\\Windows\\x' is denied.\n    + CategoryInfo : PermissionDenied: \
             (C:\\Windows\\x:String) [Set-Content], UnauthorizedAccessException\n    + FullyQualifiedErrorId : \
             GetContentWriterUnauthorizedAccessError",
            // Beside the folder, its name beginning the other's.
            "Error: EPERM: operation not permitted, open 'C:\\Users\\a\\proj-old\\x'",
            "PermissionError: [Errno 13] Permission denied: 'D:\\\\data\\\\x'",
            // A French message, whose apostrophe quotes nothing.
            "L'acc\u{e8}s au chemin \u{ab} D:\\autre\\x \u{bb} est refus\u{e9}.",
            // A line that speaks of no refusal says nothing of where one was.
            "reading C:\\Users\\a\\proj\\in.txt\ncp: cannot create regular file '/c/Windows/x': Permission denied",
        ] {
            assert!(refused_elsewhere(&output(elsewhere), folder), "{elsewhere}");
        }
        for maybe in [
            "bash: out.txt: Permission denied",
            "Access is denied.",
            "touch: cannot touch 'sub/a.txt': Permission denied",
            "touch: cannot touch '/c/Users/a/proj/a.txt': Permission denied",
            "EPERM: operation not permitted, open 'c:/users/A/Proj/node_modules/x'",
            "Access to the path 'C:\\Users\\a\\proj' is denied.",
            "L'acc\u{e8}s au chemin \u{ab} C:\\Users\\a\\proj\\x \u{bb} est refus\u{e9}.",
            // One of each: the folder may have its part.
            "bash: /c/Windows/x: Permission denied\nbash: /c/Users/a/proj/y: Permission denied",
            "cp: cannot create regular file '/c/Windows/x': Permission denied\nrm: cannot remove 'y': Permission denied",
            // An address is no path of a drive.
            "curl: (23) Failure writing output to https://example.com/x: Permission denied",
            // A path elsewhere in a line that speaks of no refusal.
            "writing /c/Windows/x\nbash: out.txt: Permission denied",
        ] {
            assert!(!refused_elsewhere(&output(maybe), folder), "{maybe}");
        }
        let long = Path::new(r"\\?\C:\Users\a\proj");
        assert!(!refused_elsewhere(
            &output("bash: /c/Users/a/proj/y: Permission denied"),
            long
        ));
    }

    #[tokio::test]
    async fn a_command_refused_elsewhere_is_told_nothing_and_its_folder_is_not_marked_again() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(5);
        let executor = PreparedFirst {
            inner: Arc::new(Fails("bash: /z/elsewhere/x: Permission denied")),
            preparations: confining(dir.path(), &sidecar),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let command = ProcessCommand::new("x", dir.path().join("work"));
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        settle().await;
        assert!(output.violations.is_empty(), "{:?}", output.violations);
        assert_eq!(sidecar.asked(), ["check", "plan", "prepare"]);
    }

    #[tokio::test]
    async fn nothing_is_prepared_in_a_refused_folder_and_what_was_is_taken_back() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(20);
        let preparations = confining(dir.path(), &sidecar);
        let held = dir.path().join("held");
        let (foreign, beside) = (held.join("foreign"), dir.path().join("held-beside"));
        for folder in [&foreign, &beside] {
            assert_eq!(prepared(&preparations, &sidecar, folder, Use::Work).await, Mark::Ready);
        }
        // Refused now, with what holds it: its mark and the entry marking added go, those of its neighbour stay.
        preparations.keep_out(std::slice::from_ref(&held));
        settle().await;
        assert_eq!(sidecar.released(), [(foreign.clone(), Vec::new())]);
        assert_eq!(*sidecar.entries.lock().unwrap(), std::slice::from_ref(&foreign));
        assert_eq!(preparations.marked(), std::slice::from_ref(&beside));

        // Nothing there is prepared, listed or asked about, by a preparation or by a command.
        let asked = sidecar.asked().len();
        for folder in [&held, &foreign, &held.join("other")] {
            let ended = prepared(&preparations, &sidecar, folder, Use::Work).await;
            assert!(
                matches!(&ended, Mark::Failed(why) if why.contains("kept out of reach")),
                "{ended:?}"
            );
        }
        let runs = Arc::new(Runs::default());
        let executor = PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let command = ProcessCommand::new("x", &foreign);
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        settle().await;
        assert_eq!(sidecar.asked().len(), asked);
        assert_eq!(preparations.marked(), std::slice::from_ref(&beside));
        // The command is the sandbox's to refuse.
        assert_eq!(runs.0.lock().unwrap().len(), 1);

        // An empty refusal refuses nothing; taken off the list, the folder is prepared again.
        preparations.keep_out(&[PathBuf::new()]);
        settle().await;
        assert_eq!(sidecar.released().len(), 1);
        assert_eq!(
            prepared(&preparations, &sidecar, &foreign, Use::Work).await,
            Mark::Ready
        );
    }

    #[tokio::test]
    async fn a_command_let_out_waits_for_no_folder() {
        let dir = tempfile::tempdir().unwrap();
        // A sidecar that would never finish a preparation.
        let sidecar = Told::new(false, false);
        let runs = Arc::new(Runs::default());
        let executor = PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: confining(dir.path(), &sidecar),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let command = ProcessCommand::new("x", dir.path()).unconfined();
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert_eq!(runs.0.lock().unwrap().len(), 1);
        assert!(sidecar.asked().is_empty(), "nothing is looked at or marked");
    }

    #[tokio::test]
    async fn a_granted_folder_that_cannot_be_prepared_is_left_out_of_the_command_and_said() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, true);
        sidecar.allowed.add_permits(5);
        let runs = Arc::new(Runs::default());
        let executor = PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: confining(dir.path(), &sidecar),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let place = dir.path().join("place");
        let command = ProcessCommand::new("x", dir.path().join("work")).writable([place.clone()]);
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert_eq!(runs.0.lock().unwrap()[0], Vec::<PathBuf>::new());
        assert_eq!(output.violations.len(), 1);
        assert!(
            output.violations[0].starts_with(&format!("commands cannot write {}: no", place.display())),
            "{:?}",
            output.violations
        );
    }
    /// Makes `link` lead to `folder`: a junction on Windows, which needs no right of its own.
    fn link_to(folder: &Path, link: &Path) {
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .args([link, folder])
                .output()
                .unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(folder, link).unwrap();
    }

    #[tokio::test]
    async fn a_tools_folder_is_made_and_prepared_but_never_followed_when_it_is_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        let preparations = confining(dir.path(), &sidecar);
        let locks = dir.path().join("locks");
        sidecar.allowed.add_permits(10);
        preparations.tool(Arc::clone(&sidecar) as _, &locks);
        settle().await;
        assert!(locks.is_dir(), "made before it is prepared");
        assert_eq!(sidecar.asked(), ["check", "plan", "prepare"]);
        assert_eq!(preparations.marked(), std::slice::from_ref(&locks));

        // A command made it a link: switching the sandbox off takes nothing back there, and forgets it.
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::remove_dir(&locks).unwrap();
        link_to(&elsewhere, &locks);
        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), false);
        preparations.release_all();
        settle().await;
        assert!(sidecar.released().is_empty(), "{:?}", sidecar.released());
        assert!(listed(&dir.path().join("sandbox-marked.json")).is_empty());

        // Nor is it prepared again while it is one.
        let next = Told::new(false, false);
        let preparations = confining(dir.path(), &next);
        preparations.tool(Arc::clone(&next) as _, &locks);
        settle().await;
        assert!(next.asked().is_empty(), "{:?}", next.asked());
    }

    #[tokio::test]
    async fn a_tools_folder_still_a_folder_is_taken_back_when_the_sandbox_is_switched_off() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        let preparations = confining(dir.path(), &sidecar);
        let locks = dir.path().join("locks");
        sidecar.allowed.add_permits(10);
        preparations.tool(Arc::clone(&sidecar) as _, &locks);
        settle().await;
        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), false);
        preparations.release_all();
        settle().await;
        assert_eq!(sidecar.released(), [(locks, Vec::new())]);
    }

    #[tokio::test]
    async fn a_command_refused_in_its_folder_is_told_how_to_replace_a_file_moved_there() {
        let dir = tempfile::tempdir().unwrap();
        let sidecar = Told::new(false, false);
        sidecar.allowed.add_permits(10);
        let preparations = confining(dir.path(), &sidecar);
        let executor = PreparedFirst {
            inner: Arc::new(Refuses) as _,
            preparations,
            sidecar: Arc::clone(&sidecar) as _,
        };
        let command = ProcessCommand::new("x", dir.path().join("project"));
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        let said = output.violations.join(" ");
        assert!(said.contains("replace it with a copy of itself"), "{said}");
        assert!(
            said.contains("for a folder, rename it aside and copy it back"),
            "{said}"
        );
    }

    /// A command refused a write in its folder.
    struct Refuses;

    impl Executor for Refuses {
        fn execute<'a>(&'a self, _: &'a ProcessCommand, _: &'a CancellationToken) -> ExecFuture<'a> {
            Box::pin(async {
                Ok(ProcessOutput::new(
                    Outcome::Exited { code: Some(1) },
                    String::new(),
                    "Access is denied.".to_owned(),
                ))
            })
        }
    }

    /// A project of two heavy folders, as the sidecar plans it (23.10), under `dir`.
    struct Staged {
        work: PathBuf,
        apps: PathBuf,
        src: PathBuf,
        web: PathBuf,
        target: PathBuf,
        modules: PathBuf,
    }

    impl Staged {
        fn new(dir: &Path) -> Self {
            let work = dir.join("work");
            let apps = work.join("apps");
            for heavy in [work.join("target"), apps.join("node_modules")] {
                std::fs::create_dir_all(heavy).unwrap();
            }
            Self {
                src: work.join("src"),
                web: apps.join("web"),
                target: work.join("target"),
                modules: apps.join("node_modules"),
                apps,
                work,
            }
        }

        fn told(&self, marked: bool) -> Arc<Told> {
            let sidecar = Told::new(marked, false);
            *sidecar.plan.lock().unwrap() = json!({
                "alone": [self.work, self.apps],
                "parts": [self.src, self.web],
                "later": [self.target, self.modules],
            });
            sidecar
        }
    }

    /// Commands that fail saying `says`, confined by `sidecar`.
    fn refused_with(preparations: &Arc<Preparations>, sidecar: &Arc<Told>, says: String) -> PreparedFirst {
        PreparedFirst {
            // Kept for the whole test.
            inner: Arc::new(Fails(String::leak(says))),
            preparations: Arc::clone(preparations),
            sidecar: Arc::clone(sidecar) as _,
        }
    }

    async fn refused(executor: &PreparedFirst, folder: &Path) -> String {
        let command = ProcessCommand::new("x", folder);
        let output = executor.execute(&command, &CancellationToken::new()).await.unwrap();
        output.violations.join("\n")
    }

    #[tokio::test]
    async fn a_folder_with_heavy_ones_lets_commands_start_without_them() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        let ready = prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        assert_eq!(ready, Mark::Ready);
        assert_eq!(
            sidecar.about("prepare-alone"),
            [project.work.clone(), project.apps.clone()]
        );
        assert_eq!(sidecar.about("prepare"), [project.src.clone(), project.web.clone()]);
        assert_eq!(
            preparations.holding(&project.target),
            std::slice::from_ref(&project.target)
        );
        assert_eq!(
            preparations.holding(&project.modules.join("a")),
            std::slice::from_ref(&project.modules)
        );
        assert!(preparations.holding(&project.web).is_empty());
        // What is inside the folder is taken back with it: not listed apart.
        assert_eq!(preparations.marked(), std::slice::from_ref(&project.work));

        // The next run of the app walks nothing, and the heavy folders still wait.
        let next = project.told(true);
        let preparations = confining(dir.path(), &next);
        prepared(&preparations, &next, &project.work, Use::Work).await;
        settle().await;
        assert_eq!(next.asked(), ["check"]);
        assert_eq!(
            preparations.holding(&project.target),
            std::slice::from_ref(&project.target)
        );
    }

    #[tokio::test]
    async fn a_preparation_cut_short_goes_on_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let first = project.told(false);
        // The folders by themselves and one part; the app closes during the second.
        first.allowed.add_permits(3);
        let preparations = confining(dir.path(), &first);
        let mark = preparations.start(Arc::clone(&first) as _, &project.work, Use::Work);
        settle().await;
        assert_eq!(*mark.borrow(), Mark::Waiting);

        // Marked in part, the folder is not taken as prepared; a heavy one known unfinished waits on, marked or not.
        let next = project.told(true);
        next.allowed.add_permits(3);
        let preparations = confining(dir.path(), &next);
        prepared(&preparations, &next, &project.work, Use::Work).await;
        assert_eq!(next.about("prepare"), std::slice::from_ref(&project.web));
        assert_eq!(
            preparations.holding(&project.target),
            std::slice::from_ref(&project.target)
        );

        // Never left waiting, one that carries the mark already waits for nothing.
        let other = Staged::new(&dir.path().join("other"));
        let marked = other.told(true);
        marked.allowed.add_permits(4);
        let preparations = confining(dir.path(), &marked);
        prepared(&preparations, &marked, &other.work, Use::Work).await;
        assert!(preparations.holding(&other.target).is_empty());
    }

    #[tokio::test]
    async fn a_granted_folder_is_prepared_whole() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(1);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Granted).await;
        assert_eq!(sidecar.asked(), ["check", "prepare"]);
    }

    #[tokio::test]
    async fn a_command_waits_for_the_heavy_folder_it_works_in_and_for_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        let runs = Arc::new(Runs::default());
        let executor = Arc::new(PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        });
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        // One in each heavy folder: the second waits for the first's preparation, then for its own.
        let commands: Vec<_> = [project.target.clone(), project.modules.join("a")]
            .into_iter()
            .map(|folder| {
                let executor = Arc::clone(&executor);
                tokio::spawn(async move {
                    let command = ProcessCommand::new("x", &folder);
                    executor.execute(&command, &CancellationToken::new()).await
                })
            })
            .collect();
        settle().await;
        assert!(runs.0.lock().unwrap().is_empty());
        assert!(preparations.preparing(&project.work), "said while they wait");
        sidecar.allowed.add_permits(1);
        settle().await;
        assert_eq!(runs.0.lock().unwrap().len(), 1);
        sidecar.allowed.add_permits(1);
        for command in commands {
            command.await.unwrap().unwrap();
        }
        assert_eq!(runs.0.lock().unwrap().len(), 2);
        let mut asked = sidecar.about("prepare")[2..].to_vec();
        asked.sort();
        assert_eq!(asked, [project.modules.clone(), project.target.clone()]);
        assert!(preparations.holding(&project.target).is_empty());
        assert!(!preparations.preparing(&project.work));

        // A command given to write one waits for it too.
        let other = Staged::new(&dir.path().join("other"));
        *sidecar.plan.lock().unwrap() = other.told(false).plan.lock().unwrap().clone();
        sidecar.allowed.add_permits(5);
        prepared(&preparations, &sidecar, &other.work, Use::Work).await;
        let command = ProcessCommand::new("x", &other.work).writable([other.modules.clone()]);
        executor.execute(&command, &CancellationToken::new()).await.unwrap();
        assert!(preparations.holding(&other.modules).is_empty());
        assert_eq!(preparations.holding(&other.target), std::slice::from_ref(&other.target));
    }

    #[tokio::test]
    async fn a_refused_command_has_the_heavy_folders_it_names_prepared() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;

        // Elsewhere: nothing of the project is touched.
        let windows = r"Access to the path 'C:\Windows\x' is denied.".to_owned();
        let executor = refused_with(&preparations, &sidecar, windows);
        assert_eq!(refused(&executor, &project.work).await, "");
        settle().await;
        assert_eq!(sidecar.about("prepare").len(), 2);

        let npm = format!(
            "npm error EPERM: operation not permitted, mkdir '{}'",
            project.modules.join("left").display()
        );
        let executor = refused_with(&preparations, &sidecar, npm);
        let said = refused(&executor, &project.work).await;
        assert!(
            said.contains("being prepared: ") && said.contains("node_modules"),
            "{said}"
        );
        assert!(!said.contains("target"), "{said}");
        settle().await;
        assert_eq!(sidecar.about("prepare")[2..], *std::slice::from_ref(&project.modules));
        assert!(preparations.preparing(&project.work), "the next command waits for it");
        sidecar.allowed.add_permits(1);
        settle().await;
        assert!(preparations.holding(&project.modules).is_empty());

        // Prepared, and named by its path: once more, and not again at once. The folder is then marked again.
        sidecar.allowed.add_permits(1);
        assert!(refused(&executor, &project.work).await.contains("node_modules"));
        settle().await;
        assert_eq!(sidecar.about("prepare")[3..], *std::slice::from_ref(&project.modules));
        sidecar.allowed.add_permits(4);
        let said = refused(&executor, &project.work).await;
        assert!(said.contains("the working folder is being prepared again"), "{said}");
        settle().await;
        // Its parts once more, the heavy folder left alone.
        assert_eq!(
            sidecar.about("prepare")[4..],
            [project.src.clone(), project.web.clone()]
        );
    }

    #[tokio::test]
    async fn a_refusal_that_names_no_folder_leaves_cargos_aside() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(5);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        let vague = "error: no rule for target x86_64: Access is denied.".to_owned();
        let executor = refused_with(&preparations, &sidecar, vague);
        refused(&executor, &project.work).await;
        settle().await;
        assert_eq!(sidecar.about("prepare")[2..], *std::slice::from_ref(&project.modules));
        assert_eq!(
            preparations.holding(&project.target),
            std::slice::from_ref(&project.target)
        );

        // Named from the working folder, it is the one prepared.
        sidecar.allowed.add_permits(1);
        let shell = "bash: target/debug/x: Permission denied".to_owned();
        let executor = refused_with(&preparations, &sidecar, shell);
        refused(&executor, &project.work).await;
        settle().await;
        assert_eq!(sidecar.about("prepare")[3..], *std::slice::from_ref(&project.target));
    }

    #[tokio::test]
    async fn cargos_build_folder_is_never_prepared() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        std::fs::write(project.work.join("Cargo.toml"), "[workspace]\n").unwrap();
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(10);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        // Still prepared in parts, which is what leaves it unmarked, and nothing waits for it.
        assert_eq!(sidecar.about("prepare"), [project.src.clone(), project.web.clone()]);
        assert!(preparations.holding(&project.target).is_empty());
        assert_eq!(
            preparations.holding(&project.modules),
            std::slice::from_ref(&project.modules)
        );
        let picked = |says: String| {
            let output = ProcessOutput::new(Outcome::Exited { code: Some(1) }, String::new(), says);
            preparations.wanted_after(&project.work, &output, false)
        };
        // Named, from the folder or by its path: nothing is prepared, nothing else in its place.
        assert!(picked("bash: target/debug/x: Permission denied".to_owned()).is_empty());
        let by_path = format!("bash: {}/x: Permission denied", project.target.display());
        assert!(picked(by_path).is_empty());
        assert_eq!(
            picked("Access is denied.".to_owned()),
            std::slice::from_ref(&project.modules)
        );
    }

    #[tokio::test]
    async fn cargos_build_folder_recorded_as_waiting_before_is_waited_for_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(10);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        assert_eq!(
            preparations.holding(&project.target),
            std::slice::from_ref(&project.target)
        );
        // Recorded as waiting before its manifest was there, as an earlier version did of every Cargo project.
        std::fs::write(project.work.join("Cargo.toml"), "[workspace]\n").unwrap();
        assert!(preparations.holding(&project.target).is_empty());
        let by_path = format!("bash: {}/x: Permission denied", project.target.display());
        let output = ProcessOutput::new(Outcome::Exited { code: Some(1) }, String::new(), by_path);
        assert!(preparations.wanted_after(&project.work, &output, false).is_empty());
    }

    #[tokio::test]
    async fn switched_off_nothing_of_a_folder_prepared_in_parts_stays() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        // A part where marking adds the account's entry; kept out, a part, and a folder with a heavy one in it.
        let (foreign, kept_out) = (project.work.join("foreign"), project.work.join("secret"));
        sidecar.plan.lock().unwrap()["parts"] = json!([foreign, kept_out]);
        sidecar.allowed.add_permits(2);
        let preparations = confining(dir.path(), &sidecar);
        preparations.keep_out(&[kept_out, project.apps.clone()]);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        assert_eq!(sidecar.about("prepare-alone"), std::slice::from_ref(&project.work));
        assert_eq!(sidecar.about("prepare"), std::slice::from_ref(&foreign));
        assert_eq!(sidecar.about("check")[1..], *std::slice::from_ref(&project.target));
        assert!(preparations.holding(&project.modules).is_empty());
        assert_eq!(preparations.marked(), [project.work.clone(), foreign.clone()]);

        sidecar.allowed.add_permits(2);
        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), false);
        preparations.release_all();
        settle().await;
        assert_eq!(*sidecar.entries.lock().unwrap(), std::slice::from_ref(&foreign));
        assert!(preparations.marked().is_empty());
        assert!(
            preparations.holding(&project.target).is_empty(),
            "nothing is remembered"
        );
    }

    #[tokio::test]
    async fn a_folder_found_unmarked_has_its_parts_done_again_and_one_with_nothing_heavy_left_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let first = project.told(false);
        first.allowed.add_permits(4);
        let preparations = confining(dir.path(), &first);
        prepared(&preparations, &first, &project.work, Use::Work).await;
        // The marks gone since, and the app closed again during the second part.
        let second = project.told(false);
        second.allowed.add_permits(3);
        let preparations = confining(dir.path(), &second);
        drop(preparations.start(Arc::clone(&second) as _, &project.work, Use::Work));
        settle().await;
        assert_eq!(second.about("prepare"), [project.src.clone(), project.web.clone()]);
        // Marked since, but not to the end: the part not done again is still to do.
        let third = project.told(true);
        third.allowed.add_permits(3);
        let preparations = confining(dir.path(), &third);
        prepared(&preparations, &third, &project.work, Use::Work).await;
        assert_eq!(third.about("prepare"), std::slice::from_ref(&project.web));

        // Its heavy folders gone, it is prepared whole and nothing of its parts is kept.
        let whole = Told::new(false, false);
        whole.allowed.add_permits(1);
        let preparations = confining(dir.path(), &whole);
        prepared(&preparations, &whole, &project.work, Use::Work).await;
        assert_eq!(whole.asked(), ["check", "plan", "prepare"]);
        assert!(preparations.holding(&project.target).is_empty());
    }

    #[tokio::test]
    async fn only_a_refusal_that_names_a_heavy_folder_picks_it() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        let picked = |says: String| {
            let output = ProcessOutput::new(Outcome::Exited { code: Some(1) }, String::new(), says);
            preparations.wanted_after(&project.work, &output, true)
        };
        // A refusal elsewhere that names none is nothing of the project's.
        for named in [
            "bash: node_modules/x: Permission denied",
            "mkdir: cannot create directory ‘node_modules’: Permission denied",
            "EPERM: operation not permitted, mkdir 'apps\\node_modules'",
            "error: node_modules: access is denied",
        ] {
            assert_eq!(
                picked(named.to_owned()),
                std::slice::from_ref(&project.modules),
                "{named}"
            );
        }
        for other in [
            "bash: my-node_modules/x: Permission denied",
            "bash: node_modules-old/x: Permission denied",
            "error: no target for x86_64: access is denied",
            "reading node_modules/x\naccess is denied",
        ] {
            assert!(picked(other.to_owned()).is_empty(), "{other}");
        }
        let beside = format!("bash: {}-old/x: Permission denied", project.modules.display());
        assert!(picked(beside).is_empty());
        // One removed since waits for nothing.
        std::fs::remove_dir(&project.target).unwrap();
        assert!(picked("bash: target/x: Permission denied".to_owned()).is_empty());
        // Prepared, it is picked by its path alone.
        sidecar.allowed.add_permits(1);
        let (mut mark, _) = preparations
            .needed(Arc::clone(&sidecar) as _, vec![project.modules.clone()])
            .unwrap();
        mark.wait_for(ended).await.unwrap();
        assert!(picked("bash: node_modules/x: Permission denied".to_owned()).is_empty());
        let by_path = format!("bash: {}/x: Permission denied", project.modules.display());
        assert_eq!(picked(by_path), std::slice::from_ref(&project.modules));
    }

    #[tokio::test]
    async fn a_heavy_folder_removed_since_is_not_picked_by_a_refusal_that_names_none() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        let vague = || {
            let says = "Access is denied.".to_owned();
            let output = ProcessOutput::new(Outcome::Exited { code: Some(1) }, String::new(), says);
            preparations.wanted_after(&project.work, &output, false)
        };
        assert_eq!(vague(), std::slice::from_ref(&project.modules));
        std::fs::remove_dir(&project.modules).unwrap();
        assert!(vague().is_empty());
        // Nor by one that names it by its path.
        let says = format!("bash: {}/x: Permission denied", project.modules.display());
        let output = ProcessOutput::new(Outcome::Exited { code: Some(1) }, String::new(), says);
        assert!(preparations.wanted_after(&project.work, &output, false).is_empty());
    }

    #[tokio::test]
    async fn a_command_that_meets_another_preparation_waits_for_it_and_then_for_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        let executor = Arc::new(PreparedFirst {
            inner: Arc::new(Runs::default()),
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        });
        // One is under way, as after a refused command: another asked for meanwhile is told it is not its own.
        let wanted = |folder: &PathBuf| preparations.needed(Arc::clone(&sidecar) as _, vec![folder.clone()]);
        assert!(wanted(&project.target).unwrap().1);
        assert!(!wanted(&project.modules).unwrap().1);
        let modules = project.modules.clone();
        let waiting = tokio::spawn(async move {
            let command = ProcessCommand::new("x", &modules);
            executor.heavy_ready(&command, &CancellationToken::new()).await
        });
        // It meets the one under way before that one ends.
        settle().await;
        sidecar.allowed.add_permits(1);
        settle().await;
        assert!(!waiting.is_finished(), "its own folder is still to prepare");
        sidecar.allowed.add_permits(1);
        waiting.await.unwrap().unwrap();
        assert_eq!(
            sidecar.about("prepare")[2..],
            [project.target.clone(), project.modules.clone()]
        );
    }

    #[tokio::test]
    async fn a_heavy_folder_that_cannot_be_prepared_waits_on_and_holds_no_command() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(10);
        *sidecar.fails_on.lock().unwrap() = Some(project.target.clone());
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        let runs = Arc::new(Runs::default());
        let executor = PreparedFirst {
            inner: Arc::clone(&runs) as _,
            preparations: Arc::clone(&preparations),
            sidecar: Arc::clone(&sidecar) as _,
        };
        let command = ProcessCommand::new("x", &project.target);
        let cancel = CancellationToken::new();
        let ran = tokio::time::timeout(std::time::Duration::from_secs(5), executor.execute(&command, &cancel));
        ran.await.expect("the command is not held").unwrap();
        assert_eq!(runs.0.lock().unwrap().len(), 1);
        assert_eq!(
            preparations.holding(&project.target),
            std::slice::from_ref(&project.target)
        );
    }

    #[tokio::test]
    async fn switched_off_while_heavy_folders_are_prepared_no_other_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        let project = Staged::new(dir.path());
        let sidecar = project.told(false);
        sidecar.allowed.add_permits(4);
        let preparations = confining(dir.path(), &sidecar);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        let wanted = vec![project.target.clone(), project.modules.clone()];
        let (mut mark, _) = preparations.needed(Arc::clone(&sidecar) as _, wanted).unwrap();
        settle().await;
        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), false);
        preparations.release_all();
        settle().await;
        assert!(sidecar.released().is_empty(), "behind the preparation under way");
        sidecar.allowed.add_permits(10);
        mark.wait_for(ended).await.unwrap();
        settle().await;
        assert_eq!(sidecar.about("prepare")[2..], *std::slice::from_ref(&project.target));
        assert_eq!(sidecar.released().len(), 1);

        // Refused since it was planned, a heavy folder is not prepared.
        preparations.use_sidecar(Some(Arc::clone(&sidecar) as _), true);
        prepared(&preparations, &sidecar, &project.work, Use::Work).await;
        preparations.keep_out(std::slice::from_ref(&project.target));
        let asked = sidecar.about("prepare").len();
        let (mut mark, _) = preparations
            .needed(Arc::clone(&sidecar) as _, vec![project.target.clone()])
            .unwrap();
        mark.wait_for(ended).await.unwrap();
        assert_eq!(sidecar.about("prepare").len(), asked);
    }
}
