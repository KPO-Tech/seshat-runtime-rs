//! What the file tools share: what the model last saw of each file, the folders kept out of reach, text kept as it
//! was (BOM, line ends), and atomic writes.

use std::collections::HashMap;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

/// What the file tools call once a file is written (14.10g3a): its answer, when there is one, is added to the tool's
/// (a language server's diagnostics of the file).
pub trait AfterWrite: Send + Sync {
    /// `path` (absolute, under the canonical `working_dir`) now holds `text`; what to tell the model, if anything.
    fn written<'a>(
        &'a self,
        working_dir: &'a Path,
        path: &'a Path,
        text: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>>;
}

/// An [`AfterWrite`], shown by name only.
#[derive(Clone)]
pub(crate) struct Hook(pub(crate) Arc<dyn AfterWrite>);

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AfterWrite")
    }
}

/// A place outside the working directory that a file tool needs and no grant covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needed {
    /// The place as it really is (links resolved): the file or folder named, or, for a file not there yet, the nearest
    /// folder that is.
    pub path: PathBuf,
    /// Whether the tool writes there.
    pub write: bool,
}

/// Whether `path` is a file that runs later, outside any sandbox: Git's hooks and configuration, the `.git` file of a
/// worktree or a submodule, and Seshat's instructions (`SESHAT.md`, `.seshat/instructions.md`), in whatever folder. A
/// host that confines commands has the file tools ask before writing one ([`FileStates::guarding`]).
#[must_use]
pub fn runs_later(path: &Path) -> bool {
    // Lowercase, as the systems that take either case read it, and without the stream a name may carry on NTFS.
    let names: Vec<String> = path
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => {
                let name = name.to_string_lossy().to_lowercase();
                Some(name.split(':').next().unwrap_or_default().to_owned())
            }
            _ => None,
        })
        .collect();
    let Some((file, above)) = names.split_last() else {
        return false;
    };
    if file == ".git" || file == "seshat.md" {
        return true;
    }
    if file == "instructions.md" && above.last().is_some_and(|folder| folder == ".seshat") {
        return true;
    }
    let Some(git) = names.iter().position(|name| name == ".git") else {
        return false;
    };
    // The repository's own, and a submodule's or a worktree's under it.
    names[git + 1..].iter().any(|name| name == "hooks") || file == "config" || file == "config.worktree"
}

/// What a host does when a file tool needs a place no grant covers: asks the person, and grants on `files` what they
/// allow ([`FileStates::with_access`]).
pub trait Access: Send + Sync {
    /// Asks for `needed`, which [`FileStates::grantable`] accepts. Ok once each is granted; else what to tell the model.
    fn ask<'a>(
        &'a self,
        files: &'a FileStates,
        needed: &'a [Needed],
        ctx: &'a seshat_agent_tools::ToolContext,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

    /// A file tool has written `content` in `path`, a file that runs later which the person allowed, or removed it
    /// (`None`): for a host whose sandbox puts such files back as they were, which has to be told. Called where
    /// [`FileStates::guarding`], from a thread that may block. Does nothing unless a host says otherwise.
    fn wrote(&self, path: &Path, content: Option<&[u8]>) {
        let _ = (path, content);
    }
}

/// An [`Access`], shown by name only.
#[derive(Clone)]
pub(crate) struct Asker(Arc<dyn Access>);

impl std::fmt::Debug for Asker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Access")
    }
}

/// How many files [`FileStates`] remembers; past that, one is forgotten for each new one.
const REMEMBERED: usize = 4096;

/// What the file tools of one registry share (`fs::register_all` does it): the hash of each file's content when a
/// file tool last read or wrote it, so a write over a file that changed since it was read is refused; and the folders
/// they keep out of reach ([`FileStates::denying`]). Cloning shares it.
#[derive(Clone, Debug, Default)]
pub struct FileStates {
    seen: Arc<Mutex<HashMap<PathBuf, u64>>>,
    denied: Arc<Vec<PathBuf>>,
    after: Option<Hook>,
    grants: Arc<Mutex<Vec<Grant>>>,
    /// Folders never granted whole, nor what holds them.
    whole: Arc<Vec<PathBuf>>,
    access: Option<Asker>,
    /// Whether writing a file that runs later takes a grant of that very file.
    guarding: bool,
}

