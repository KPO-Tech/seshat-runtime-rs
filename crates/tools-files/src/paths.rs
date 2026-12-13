//! Paths the model gives, kept inside the working directory (features `fs` and `search`), and the directory walk
//! the file and search tools share.

use std::path::{Component, Path, PathBuf};

use seshat_agent_tools::ToolOutput;

/// A path the model gave, resolved inside the working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The path to use: under the canonical working directory, with the links of its existing part resolved.
    pub path: PathBuf,
    /// The canonical working directory.
    pub root: PathBuf,
}

impl Target {
    /// The path as the model should see it: relative to the working directory, with `/` (`.` for the root itself).
    #[must_use]
    pub fn shown(&self) -> String {
        shown(&self.root, &self.path)
    }
}

/// Resolves `path` (relative to `working_dir`, or absolute inside it) and checks it stays inside.
///
/// `.` and `..` are resolved as text first, and the result is what is used, never the raw string. Then the longest
/// existing part of it is canonicalized, following links, and must still be under the canonical working directory:
/// a link pointing outside is refused, both to read through it and to create a file below it. A link that points
/// nowhere is refused too.
///
/// # Errors
///
/// A message for the model: the path leaves the working directory, or cannot be resolved.
pub fn resolve(working_dir: &Path, path: &str) -> Result<Target, String> {
    let (root, resolved) = resolve_anywhere(working_dir, path)?;
    if !resolved.starts_with(&root) {
        return Err(outside(path));
    }
    Ok(Target { path: resolved, root })
}

/// Resolves `path` as [`resolve`] does, links included, but does not require it to be inside the working directory: the canonical
/// working directory and the resolved path. For a caller that checks the place itself (a folder the person granted).
///
/// # Errors
///
/// A message for the model: the path cannot be resolved.
pub fn resolve_anywhere(working_dir: &Path, path: &str) -> Result<(PathBuf, PathBuf), String> {
    let root = std::fs::canonicalize(working_dir).map_err(|error| {
        format!(
            "the working directory {} cannot be used: {error}",
            working_dir.display()
        )
    })?;
    let given = Path::new(path);
    let joined = if given.is_absolute() {
        given.to_path_buf()
    } else {
        root.join(given)
    };

    let mut normal = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normal.pop() {
                    return Err(outside(path));
                }
            }
            other => normal.push(other),
        }
    }

    // The part that exists is canonicalized, links included; the rest is appended as it is.
    let mut existing = normal.as_path();
    let mut missing = Vec::new();
    while existing.symlink_metadata().is_err() {
        let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
            return Err(outside(path));
        };
        missing.push(name);
        existing = parent;
    }
    let mut resolved = std::fs::canonicalize(existing)
        .map_err(|error| format!("`{path}` cannot be resolved (a link that points nowhere?): {error}"))?;
    for name in missing.iter().rev() {
        resolved.push(name);
    }
    Ok((root, resolved))
}

fn outside(path: &str) -> String {
    format!("`{path}` is outside the working directory; use a path inside it")
}

/// `path` relative to `root`, with `/`.
#[doc(hidden)]
#[must_use]
pub fn shown(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<_> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// A walk of `path` as the tools do it: `.gitignore` rules applied (in or out of a git repository), hidden files
/// included, the `.git` directory and the folders kept out of reach skipped, links not followed, entries sorted by
/// name.
#[doc(hidden)]
pub fn walk(path: &Path, out: crate::fs::OutOfReach) -> ignore::Walk {
    ignore::WalkBuilder::new(path)
        .hidden(false)
        .require_git(false)
        .follow_links(false)
        .sort_by_file_name(std::cmp::Ord::cmp)
        .filter_entry(move |entry| entry.file_name() != ".git" && !out.covers(entry.path()))
        .build()
}

/// Runs the file work of a call on tokio's blocking pool.
pub async fn blocking(work: impl FnOnce() -> ToolOutput + Send + 'static) -> ToolOutput {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| ToolOutput::error("the file operation failed unexpectedly"))
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn paths_inside_resolve_and_paths_outside_do_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();

        for (path, shown) in [
            ("a.txt", "a.txt"),
            ("./src/../a.txt", "a.txt"),
            ("src/new/deep.txt", "src/new/deep.txt"),
            (".", "."),
            ("src/", "src"),
        ] {
            let target = resolve(dir.path(), path).unwrap();
            assert!(target.path.starts_with(&root), "{path}");
            assert_eq!(target.shown(), shown, "{path}");
        }
        let absolute = root.join("src").join("x.rs");
        assert_eq!(
            resolve(dir.path(), absolute.to_str().unwrap()).unwrap().shown(),
            "src/x.rs"
        );

        for path in ["..", "../x", "src/../../x", "a/../../.."] {
            let error = resolve(dir.path(), path).unwrap_err();
            assert!(error.contains("outside the working directory"), "{path}: {error}");
        }
        let elsewhere = std::env::temp_dir().join("seshat-elsewhere.txt");
        assert!(resolve(dir.path(), elsewhere.to_str().unwrap()).is_err());
    }
}
