//! A project that is followed (25.5): an empty folder with no repository is given a local one (`git init`, no
//! commit), so that what is written in it shows. For a folder with files the host does nothing: the page proposes that
//! the person ask the agent to prepare it, and nothing is committed without their word. What commonly holds secrets is
//! listed in the new repository's `.git/info/exclude`. Nothing but `.git` is written, and no hook nor template runs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::CancellationToken;
use seshat_tools_process::process::{Outcome, ProcessCommand, ProcessOutput, run};

use crate::Host;

/// The longest a command may take.
const TIME: Duration = Duration::from_mins(1);

/// What commonly holds secrets, or is built or fetched: excluded from a repository the host makes.
const EXCLUDED: &str = "\
# Written by Seshat when it made this repository: what holds secrets, or is built or fetched.
.env
.env.*
!.env.example
!.env.sample
!.env.template
*.pem
*.key
*.p12
*.pfx
*.keystore
id_rsa
id_ecdsa
id_ed25519
.netrc
.npmrc
.pypirc
credentials.json
secrets.json
node_modules/
target/
.venv/
venv/
__pycache__/
.next/
.cache/
dist/
.DS_Store
Thumbs.db
desktop.ini
";
/// What the system leaves in a folder that holds nothing.
const LEFTOVERS: [&str; 3] = ["desktop.ini", ".DS_Store", "Thumbs.db"];

/// Why a folder is never followed by the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NotFollowed {
    /// `git` could not be run on this machine.
    NoGit,
    /// It is the person's own folder, or holds it.
    Home,
    /// It is a whole drive.
    DriveRoot,
    /// It belongs to the system.
    System,
    /// It is kept out of reach.
    KeptOut,
}

/// Whether a folder's changes are followed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Following {
    /// It is in a repository.
    Followed,
    /// It holds nothing: the host gives it a repository.
    Empty,
    /// It holds files and no repository: the person may have the agent prepare one.
    Unfollowed,
    /// It is not to be followed.
    Refused {
        /// Why.
        reason: NotFollowed,
    },
}

/// Why `folder` is a place never given a repository, `home` being the person's folder and `system` the system's.
fn forbidden(folder: &Path, home: Option<&Path>, system: &[PathBuf]) -> Option<NotFollowed> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let folder = real(folder);
    if folder.parent().is_none() {
        return Some(NotFollowed::DriveRoot);
    }
    if home.is_some_and(|home| real(home).starts_with(&folder)) {
        return Some(NotFollowed::Home);
    }
    system
        .iter()
        .any(|system| folder.starts_with(real(system)))
        .then_some(NotFollowed::System)
}

/// The folders of the system, on this machine.
fn system_folders() -> Vec<PathBuf> {
    if cfg!(windows) {
        ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect()
    } else {
        [
            "/bin", "/boot", "/dev", "/etc", "/lib", "/proc", "/sbin", "/sys", "/usr",
        ]
        .iter()
        .map(PathBuf::from)
        .collect()
    }
}