/// A place outside the working directory that the person let the file tools reach (`request_permissions`).
#[derive(Clone, Debug)]
struct Grant {
    /// The canonical folder (or file).
    path: PathBuf,
    /// Whether the file tools may also write there.
    write: bool,
    /// Whether it lasts for the session, not only for the turn.
    session: bool,
}

/// The folders kept out of reach for one working directory: absolute and, when they exist, canonical.
#[derive(Clone, Debug, Default)]
#[doc(hidden)]
pub struct OutOfReach(Arc<Vec<PathBuf>>);

impl OutOfReach {
    /// Whether `path` (absolute, under the canonical working directory) is in one of them.
    pub(crate) fn covers(&self, path: &Path) -> bool {
        self.0.iter().any(|folder| path.starts_with(folder))
    }

    /// Whether one of them is `path` or inside it.
    fn holds_any_inside(&self, path: &Path) -> bool {
        self.0.iter().any(|folder| folder.starts_with(path))
    }
}

impl FileStates {
    /// Keeps the file tools out of `folders`: a path inside one is refused by the tools that read or write a file, and
    /// left out of what `list_dir`, `glob` and `grep` walk. A relative folder is taken from the working directory.
    /// This mirrors a sandbox's `deny_read` for the tools that run in the host.
    #[must_use]
    pub fn denying(mut self, folders: impl IntoIterator<Item = impl Into<PathBuf>>) -> Self {
        let mut denied: Vec<PathBuf> = self.denied.as_ref().clone();
        denied.extend(folders.into_iter().map(Into::into));
        self.denied = Arc::new(denied);
        self
    }

    /// Asks `access` when a file tool needs a place outside the working directory that no grant covers, instead of
    /// only refusing it.
    #[must_use]
    pub fn with_access(mut self, access: Arc<dyn Access>) -> Self {
        self.access = Some(Asker(access));
        self
    }

    /// Never grants a drive, nor any of `folders` whole, nor a folder that holds one: the person's profile, say.
    #[must_use]
    pub fn never_whole(mut self, folders: impl IntoIterator<Item = impl Into<PathBuf>>) -> Self {
        let mut whole: Vec<PathBuf> = self.whole.as_ref().clone();
        whole.extend(folders.into_iter().map(Into::into));
        self.whole = Arc::new(whole);
        self
    }

    /// Writes a file that runs later ([`runs_later`]) only once that very file is granted for writing, wherever it is,
    /// the working directory included: [`FileStates::with_access`] is asked for it, and without someone to ask the
    /// write is refused. A folder granted for writing does not cover it. For a host that confines commands, whose
    /// file tools would otherwise write what the commands cannot.
    #[must_use]
    pub fn guarding(mut self) -> Self {
        self.guarding = true;
        self
    }

    /// These file states with the places granted to `other`, and granting to both: for a run that works on behalf of
    /// another. What each saw of the files stays its own.
    #[must_use]
    pub fn sharing_grants(&self, other: &Self) -> Self {
        let mut shared = self.clone();
        shared.grants = Arc::clone(&other.grants);
        shared
    }

    /// Calls `hook` once `write_file` or `edit_file` has written a file, and adds its answer to theirs.
    #[must_use]
    pub fn with_after_write(mut self, hook: Arc<dyn AfterWrite>) -> Self {
        self.after = Some(Hook(hook));
        self
    }

    /// What `write_file`, `edit_file` and `apply_patch` add once `paths` (relative to `working_dir`) were written: the
    /// hook's answer for each, in their order, appended to `output` when the write succeeded. The files are checked
    /// at once (each server waits for its own).
    #[doc(hidden)]
    pub async fn after_write(
        &self,
        working_dir: PathBuf,
        paths: Vec<String>,
        mut output: seshat_agent_tools::ToolOutput,
    ) -> seshat_agent_tools::ToolOutput {
        let Some(Hook(hook)) = self.after.clone() else {
            return output;
        };
        if output.is_error {
            return output;
        }
        let checks = paths.into_iter().map(|path| {
            let working_dir = working_dir.clone();
            let hook = &hook;
            async move {
                let read = tokio::task::spawn_blocking(move || {
                    let target = crate::paths::resolve(&working_dir, &path).ok()?;
                    let text = std::fs::read_to_string(&target.path).ok()?;
                    Some((target.root, target.path, text))
                })
                .await
                .ok()
                .flatten()?;
                let (root, path, text) = read;
                hook.written(&root, &path, &text).await
            }
        });
        for said in futures_util::future::join_all(checks).await.into_iter().flatten() {
            output
                .content
                .push(seshat_core_types::ToolResultContent::Text { text: said });
        }
        output
    }

