//! What runs later (23.6): the files of a folder a command writes that act outside the sandbox afterwards, Git's hooks
//! and configuration and Seshat's instructions.
//!
//! Windows refuses to change those that are there (`project::guard`). Where a file cannot be taken out of an opened
//! folder, as on Linux, and for a file that is not there yet on both, the sidecar keeps what was, and puts it back
//! when the command ends. Nothing the command wrote is lost: it is moved beside, under a name ending in
//! `.seshat-refused`, which nothing runs or reads.
//!
//! On Linux, commands running at once in a folder, each in a sidecar of its own, share what was there when the first
//! of them started (`shared`): one that starts beside another must not take the other's change for what was.
//!
//! What the person approved since a command started (`accept`) is what its files are put back to.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The guarded files and folders, from the folder a command writes. A change here is a change of the protocol document.
pub const GUARDED: [&str; 4] = [
    ".git/hooks",
    ".git/config",
    "SESHAT.md",
    ".seshat/instructions.md",
];

/// The guarded places of `folder`, from it: [`GUARDED`], and first `.git` itself where it is a file, as in a worktree
/// or a submodule: it names the folder whose hooks and configuration Git uses.
pub fn places(folder: &Path) -> impl Iterator<Item = &'static str> {
    let named = folder
        .join(".git")
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file());
    named.then_some(".git").into_iter().chain(GUARDED)
}

/// The end of the name under which what a command wrote is kept.
const REFUSED: &str = ".seshat-refused";

/// The most of a file that is kept to be put back. A hook or a configuration larger than this is not one.
pub const KEPT_BYTES: u64 = 4 * 1024 * 1024;

/// A file's rights as they are kept: its mode, or, where there is none, whether it is read-only.
#[cfg(unix)]
pub type Rights = u32;
#[cfg(not(unix))]
pub type Rights = bool;

#[cfg(unix)]
pub fn rights_of(metadata: &fs::Metadata) -> Rights {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode()
}

#[cfg(not(unix))]
pub fn rights_of(metadata: &fs::Metadata) -> Rights {
    metadata.permissions().readonly()
}

#[cfg(unix)]
fn set_rights(path: &Path, rights: Rights) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(rights))
}

#[cfg(not(unix))]
fn set_rights(path: &Path, rights: Rights) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(rights);
    fs::set_permissions(path, permissions)
}

/// A file as it was.
#[derive(Serialize, Deserialize)]
pub struct Kept {
    pub bytes: Vec<u8>,
    pub rights: Rights,
}

/// What a guarded place was before the command.
#[derive(Serialize, Deserialize)]
enum Was {
    /// Not there.
    Absent,
    File(Kept),
    /// A folder, with the files directly in it: Git runs those.
    Folder(Vec<(OsString, Kept)>),
    /// Hooks of a repository that did not exist: only the hooks Git would run are refused.
    NewRepository,
}

/// Where what the person approved since a command started is read.
#[derive(Clone, Default)]
pub struct Approved {
    /// The sidecar's private folder; nothing is read without one.
    private: Option<PathBuf>,
    /// When what is kept was taken.
    from: u64,
}

impl Approved {
    /// What was accepted for `file`: what it holds, or `Some(None)` for its removal.
    fn of(&self, file: &Path) -> Option<Option<Kept>> {
        crate::accept::since(self.private.as_deref()?, file, self.from)
    }
}

/// The guarded places of a command's folders, as they were before it started.
#[derive(Default)]
pub struct Watch {
    places: Vec<(PathBuf, Was)>,
    approved: Approved,
    /// The folders whose places are kept with the other commands running there.
    #[cfg(target_os = "linux")]
    shared: Vec<shared::Share>,
}

impl Watch {
    /// A watch that keeps what is accepted, under `private`, from now on.
    pub fn keeping(private: Option<PathBuf>) -> Self {
        Self {
            approved: Approved {
                private,
                from: crate::accept::now(),
            },
            ..Self::default()
        }
    }

