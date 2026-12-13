//! A folder holding build output or dependencies, prepared in parts (23.10): the folder and those above such a folder
//! marked by themselves, the other folders whole, and then the commands start. Each heavy folder waits until a command
//! needs to write it. What is done is recorded as it goes, so that a preparation cut short goes on from there.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use seshat_tools_process::process::ProcessOutput;
use tokio::sync::watch;
use tokio::time::Instant;

use super::{AGAIN_AFTER, Entry, Folders, Held, Mark, Preparations, Use, parts, slashed, speaks_of_refusal};

/// A folder prepared in parts.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Parted {
    folder: PathBuf,
    /// The parts marked.
    #[serde(default)]
    done: Vec<PathBuf>,
    /// The heavy folders it holds.
    #[serde(default)]
    heavy: Vec<PathBuf>,
    /// Those of them left for when a command needs them.
    #[serde(default)]
    later: Vec<PathBuf>,
}

/// The folders an answer of the sidecar names in `field`.
fn named(answer: &Value, field: &str) -> Vec<PathBuf> {
    answer[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(PathBuf::from))
        .collect()
}

fn among(folders: &[PathBuf], folder: &Path) -> bool {
    let wanted = parts(folder);
    folders.iter().any(|other| parts(other) == wanted)
}

fn name_of(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Cargo's own build folder: a `target` beside a `Cargo.toml`. It is never prepared (23.11), even when a refusal
/// names it: confined builds go to a folder of the sandbox's own, and what the person builds there stays theirs to run.
fn cargos(folder: &Path) -> bool {
    name_of(folder) == "target"
        && folder
            .parent()
            .is_some_and(|parent| parent.join("Cargo.toml").is_file())
}

/// Whether the character may be part of a folder's name.
fn of_a_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Whether a line, as [`slashed`] writes it, names the folder of path `whole`, or one in it.
fn names_path(line: &str, whole: &str) -> bool {
    line.match_indices(whole)
        .any(|(at, _)| !line[at + whole.len()..].chars().next().is_some_and(of_a_name))
}

/// Whether a line names a folder `name` as a place: a part of a path, quoted, or what the message is about.
fn names_folder(line: &str, name: &str) -> bool {
    const AROUND: [char; 6] = ['/', '\'', '"', '`', '‘', '’'];
    line.match_indices(name).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + name.len()..].chars().next();
        !before.is_some_and(of_a_name)
            && !after.is_some_and(of_a_name)
            && (before.is_some_and(|c| AROUND.contains(&c)) || after.is_some_and(|c| c == ':' || AROUND.contains(&c)))
    })
}

impl Preparations {
    fn parted_file(&self) -> PathBuf {
        self.record.with_file_name("sandbox-parts.json")
    }