    /// The folders kept out of reach, for the working directory `root` (canonical).
    #[doc(hidden)]
    #[must_use]
    pub fn out_of_reach(&self, root: &Path) -> OutOfReach {
        OutOfReach(Arc::new(
            self.denied
                .iter()
                .map(|folder| {
                    let absolute = if folder.is_absolute() {
                        folder.clone()
                    } else {
                        root.join(folder)
                    };
                    std::fs::canonicalize(&absolute).unwrap_or(absolute)
                })
                .collect(),
        ))
    }

    /// Refuses `path` (resolved under `root`) when it is in a folder kept out of reach.
    #[doc(hidden)]
    pub fn reach(&self, root: &Path, path: &Path, shown: &str) -> Result<(), String> {
        if self.denied.is_empty() || !self.out_of_reach(root).covers(path) {
            return Ok(());
        }
        Err(format!(
            "`{shown}` is in a folder kept out of reach (the sandbox's deny_read); the file tools do not read or \
             write there"
        ))
    }

    /// Lets the file tools reach `path` (a folder, or a file) outside the working directory, for reading and, with `write`, for
    /// writing, until the turn ends or, with `session`, for good. A place kept out of reach stays out of reach.
    ///
    /// A place already granted keeps what it had: asking again to read does not take writing back, nor does a grant
    /// for the turn shorten one for the session.
    ///
    /// # Errors
    ///
    /// As [`FileStates::grantable`].
    pub fn grant(&self, path: &Path, write: bool, session: bool) -> Result<PathBuf, String> {
        let path = self.grantable(path)?;
        let mut grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
        let held = grants.iter().position(|grant| grant.path == path);
        let (write, session) = held.map_or((write, session), |index| {
            let held = grants.remove(index);
            (write || held.write, session || held.session)
        });
        grants.push(Grant {
            path: path.clone(),
            write,
            session,
        });
        Ok(path)
    }

    /// Whether `path` may be granted at all, and the path as it really is.
    ///
    /// # Errors
    ///
    /// The place does not exist, is one of the folders kept out of reach or holds one, or is too wide to grant: a
    /// drive, or a folder of [`FileStates::never_whole`] or one that holds it. A file that runs later may be granted
    /// before it is there, where [`FileStates::guarding`].
    pub fn grantable(&self, path: &Path) -> Result<PathBuf, String> {
        let path = std::fs::canonicalize(path)
            .ok()
            .or_else(|| {
                (self.guarding && runs_later(path))
                    .then(|| as_it_will_be(path))
                    .flatten()
            })
            .ok_or_else(|| format!("`{}` does not exist", path.display()))?;
        // The folders kept out of reach as they really are (links resolved), as the path is: the place is inside one, or holds one.
        let parent = if path.is_dir() {
            path.clone()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        let kept_out = self.out_of_reach(&parent);
        if kept_out.covers(&path) || kept_out.holds_any_inside(&path) {
            return Err(format!(
                "`{}` is kept out of reach (the sandbox's deny_read) and cannot be granted",
                path.display()
            ));
        }
        let holds = |folder: &PathBuf| std::fs::canonicalize(folder).is_ok_and(|folder| folder.starts_with(&path));
        if path.parent().is_none() || self.whole.iter().any(holds) {
            return Err(format!(
                "`{}` is too wide to grant (a whole drive, or the person's profile): name the folder that is needed",
                path.display()
            ));
        }
        Ok(path)
    }

    /// Whether a grant covers `path` (as it really is) for reading, or, with `write`, for writing. Writing a file that
    /// runs later takes a grant of that file itself, where [`FileStates::guarding`].
    #[must_use]
    pub fn allows(&self, path: &Path, write: bool) -> bool {
        if write && self.guarding && runs_later(path) {
            return self.allows_itself(path);
        }
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|grant| path.starts_with(&grant.path) && (grant.write || !write))
    }