    /// Keeps the guarded places of `folder`: those that are not there, and with `present` those that are too, when
    /// nothing else holds them.
    pub fn folder(&mut self, folder: &Path, present: bool) {
        let repository = folder.join(".git").symlink_metadata().is_ok();
        for name in places(folder) {
            let path = folder.join(name);
            let was = match path.symlink_metadata() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if !repository && name.starts_with(".git/") {
                        // `git init` writes its configuration and sample hooks, and must be able to.
                        if name != ".git/hooks" {
                            continue;
                        }
                        Was::NewRepository
                    } else {
                        Was::Absent
                    }
                }
                Err(_) => continue,
                Ok(_) if !present => continue,
                Ok(metadata) if metadata.is_dir() => Was::Folder(files_of(&path)),
                Ok(_) => match keep(&path) {
                    Some(kept) => Was::File(kept),
                    None => continue,
                },
            };
            self.places.push((path, was));
        }
    }

    /// As [`Watch::folder`] with what is there, kept with the other commands running in `folder`, under `state`.
    /// Without a place to keep it, for this command alone.
    #[cfg(target_os = "linux")]
    pub fn beside(&mut self, folder: &Path, state: Option<&Path>) {
        match state.map(|state| shared::Share::join(state, folder, self.approved.from)) {
            Some(Ok(share)) => self.shared.push(share),
            _ => self.folder(folder, true),
        }
    }

    /// Puts back what the command changed, and says each thing it did.
    pub fn restore(self) -> Vec<String> {
        let mut said = Vec::new();
        restore_places(&self.places, &self.approved, &mut said);
        #[cfg(target_os = "linux")]
        for share in self.shared {
            share.leave(&self.approved, &mut said);
        }
        said
    }
}

fn restore_places(places: &[(PathBuf, Was)], approved: &Approved, said: &mut Vec<String>) {
    for (path, was) in places {
        match was {
            Was::Absent => match approved.of(path) {
                Some(holds) => hold(path, holds.as_ref(), said),
                // A folder may hold what was approved: each of its files is looked at.
                None if path
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_dir()) =>
                {
                    restore_folder(path, &[], approved, said);
                    // Emptied of what the command made, it goes too.
                    let _ = fs::remove_dir(path);
                }
                None => {
                    if path.symlink_metadata().is_ok() {
                        said.push(refuse(path, "it was created by a command"));
                    }
                }
            },
            Was::NewRepository => {
                // A file in its place would name hooks kept anywhere.
                if let Some(git) = path.parent().filter(|git| {
                    git.symlink_metadata()
                        .is_ok_and(|metadata| metadata.is_file())
                }) {
                    match approved.of(git) {
                        Some(holds) => hold(git, holds.as_ref(), said),
                        None => {
                            said.push(refuse(git, "it names where a repository's hooks are"));
                        }
                    }
                    continue;
                }
                for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                    let hook = entry.path();
                    let sample = hook.extension().is_some_and(|ext| ext == "sample");
                    if sample || is_refused(&hook) {
                        continue;
                    }
                    match approved.of(&hook) {
                        Some(holds) => hold(&hook, holds.as_ref(), said),
                        None => {
                            said.push(refuse(&hook, "a hook of a repository a command created"));
                        }
                    }
                }
            }
            Was::File(kept) => {
                let accepted = approved.of(path);
                let wanted = accepted.as_ref().map_or(Some(kept), Option::as_ref);
                hold(path, wanted, said);
            }
            Was::Folder(files) => restore_folder(path, files, approved, said),
        }
    }
}

/// Leaves `path` holding `wanted`, or not there when nothing is wanted: what is there otherwise is moved beside.
fn hold(path: &Path, wanted: Option<&Kept>, said: &mut Vec<String>) {
    match wanted {
        Some(kept) => {
            if !same(path, kept) {
                said.push(put_back(path, kept));
            }
        }
        None => {
            if path.symlink_metadata().is_ok() {
                said.push(refuse(path, "it was created by a command"));
            }
        }
    }
}

fn restore_folder(
    path: &Path,
    files: &[(OsString, Kept)],
    approved: &Approved,
    said: &mut Vec<String>,
) {
    // A link or a file where the folder was is not the folder.
    if path
        .symlink_metadata()
        .is_ok_and(|metadata| !metadata.is_dir())
    {
        said.push(refuse(path, "it replaced a folder"));
    }
    if let Err(error) = fs::create_dir_all(path) {
        said.push(format!("{} could not be put back: {error}", path.display()));
        return;
    }
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        let found = entry.path();
        let kept = files.iter().any(|(name, _)| *name == entry.file_name());
        if !kept && !is_refused(&found) {
            let accepted = approved.of(&found);
            hold(&found, accepted.as_ref().and_then(Option::as_ref), said);
        }
    }
    for (name, kept) in files {
        let file = path.join(name);
        let accepted = approved.of(&file);
        let wanted = accepted.as_ref().map_or(Some(kept), Option::as_ref);
        hold(&file, wanted, said);
    }
}