    fn read_parted(&self) -> Vec<Parted> {
        std::fs::read(self.parted_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_parted(&self, _held: &Held, all: &[Parted]) {
        if let Ok(bytes) = serde_json::to_vec_pretty(all) {
            let _ = std::fs::write(self.parted_file(), bytes);
        }
    }

    /// Changes the record of `folder`, made if there is none.
    fn change_parted(&self, folder: &Path, change: impl FnOnce(&mut Parted)) {
        let held = self.held();
        let mut all = self.read_parted();
        let key = parts(folder);
        let at = all.iter().position(|one| parts(&one.folder) == key).unwrap_or_else(|| {
            all.push(Parted {
                folder: folder.to_path_buf(),
                ..Parted::default()
            });
            all.len() - 1
        });
        change(&mut all[at]);
        self.write_parted(&held, &all);
    }

    /// Forgets what was recorded of `folder` and of the folders in it.
    pub(super) fn forget_parted(&self, held: &Held, folder: &Path) {
        let mut all = self.read_parted();
        let before = all.len();
        let key = parts(folder);
        all.retain(|one| !parts(&one.folder).starts_with(&key));
        if all.len() != before {
            self.write_parted(held, &all);
        }
    }

    /// Marks one folder with the sidecar's `verb`, and lists it when the account's entry was added there. One inside a
    /// listed folder is otherwise taken back with it.
    async fn mark_one(
        &self,
        sidecar: &dyn Folders,
        verb: &'static str,
        folder: &Path,
    ) -> seshat_core_types::Result<()> {
        if sidecar.ask(verb, folder).await?["entry"] == true {
            self.list(&self.held(), folder, true);
        }
        Ok(())
    }

    /// Marks `folder` for commands: whole, or in parts when commands work in it and it holds heavy folders. Unless
    /// `fresh`, the parts done before are left as they are.
    pub(super) async fn mark(
        &self,
        sidecar: &dyn Folders,
        folder: &Path,
        usage: Use,
        fresh: bool,
    ) -> seshat_core_types::Result<()> {
        // One the person granted is whole, so that taking the grant back takes back all of it.
        let plan = match usage {
            Use::Work => sidecar.ask("plan", folder).await?,
            Use::Granted => Value::Null,
        };
        let heavy = named(&plan, "later");
        if heavy.is_empty() {
            self.forget_parted(&self.held(), folder);
            return self.mark_one(sidecar, "prepare", folder).await;
        }
        let refused = |path: &Path| self.held().refuses(&parts(path));
        let key = parts(folder);
        let before = self
            .read_parted()
            .into_iter()
            .find(|one| parts(&one.folder) == key)
            .unwrap_or_default();
        let mut later = Vec::new();
        for path in heavy.iter().filter(|path| !refused(path)) {
            // One known unfinished waits on. Else one that carries the mark already, made in a marked folder or
            // prepared before, waits for nothing.
            if among(&before.later, path) || sidecar.ask("check", path).await?["prepared"] != true {
                later.push(path.clone());
            }
        }
        self.change_parted(folder, |parted| {
            if fresh {
                parted.done.clear();
            }
            parted.heavy = heavy;
            parted.later = later;
        });
        for path in named(&plan, "alone") {
            if !refused(&path) {
                self.mark_one(sidecar, "prepare-alone", &path).await?;
            }
        }
        for path in named(&plan, "parts") {
            if refused(&path) || (!fresh && among(&before.done, &path)) {
                continue;
            }
            self.mark_one(sidecar, "prepare", &path).await?;
            self.change_parted(folder, |parted| parted.done.push(path));
        }
        Ok(())
    }

    /// The heavy folders still waiting that are, or hold, `folder`.
    pub(super) fn holding(&self, folder: &Path) -> Vec<PathBuf> {
        let wanted = parts(folder);
        self.read_parted()
            .into_iter()
            .flat_map(|one| one.later)
            // One of Cargo's is recorded with the others, and nothing waits for it.
            .filter(|heavy| wanted.starts_with(&parts(heavy)) && !cargos(heavy))
            .collect()
    }

    /// The heavy folders to prepare for a command refused with `output` while working in `folder`: those a refusal
    /// names (one prepared already only by its path, and not twice in a short while), else, unless the refusal is
    /// `elsewhere`, those still waiting but any `target`. Never Cargo's: named, it is simply left as it is.
    pub(super) fn wanted_after(&self, folder: &Path, output: &ProcessOutput, elsewhere: bool) -> Vec<PathBuf> {
        let at = parts(folder);
        let (mut heavy, mut waiting) = (Vec::new(), Vec::new());
        for one in self.read_parted() {
            if at.starts_with(&parts(&one.folder)) {
                heavy.extend(one.heavy);
                waiting.extend(one.later);
            }
        }
        // One removed since is made again in a marked folder, whose mark it takes.
        heavy.retain(|path| path.is_dir());
        waiting.retain(|path| path.is_dir());
        let lines: Vec<String> = [&output.stderr, &output.stdout]
            .into_iter()
            .flat_map(|text| text.lines().map(slashed))
            .filter(|line| speaks_of_refusal(line))
            .collect();
        let spoken: Vec<&PathBuf> = heavy
            .iter()
            .filter(|path| {
                let (whole, name) = (slashed(&path.to_string_lossy()), name_of(path));
                let waits = among(&waiting, path);
                lines
                    .iter()
                    .any(|line| names_path(line, &whole) || (waits && names_folder(line, &name)))
            })
            .collect();
        if spoken.is_empty() {
            if elsewhere {
                return Vec::new();
            }
            waiting.retain(|path| name_of(path) != "target");
            return waiting;
        }
        let mut held = self.held();
        spoken
            .into_iter()
            .filter(|path| !cargos(path))
            .filter(|path| {
                if among(&waiting, path) {
                    return true;
                }
                let key = parts(path);
                if held.again.get(&key).is_some_and(|when| when.elapsed() < AGAIN_AFTER) {
                    return false;
                }
                held.again.insert(key, Instant::now());
                true
            })
            .cloned()
            .collect()
    }

    /// Prepares the heavy folders `wanted`, which a command needs; the commands of the folder that holds them wait for
    /// the channel. With it, whether it is this call's preparation: else one already under way is to be waited for first.
    /// `None` when there is nothing to prepare, or no prepared folder holds them.
    pub(super) fn needed(
        self: &Arc<Self>,
        sidecar: Arc<dyn Folders>,
        wanted: Vec<PathBuf>,
    ) -> Option<(watch::Receiver<Mark>, bool)> {
        let first = parts(wanted.first()?);
        let folder = self
            .read_parted()
            .into_iter()
            .find(|one| first.starts_with(&parts(&one.folder)))?
            .folder;
        let (sender, receiver) = watch::channel(Mark::Waiting);
        let key = {
            let mut held = self.held();
            let (key, entry) = held
                .folders
                .iter()
                .find(|(other, _)| first.starts_with(other))
                .map(|(key, entry)| (key.clone(), entry.clone()))?;
            if *entry.mark.borrow() != Mark::Ready {
                return Some((entry.mark, false));
            }
            let waiting = Entry {
                mark: receiver.clone(),
                ..entry
            };
            held.folders.insert(key.clone(), waiting);
            key
        };
        let preparations = Arc::clone(self);
        tokio::spawn(async move {
            for path in wanted {
                // Released meanwhile, nothing more is marked there.
                if !preparations.held().folders.contains_key(&key) {
                    break;
                }
                if preparations.held().refuses(&parts(&path)) {
                    continue;
                }
                if preparations.mark_one(&*sidecar, "prepare", &path).await.is_ok() {
                    preparations.change_parted(&folder, |parted| {
                        let marked = parts(&path);
                        parted.later.retain(|other| parts(other) != marked);
                    });
                }
            }
            // One that failed holds no command back: it still waits, for the next command that needs it.
            let _ = sender.send(Mark::Ready);
        });
        Some((receiver, true))
    }
}
