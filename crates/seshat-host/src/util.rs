//! Small helpers shared by the modules: ids, the clock, atomic writes and error shapes.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use seshat_core_types::{Error, ErrorKind};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Seconds since the Unix epoch (0 if the clock is before it).
pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The date of `seconds` since 1970 as `YYYY-MM-DD` (UTC).
pub(crate) fn date_of(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

/// A new id: the prefix, the time in nanoseconds and a process counter, so two ids never collide in one folder.
pub(crate) fn new_id(prefix: &str) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{nanos:x}{n:03x}")
}

/// A storage error with its cause.
pub(crate) fn storage(what: impl Into<String>, source: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::new(ErrorKind::Storage, what).with_source(source)
}

/// An invalid-input error.
pub(crate) fn invalid(what: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, what)
}

/// An id used as one folder name must not be able to leave its parent folder.
pub(crate) fn safe_component(text: &str) -> seshat_core_types::Result<&str> {
    let ok = !text.is_empty()
        && text.len() <= 128
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(text)
    } else {
        Err(invalid(format!("`{text}` is not a valid id")))
    }
}

/// Writes `bytes` to `path` through a temporary file and a rename, so a crash leaves the old file or the new one.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> seshat_core_types::Result<()> {
    write_through_temporary(path, bytes, false)
}

/// [`write_atomic`] for a file only its owner may read: on Unix the temporary file is created with mode 0600, so the
/// content is never readable by others, not even between the write and a later `chmod`.
pub(crate) fn write_atomic_private(path: &Path, bytes: &[u8]) -> seshat_core_types::Result<()> {
    write_through_temporary(path, bytes, true)
}

fn write_through_temporary(path: &Path, bytes: &[u8], private: bool) -> seshat_core_types::Result<()> {
    use std::io::Write as _;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| storage(format!("`{}` could not be created", parent.display()), e))?;
    }
    let tmp = path.with_extension(format!("tmp-{}", new_id("w")));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private; // A file in the user's profile is the user's own already.
    options
        .open(&tmp)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            storage(format!("`{}` could not be written", tmp.display()), e)
        })?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        storage(format!("`{}` could not be replaced", path.display()), e)
    })
}

/// The program `name` as the system would start it from a command line: on Windows, a bare name is looked for on the
/// `PATH` with the extensions of `PATHEXT` (`npx` is `npx.cmd`, which the standard library does not find by itself);
/// a name with a folder or an extension, and every name elsewhere, is returned as it is.
pub(crate) fn program_path(name: &str) -> std::path::PathBuf {
    if !cfg!(windows) {
        return std::path::PathBuf::from(name);
    }
    find_program(
        name,
        std::env::var_os("PATH").as_deref(),
        std::env::var("PATHEXT").ok().as_deref(),
    )
}

/// [`program_path`]'s search, with the `PATH` and `PATHEXT` given.
fn find_program(name: &str, path: Option<&std::ffi::OsStr>, extensions: Option<&str>) -> std::path::PathBuf {
    let given = std::path::PathBuf::from(name);
    if given.extension().is_some() || given.components().count() > 1 {
        return given;
    }
    let Some(path) = path else {
        return given;
    };
    let extensions = extensions.unwrap_or(".COM;.EXE;.BAT;.CMD");
    for dir in std::env::split_paths(path) {
        for extension in extensions.split(';').filter(|ext| !ext.is_empty()) {
            let candidate = dir.join(format!("{name}{}", extension.to_lowercase()));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    given
}

#[cfg(test)]
mod tests {
    use super::find_program;

    #[test]
    fn a_bare_name_is_found_with_its_extension_and_a_full_one_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("npx.cmd"), "@echo off").unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            find_program("npx", Some(&path), Some(".EXE;.CMD")),
            dir.path().join("npx.cmd")
        );
        assert_eq!(
            find_program("npx.cmd", Some(&path), Some(".EXE;.CMD")).to_string_lossy(),
            "npx.cmd"
        );
        assert_eq!(
            find_program("missing", Some(&path), Some(".EXE;.CMD")).to_string_lossy(),
            "missing"
        );
        let elsewhere = dir.path().join("tools").join("npx");
        assert_eq!(
            find_program(&elsewhere.to_string_lossy(), Some(&path), None),
            elsewhere,
            "a path is kept"
        );
    }
}