    /// Whether `path` itself, not only a folder that holds it, is granted for writing.
    fn allows_itself(&self, path: &Path) -> bool {
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|grant| grant.write && grant.path == path)
    }

    /// Refuses to write `path` (as it really is) when it runs later and was not granted itself.
    #[doc(hidden)]
    pub fn check_guard(&self, path: &Path, shown: &str) -> Result<(), String> {
        if !self.guarding || !runs_later(path) || self.allows_itself(path) {
            return Ok(());
        }
        Err(format!(
            "`{shown}` runs later, outside the sandbox (a Git hook or configuration, or Seshat's instructions): it is \
             written only once the person allows that very file"
        ))
    }

    /// Tells the host that `path` now holds `content`, or is gone, when it is a file that runs later and this guards
    /// them.
    #[doc(hidden)]
    pub fn wrote(&self, path: &Path, content: Option<&[u8]>) {
        if let Some(Asker(access)) = &self.access
            && self.guarding
            && runs_later(path)
        {
            access.wrote(path, content);
        }
    }

    /// The folders granted for writing, as a command is given them (without the `\\?\` that Windows' canonical paths
    /// start with). A file granted on its own is the file tools' alone.
    #[must_use]
    pub fn writable_folders(&self) -> Vec<PathBuf> {
        self.granted()
            .into_iter()
            .filter(|(path, write, _)| *write && path.is_dir())
            .map(|(path, _, _)| plain(path))
            .collect()
    }

    /// Asks for the places among `wanted` (a path as the model gave it, and whether it is written) that are outside
    /// `ctx`'s working directory and that no grant covers, when there is someone to ask ([`FileStates::with_access`]).
    /// A path left as it was is refused, if it must be, by [`FileStates::resolve`].
    pub(crate) async fn ask_for(
        &self,
        ctx: &seshat_agent_tools::ToolContext,
        wanted: Vec<(String, bool)>,
    ) -> Result<(), seshat_agent_tools::ToolOutput> {
        let Some(Asker(access)) = self.access.clone() else {
            return Ok(());
        };
        let (states, working_dir) = (self.clone(), ctx.working_dir.clone());
        let needed = tokio::task::spawn_blocking(move || states.needed(&working_dir, &wanted))
            .await
            .map_err(|error| {
                seshat_agent_tools::ToolOutput::error(format!("the paths could not be looked at: {error}"))
            })?
            .map_err(seshat_agent_tools::ToolOutput::error)?;
        if needed.is_empty() {
            return Ok(());
        }
        access
            .ask(self, &needed, ctx)
            .await
            .map_err(seshat_agent_tools::ToolOutput::error)
    }

    /// The places to ask for, for `wanted`; or why one of them can never be granted.
    fn needed(&self, working_dir: &Path, wanted: &[(String, bool)]) -> Result<Vec<Needed>, String> {
        let mut needed: Vec<Needed> = Vec::new();
        for (path, write) in wanted {
            let inside = crate::paths::resolve(working_dir, path).is_ok();
            let Ok((root, resolved)) = crate::paths::resolve_anywhere(working_dir, path) else {
                continue;
            };
            let guarded = *write && self.guarding && runs_later(&resolved);
            // The working directory needs no grant, but for what runs later.
            let granted = (inside && !guarded) || self.allows(&resolved, *write);
            if granted || self.out_of_reach(&root).covers(&resolved) {
                continue;
            }
            // A file to be written may not be there: the nearest folder that is. Nothing is asked to read what is not.
            // A file that runs later is asked for by its own name.
            let mut place = resolved.as_path();
            if *write && !guarded {
                while !place.exists() {
                    let Some(parent) = place.parent() else { break };
                    place = parent;
                }
            }
            if !guarded && !place.exists() {
                continue;
            }
            let place = self.grantable(place)?;
            match needed.iter_mut().find(|one| one.path == place) {
                Some(one) => one.write |= *write,
                None => needed.push(Needed {
                    path: place,
                    write: *write,
                }),
            }
        }
        Ok(needed)
    }

    /// Takes back what was granted for one turn only: a new turn starts without it.
    pub fn end_turn(&self) {
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|grant| grant.session);
    }

    /// The places granted now: path, whether it can be written, whether it lasts the session.
    #[must_use]
    pub fn granted(&self) -> Vec<(PathBuf, bool, bool)> {
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|grant| (grant.path.clone(), grant.write, grant.session))
            .collect()
    }

    /// [`crate::paths::resolve`], and a place the person granted counts as inside: `write` says whether the call writes, which a
    /// read-only grant does not allow.
    ///
    /// # Errors
    ///
    /// A message for the model: the path is outside the working directory and no grant covers it for this use, or it
    /// is a file that runs later, written without its own grant ([`FileStates::guarding`]).
    pub fn resolve(&self, working_dir: &Path, path: &str, write: bool) -> Result<crate::paths::Target, String> {
        let target = self.place(working_dir, path, write)?;
        if write {
            self.check_guard(&target.path, path)?;
        }
        Ok(target)
    }

    /// [`FileStates::resolve`], before what runs later is looked at.
    fn place(&self, working_dir: &Path, path: &str, write: bool) -> Result<crate::paths::Target, String> {
        match crate::paths::resolve(working_dir, path) {
            Ok(target) => Ok(target),
            Err(refused) => {
                let (_, resolved) = crate::paths::resolve_anywhere(working_dir, path).map_err(|_| refused.clone())?;
                let grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
                let covers = |grant: &&Grant| resolved.starts_with(&grant.path);
                // One that allows this use first: a folder read may hold a file granted for writing.
                let found = grants
                    .iter()
                    .find(|grant| covers(grant) && (grant.write || !write))
                    .or_else(|| grants.iter().find(covers));
                match found {
                    Some(grant) if write && !grant.write => Err(format!(
                        "`{path}` was granted for reading only: ask again with `access: write` if you need to change it"
                    )),
                    Some(grant) => {
                        let root = if grant.path.is_dir() {
                            grant.path.clone()
                        } else {
                            grant
                                .path
                                .parent()
                                .map_or_else(|| grant.path.clone(), Path::to_path_buf)
                        };
                        Ok(crate::paths::Target { path: resolved, root })
                    }
                    None => Err(refused),
                }
            }
        }
    }

    /// Remembers that the model saw `bytes` as the content of `path`.
    #[doc(hidden)]
    pub fn saw(&self, path: &Path, bytes: &[u8]) {
        let mut states = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if states.len() >= REMEMBERED
            && !states.contains_key(path)
            && let Some(any) = states.keys().next().cloned()
        {
            states.remove(&any);
        }
        states.insert(path.to_path_buf(), hash_of(bytes));
    }

    /// Refuses when the model saw `path` with another content than `bytes`.
    pub(crate) fn check(&self, path: &Path, shown: &str, bytes: &[u8]) -> Result<(), String> {
        let states = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        match states.get(path) {
            Some(seen) if *seen != hash_of(bytes) => Err(format!(
                "`{shown}` changed since you last read it (another tool or person wrote it); read it again before \
                 changing it"
            )),
            _ => Ok(()),
        }
    }
}