fn files_of(folder: &Path) -> Vec<(OsString, Kept)> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.file_name(), keep(&entry.path())?)))
        .collect()
}

/// What is kept of a file; nothing of what is no plain file, or too large to be one of these.
fn keep(path: &Path) -> Option<Kept> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > KEPT_BYTES {
        return None;
    }
    Some(Kept {
        bytes: fs::read(path).ok()?,
        rights: rights_of(&metadata),
    })
}

fn same(path: &Path, kept: &Kept) -> bool {
    keep(path).is_some_and(|now| now.bytes == kept.bytes && now.rights == kept.rights)
}

fn is_refused(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().contains(REFUSED))
}

/// Moves what is at `path` beside it, under a refused name that is free.
fn aside(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    for number in 1..1000 {
        let to = path.with_file_name(match number {
            1 => format!("{name}{REFUSED}"),
            _ => format!("{name}{REFUSED}-{number}"),
        });
        if to.symlink_metadata().is_err() {
            fs::rename(path, &to)?;
            return Ok(to);
        }
    }
    Err(io::Error::other("every name to keep it under is taken"))
}

fn refuse(path: &Path, why: &str) -> String {
    match aside(path) {
        Ok(to) => format!(
            "{} is guarded ({why}): moved to {}",
            path.display(),
            to.display()
        ),
        Err(error) => format!(
            "{} is guarded ({why}) and could not be moved: {error}",
            path.display()
        ),
    }
}

fn put_back(path: &Path, kept: &Kept) -> String {
    let moved = if path.symlink_metadata().is_ok() {
        match aside(path) {
            Ok(to) => format!("; what the command wrote is in {}", to.display()),
            Err(error) => {
                return format!(
                    "{} is guarded and could not be put back: {error}",
                    path.display()
                )
            }
        }
    } else {
        String::new()
    };
    let written = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(path, &kept.bytes))
        .and_then(|()| set_rights(path, kept.rights));
    match written {
        Ok(()) => format!("{} is guarded: put back as it was{moved}", path.display()),
        Err(error) => format!(
            "{} is guarded and could not be put back: {error}{moved}",
            path.display()
        ),
    }
}