fn empty(folder: &Path) -> std::io::Result<bool> {
    for entry in std::fs::read_dir(folder)? {
        let name = entry?.file_name();
        if !LEFTOVERS.iter().any(|left| name.eq_ignore_ascii_case(left)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// One `git` command in `folder`, with no hook, no file watcher, and nothing asked of anyone.
async fn git(folder: &Path, args: &[&str], cancel: &CancellationToken) -> seshat_core_types::Result<ProcessOutput> {
    let command = ProcessCommand::new("git", folder)
        .args([
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args.iter().copied())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .timeout(TIME);
    let output = run(&command, cancel).await?;
    match output.outcome {
        Outcome::TimedOut => Err(failed("git took too long")),
        _ => Ok(output),
    }
}

fn failed(said: &str) -> Error {
    Error::new(ErrorKind::Tool, format!("the folder could not be followed: {said}"))
}

impl Host {
    /// Whether the changes of `folder` are followed, or can be. Nothing is written.
    ///
    /// # Errors
    /// `folder` is not a folder, it cannot be read, or `cancel`.
    pub async fn following(&self, folder: &Path, cancel: &CancellationToken) -> seshat_core_types::Result<Following> {
        if !folder.is_absolute() || !folder.is_dir() {
            return Err(Error::new(ErrorKind::InvalidInput, "this is not a folder"));
        }
        let refused = |reason| Ok(Following::Refused { reason });
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        if let Some(reason) = forbidden(folder, home.as_deref(), &system_folders()) {
            return refused(reason);
        }
        let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        if self
            .kept_out_of_changes()
            .iter()
            .any(|kept| real.starts_with(std::fs::canonicalize(kept).unwrap_or_else(|_| kept.clone())))
        {
            return refused(NotFollowed::KeptOut);
        }
        let asked = match git(folder, &["rev-parse", "--is-inside-work-tree"], cancel).await {
            Ok(output) => output,
            Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error),
            Err(_) => return refused(NotFollowed::NoGit),
        };
        if asked.success() {
            return Ok(Following::Followed);
        }
        if !asked.stderr.contains("not a git repository") {
            return Err(failed(asked.stderr.trim()));
        }
        let nothing = empty(folder)
            .map_err(|error| Error::new(ErrorKind::Storage, format!("the folder could not be read: {error}")))?;
        Ok(if nothing {
            Following::Empty
        } else {
            Following::Unfollowed
        })
    }

    /// Gives an empty `folder` a repository, with no commit. What the folder then is; any other is left as it is.
    ///
    /// # Errors
    /// As [`following`](Self::following), or `git` could not make the repository: what it had begun is removed.
    pub async fn follow(&self, folder: &Path, cancel: &CancellationToken) -> seshat_core_types::Result<Following> {
        let found = self.following(folder, cancel).await?;
        if found != Following::Empty {
            return Ok(found);
        }
        let made = folder.join(".git");
        if made.exists() {
            return Err(failed("it already holds a `.git` that is no repository"));
        }
        let result = make(folder, cancel).await;
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&made);
        }
        result.map(|()| Following::Followed)
    }

    /// Follows `folder` when it is empty, as a project just added: the person is asked nothing. A folder that cannot
    /// be followed is left as it is.
    pub async fn follow_if_empty(&self, folder: &Path, cancel: &CancellationToken) {
        // Following is a help: the project is added without it.
        let _ = self.follow(folder, cancel).await;
    }
}

async fn make(folder: &Path, cancel: &CancellationToken) -> seshat_core_types::Result<()> {
    let output = git(folder, &["init", "-q", "--template="], cancel).await?;
    if !output.success() {
        return Err(failed(output.stderr.trim()));
    }
    let info = folder.join(".git").join("info");
    std::fs::create_dir_all(&info)
        .and_then(|()| std::fs::write(info.join("exclude"), EXCLUDED))
        .map_err(|error| {
            Error::new(
                ErrorKind::Storage,
                format!("the exclusions could not be written: {error}"),
            )
        })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{NotFollowed, empty, forbidden};

    #[test]
    fn a_whole_drive_the_persons_folder_and_the_systems_are_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (home, system) = (root.join("people").join("me"), root.join("system"));
        for folder in [&home.join("work"), &system.join("inside")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let said = |folder: &Path| forbidden(folder, Some(&home), std::slice::from_ref(&system));
        assert_eq!(said(&home), Some(NotFollowed::Home));
        assert_eq!(said(&root.join("people")), Some(NotFollowed::Home));
        assert_eq!(said(&home.join("work")), None);
        assert_eq!(said(&system), Some(NotFollowed::System));
        assert_eq!(said(&system.join("inside")), Some(NotFollowed::System));
        let drive: PathBuf = root.ancestors().last().unwrap().to_path_buf();
        assert_eq!(said(&drive), Some(NotFollowed::DriveRoot));
    }

    #[test]
    fn a_folder_is_empty_with_nothing_but_what_the_system_leaves() {
        let dir = tempfile::tempdir().unwrap();
        assert!(empty(dir.path()).unwrap());
        std::fs::write(dir.path().join("Desktop.ini"), "").unwrap();
        std::fs::write(dir.path().join(".DS_Store"), "").unwrap();
        assert!(empty(dir.path()).unwrap());
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        assert!(!empty(dir.path()).unwrap());
    }
}