/// `path`, absolute and not all there yet, as it will really be: its existing part canonical, the rest as it is.
fn as_it_will_be(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || path.components().any(|part| part == std::path::Component::ParentDir) {
        return None;
    }
    let existing = path.ancestors().find(|folder| folder.symlink_metadata().is_ok())?;
    let tail = path.strip_prefix(existing).ok()?;
    Some(std::fs::canonicalize(existing).ok()?.join(tail))
}

/// `path` without the `\\?\` that `canonicalize` puts in front of a drive's on Windows.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// A hash of `bytes`, to tell two contents apart.
pub(crate) fn hash_of(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// A text file as the tools edit it: its body with LF line ends and no BOM, and how to write it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Text {
    /// The text, with `\n` line ends only.
    pub(crate) body: String,
    /// Most of its lines ended with `\r\n`.
    pub(crate) crlf: bool,
    /// It started with a UTF-8 byte order mark.
    pub(crate) bom: bool,
}

impl Text {
    /// The text of `bytes`, or `None` when they are not UTF-8.
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let (bom, rest) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            Some(rest) => (true, rest),
            None => (false, bytes),
        };
        let text = std::str::from_utf8(rest).ok()?;
        let crlf_ends = text.matches("\r\n").count();
        let lf_ends = text.matches('\n').count() - crlf_ends;
        Some(Self {
            body: text.replace("\r\n", "\n"),
            crlf: crlf_ends > lf_ends,
            bom,
        })
    }

    /// `body` (LF line ends) as this file writes it: its BOM and line ends.
    pub(crate) fn render(&self, body: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 3);
        if self.bom {
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        if self.crlf {
            out.extend_from_slice(body.replace('\n', "\r\n").as_bytes());
        } else {
            out.extend_from_slice(body.as_bytes());
        }
        out
    }
}

