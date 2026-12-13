//! What the person approved (23.6b): the runtime says what a guarded file holds once it has written it for them, and a
//! command that ends keeps that instead of what was when it started.
//!
//! It is written down where a confined command cannot write: on Windows at the person's integrity, which a command is
//! below; on Linux outside every folder its rules open.

use std::fs;
use std::hash::{Hash as _, Hasher as _};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::guard::{Kept, Rights};

/// Where the sidecar writes what commands must not, if this account has such a place.
pub fn private() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(windows) {
        return Some(set("LOCALAPPDATA")?.join("Seshat").join("sandboxd"));
    }
    let base = set("XDG_RUNTIME_DIR")
        .or_else(|| set("HOME").map(|home| home.join(".local").join("state")))?;
    Some(base.join("seshat-sandboxd"))
}

/// Now, as the times written down are compared.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        })
}

#[derive(Serialize, Deserialize)]
struct Written {
    /// The file, as [`name`] writes it.
    file: String,
    at: u64,
    /// What it holds; nothing when it was removed.
    holds: Option<Kept>,
}

/// `file` however it was spelt: its existing part as it really is, in one case where the system takes either.
fn name(file: &Path) -> String {
    let existing = file
        .ancestors()
        .skip(1)
        .find(|folder| folder.symlink_metadata().is_ok());
    let real = existing
        .and_then(|folder| {
            Some(
                fs::canonicalize(folder)
                    .ok()?
                    .join(file.strip_prefix(folder).ok()?),
            )
        })
        .unwrap_or_else(|| file.to_path_buf());
    // One separator, one case: `.git/config` and `.git\config` are the same file there.
    let parts: Vec<String> = real
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let name = parts.join("/");
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name
    }
}

fn written(folder: &Path, name: &str) -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hasher);
    folder.join(format!("{:016x}.json", hasher.finish()))
}

/// Writes down, under `private`, that `file` holds `holds`, or, with nothing, that it was removed.
pub fn record(private: &Path, file: &Path, holds: Option<(Vec<u8>, Rights)>) -> io::Result<()> {
    let folder = private.join("accepted");
    fs::create_dir_all(&folder)?;
    let name = name(file);
    let to = written(&folder, &name);
    let bytes = serde_json::to_vec(&Written {
        file: name,
        at: now(),
        holds: holds.map(|(bytes, rights)| Kept { bytes, rights }),
    })
    .map_err(io::Error::other)?;
    // Whole or not at all: a command may be ending meanwhile.
    let temporary = to.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, &to)
}

/// What was accepted for `file` since `from`: what it holds, or `Some(None)` for its removal.
pub fn since(private: &Path, file: &Path, from: u64) -> Option<Option<Kept>> {
    let name = name(file);
    let bytes = fs::read(written(&private.join("accepted"), &name)).ok()?;
    let found: Written = serde_json::from_slice(&bytes).ok()?;
    (found.file == name && found.at >= from).then_some(found.holds)
}