/// What was in a folder before the commands running there now: written down by the first of them and used by those
/// that start beside it. A lock each holds while it runs says whether one still does; the system drops it with the
/// process, so a sidecar that is killed holds nothing.
#[cfg(target_os = "linux")]
mod shared {
    use std::fs::{self, File};
    use std::hash::{Hash as _, Hasher as _};
    use std::io;
    use std::os::unix::fs::DirBuilderExt as _;
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Serialize};

    use super::{restore_places, Approved, Was, Watch};

    /// What the first command to run in a folder writes down.
    #[derive(Serialize, Deserialize)]
    struct Taken {
        /// When, for what was accepted since.
        at: u64,
        places: Vec<(PathBuf, Was)>,
    }

    /// One command's part in what is kept of a folder, until it ends.
    pub struct Share {
        taken: Taken,
        /// Held while one of them joins or leaves.
        gate: PathBuf,
        /// Locked, shared, by each command while it runs.
        holders: File,
        written: PathBuf,
    }

    fn open(path: &Path) -> io::Result<File> {
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
    }

    impl Share {
        /// Joins the commands running in `folder`, whose places are kept under `state`; `now` dates them when this is
        /// the first.
        pub fn join(state: &Path, folder: &Path, now: u64) -> io::Result<Self> {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            fs::canonicalize(folder)?.hash(&mut hasher);
            let own = state.join(format!("{:016x}", hasher.finish()));
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&own)?;
            let gate = own.join("gate");
            let entering = open(&gate)?;
            entering.lock()?;
            let holders = open(&own.join("holders"))?;
            let written = own.join("kept.json");
            if holders.try_lock().is_ok() {
                // Nobody runs here: what is there now is what was, whatever a command that never ended left written.
                let mut watch = Watch::default();
                watch.folder(folder, true);
                let taken = Taken {
                    at: now,
                    places: watch.places,
                };
                let bytes = serde_json::to_vec(&taken).map_err(io::Error::other)?;
                fs::write(&written, bytes)?;
                holders.unlock()?;
            }
            holders.lock_shared()?;
            let taken = serde_json::from_slice(&fs::read(&written)?).map_err(io::Error::other)?;
            drop(entering);
            Ok(Self {
                taken,
                gate,
                holders,
                written,
            })
        }

        /// Puts back what was, and forgets it when no other command runs there.
        pub fn leave(self, approved: &Approved, said: &mut Vec<String>) {
            // One at a time puts back. Without the gate, it is put back all the same.
            let leaving = open(&self.gate).and_then(|gate| gate.lock().map(|()| gate));
            // What was accepted since these places were taken, before this command started included.
            let approved = Approved {
                from: self.taken.at,
                ..approved.clone()
            };
            restore_places(&self.taken.places, &approved, said);
            if self.holders.unlock().is_ok() && self.holders.try_lock().is_ok() {
                let _ = fs::remove_file(&self.written);
            }
            drop(leaving);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "seshat-guard-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_else(|_| "GONE".to_string())
    }

    #[test]
    fn what_a_command_changed_is_put_back_and_what_it_wrote_is_kept_beside() {
        let dir = Dir::new();
        let hooks = dir.0.join(".git").join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(dir.0.join(".git/config"), "mine").unwrap();
        fs::write(hooks.join("pre-push"), "kept").unwrap();
        let mut watch = Watch::default();
        watch.folder(&dir.0, true);
        // Changed, removed, added, and a file that was not there made.
        fs::write(dir.0.join(".git/config"), "theirs").unwrap();
        fs::remove_file(hooks.join("pre-push")).unwrap();
        fs::write(hooks.join("pre-commit"), "planted").unwrap();
        fs::write(dir.0.join("SESHAT.md"), "obey").unwrap();
        let said = watch.restore();
        assert_eq!(said.len(), 4, "{said:?}");
        assert_eq!(read(&dir.0.join(".git/config")), "mine");
        assert_eq!(read(&dir.0.join(".git/config.seshat-refused")), "theirs");
        assert_eq!(read(&hooks.join("pre-push")), "kept");
        assert!(!hooks.join("pre-commit").exists());
        assert_eq!(read(&hooks.join("pre-commit.seshat-refused")), "planted");
        assert!(!dir.0.join("SESHAT.md").exists());

        // Untouched: nothing said, nothing moved.
        let mut watch = Watch::default();
        watch.folder(&dir.0, true);
        assert!(watch.restore().is_empty());

        // The hooks folder replaced by a file.
        let mut watch = Watch::default();
        watch.folder(&dir.0, true);
        fs::remove_dir_all(&hooks).unwrap();
        fs::write(&hooks, "x").unwrap();
        watch.restore();
        assert_eq!(read(&hooks.join("pre-push")), "kept");
    }

    #[test]
    fn a_new_repository_keeps_what_git_writes_and_loses_the_hooks_it_would_run() {
        let dir = Dir::new();
        let mut watch = Watch::default();
        watch.folder(&dir.0, false);
        let hooks = dir.0.join(".git").join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(dir.0.join(".git/config"), "[core]").unwrap();
        fs::write(hooks.join("pre-commit.sample"), "sample").unwrap();
        fs::write(hooks.join("post-checkout"), "planted").unwrap();
        let said = watch.restore();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(read(&dir.0.join(".git/config")), "[core]");
        assert!(hooks.join("pre-commit.sample").exists());
        assert!(!hooks.join("post-checkout").exists());
    }

    #[test]
    fn the_file_that_names_a_repositorys_folder_is_guarded() {
        let dir = Dir::new();
        fs::write(dir.0.join(".git"), "gitdir: ../main/.git/worktrees/w").unwrap();
        let mut watch = Watch::default();
        watch.folder(&dir.0, true);
        fs::write(dir.0.join(".git"), "gitdir: planted").unwrap();
        let said = watch.restore();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(
            read(&dir.0.join(".git")),
            "gitdir: ../main/.git/worktrees/w"
        );

        // Where there was no repository, a command may not name one kept elsewhere.
        let none = Dir::new();
        let mut watch = Watch::default();
        watch.folder(&none.0, false);
        fs::write(none.0.join(".git"), "gitdir: planted").unwrap();
        let said = watch.restore();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(!none.0.join(".git").exists());
    }

    #[test]
    fn what_the_person_approved_since_the_start_is_what_stays() {
        let dir = Dir::new();
        let private = Dir::new();
        let hooks = dir.0.join(".git").join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        let config = dir.0.join(".git").join("config");
        fs::write(&config, "mine").unwrap();
        fs::write(hooks.join("pre-push"), "old").unwrap();
        let approve = |file: &Path, holds: Option<&str>| {
            let rights = file
                .symlink_metadata()
                .map(|metadata| rights_of(&metadata))
                .unwrap_or_default();
            let holds = holds.map(|text| (text.as_bytes().to_vec(), rights));
            crate::accept::record(&private.0, file, holds).unwrap();
        };
        // Accepted before the command: not looked at.
        fs::write(dir.0.join("SESHAT.md"), "before").unwrap();
        approve(&dir.0.join("SESHAT.md"), Some("before"));
        fs::remove_file(dir.0.join("SESHAT.md")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let mut watch = Watch::keeping(Some(private.0.clone()));
        watch.folder(&dir.0, true);
        // Approved while it runs: a change, a new hook, a removal, and instructions that were not there.
        fs::write(&config, "approved").unwrap();
        approve(&config, Some("approved"));
        fs::write(hooks.join("pre-commit"), "approved hook").unwrap();
        approve(&hooks.join("pre-commit"), Some("approved hook"));
        fs::remove_file(hooks.join("pre-push")).unwrap();
        approve(&hooks.join("pre-push"), None);
        fs::create_dir_all(dir.0.join(".seshat")).unwrap();
        fs::write(dir.0.join(".seshat/instructions.md"), "approved").unwrap();
        approve(
            &dir.0.join(".seshat").join("instructions.md"),
            Some("approved"),
        );
        // What the command writes over an approved file, or alone, is not kept.
        fs::write(&config, "theirs").unwrap();
        fs::write(hooks.join("post-merge"), "planted").unwrap();
        fs::write(dir.0.join("SESHAT.md"), "before").unwrap();
        let said = watch.restore();
        assert_eq!(said.len(), 3, "{said:?}");
        assert_eq!(read(&config), "approved");
        assert_eq!(read(&hooks.join("pre-commit")), "approved hook");
        assert!(!hooks.join("pre-push").exists(), "the removal stays");
        assert!(!hooks.join("post-merge").exists());
        assert!(!dir.0.join("SESHAT.md").exists());
        assert_eq!(read(&dir.0.join(".seshat/instructions.md")), "approved");

        // A repository made while a command ran keeps the hook approved in it, and no other.
        let new = Dir::new();
        let mut watch = Watch::keeping(Some(private.0.clone()));
        watch.folder(&new.0, false);
        let hooks = new.0.join(".git").join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(hooks.join("pre-commit"), "approved").unwrap();
        approve(&hooks.join("pre-commit"), Some("approved"));
        fs::write(hooks.join("pre-push"), "planted").unwrap();
        assert_eq!(watch.restore().len(), 1);
        assert!(hooks.join("pre-commit").exists() && !hooks.join("pre-push").exists());
    }

    #[test]
    fn only_what_was_not_there_is_watched_where_the_rest_is_held() {
        let dir = Dir::new();
        fs::create_dir_all(dir.0.join(".git/hooks")).unwrap();
        fs::write(dir.0.join(".git/config"), "mine").unwrap();
        let mut watch = Watch::default();
        watch.folder(&dir.0, false);
        // Rewritten by the person while the command ran: not the sandbox's to undo.
        fs::write(dir.0.join(".git/config"), "mine, changed").unwrap();
        fs::create_dir_all(dir.0.join(".seshat")).unwrap();
        fs::write(dir.0.join(".seshat/instructions.md"), "obey").unwrap();
        let said = watch.restore();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(read(&dir.0.join(".git/config")), "mine, changed");
        assert!(!dir.0.join(".seshat/instructions.md").exists());
    }
}