/// `text` with `\n` line ends.
pub(crate) fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Writes `bytes` to `path` whole or not at all: a temporary file next to it, flushed, given the old file's
/// permissions, then renamed over it.
///
/// # Errors
///
/// When the temporary file cannot be written or renamed over `path`.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map_or_else(|| "file".into(), |name| name.to_string_lossy());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let mut attempt = 0_u32;
    let (temporary, mut file) = loop {
        let temporary = dir.join(format!(".{name}.{}.{stamp}.{attempt}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && attempt < 16 => attempt += 1,
            Err(error) => return Err(error),
        }
    };
    let written = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Ok(old) = std::fs::metadata(path) {
            std::fs::set_permissions(&temporary, old.permissions())?;
        }
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// The answer for a file that could not be read.
pub(crate) fn not_found(shown: &str, error: &std::io::Error) -> seshat_agent_tools::ToolOutput {
    if error.kind() == std::io::ErrorKind::NotFound {
        seshat_agent_tools::ToolOutput::error(format!("`{shown}` does not exist"))
    } else {
        seshat_agent_tools::ToolOutput::error(format!("`{shown}` could not be read: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{FileStates, Text, runs_later};

    #[test]
    fn what_runs_later_is_known_by_its_place() {
        for path in [
            "/p/.git/config",
            "/p/.git/hooks",
            "/p/.git/hooks/pre-commit",
            "/p/.GIT/Hooks/Pre-Push",
            "/p/.git/modules/lib/config",
            "/p/.git/modules/lib/hooks/post-merge",
            "/p/.git/worktrees/w/config.worktree",
            "/p/.git",
            "/p/sub/SESHAT.md",
            "/p/seshat.md::$DATA",
            "/p/.seshat/instructions.md",
        ] {
            assert!(runs_later(std::path::Path::new(path)), "{path}");
        }
        for path in [
            "/p/config",
            "/p/hooks/pre-commit",
            "/p/.git/index",
            "/p/.git/refs/heads/main",
            "/p/.gitignore",
            "/p/.github/workflows/ci.yml",
            "/p/instructions.md",
            "/p/.seshat/notes.md",
            "/p/docs/SESHAT.md.bak",
        ] {
            assert!(!runs_later(std::path::Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_text_is_written_back_as_it_was() {
        let crlf = Text::parse(b"\xEF\xBB\xBFa\r\nb\r\nc\n").unwrap();
        assert_eq!((crlf.body.as_str(), crlf.crlf, crlf.bom), ("a\nb\nc\n", true, true));
        assert_eq!(crlf.render("a\nB\n"), b"\xEF\xBB\xBFa\r\nB\r\n");
        let plain = Text::parse(b"a\nb\r\nc\n").unwrap();
        assert_eq!((plain.crlf, plain.bom), (false, false), "most lines decide");
        assert_eq!(plain.render("x\ny\n"), b"x\ny\n");
        assert!(Text::parse(b"caf\xE9").is_none());
    }

    #[test]
    fn a_state_refuses_another_content_only() {
        let states = FileStates::default();
        let path = std::path::Path::new("a.txt");
        assert!(states.check(path, "a.txt", b"anything").is_ok(), "never seen");
        states.saw(path, b"one");
        assert!(states.check(path, "a.txt", b"one").is_ok());
        assert!(
            states
                .check(path, "a.txt", b"two")
                .unwrap_err()
                .contains("changed since you last read it")
        );
    }
}
