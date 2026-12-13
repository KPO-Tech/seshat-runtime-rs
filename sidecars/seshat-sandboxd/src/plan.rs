//! How a folder holding build output or dependencies is prepared in parts (23.10): what is marked by itself, what is
//! prepared whole before commands start, and what waits until a command needs to write it. Nothing is written here.

// Only Windows marks folders: elsewhere this is built for its tests alone.
#![cfg_attr(not(windows), allow(dead_code))]

use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The names of folders that hold what is built or fetched: many files, seldom written by a command.
const HEAVY: [&str; 9] = [
    "node_modules",
    "target",
    ".venv",
    "venv",
    "dist",
    "build",
    ".next",
    ".gradle",
    "__pycache__",
];
/// How many levels down a heavy folder is looked for.
const DEPTH: usize = 4;

/// The parts of a folder. All three are empty when it holds no heavy folder: it is then prepared whole.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Plan {
    /// Marked by themselves, nothing handed down: the folder, then each folder above a heavy one.
    pub alone: Vec<PathBuf>,
    /// Prepared whole, before commands start.
    pub parts: Vec<PathBuf>,
    /// The heavy folders.
    pub later: Vec<PathBuf>,
}

/// The plan of `dir`.
pub fn plan(dir: &Path) -> io::Result<Plan> {
    let below = folders(dir)?;
    Ok(look(dir, below, 0).unwrap_or_default())
}

/// The folders in `dir`. Links, junctions included, are not folders here: what they lead to is no part of this one.
fn folders(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

fn is_heavy(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|name| HEAVY.iter().any(|heavy| name.eq_ignore_ascii_case(heavy)))
}

/// The parts of `dir`, `depth` levels down, which holds the folders `below`; `None` when no heavy folder is in it.
fn look(dir: &Path, below: Vec<PathBuf>, depth: usize) -> Option<Plan> {
    let mut plan = Plan {
        alone: vec![dir.to_path_buf()],
        ..Plan::default()
    };
    for child in below {
        if is_heavy(&child) {
            plan.later.push(child);
            continue;
        }
        let inside = (depth + 1 < DEPTH)
            // One that cannot be read is prepared whole, which says what is wrong with it.
            .then(|| folders(&child).ok())
            .flatten()
            .and_then(|held| look(&child, held, depth + 1));
        match inside {
            Some(found) => {
                plan.alone.extend(found.alone);
                plan.parts.extend(found.parts);
                plan.later.extend(found.later);
            }
            None => plan.parts.push(child),
        }
    }
    (!plan.later.is_empty()).then_some(plan)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{plan, Plan};

    struct Tree(PathBuf);

    impl Tree {
        fn new(folders: &[&str]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("sandboxd-plan-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            for folder in folders {
                fs::create_dir_all(root.join(folder)).expect("a folder of the tree");
            }
            Self(root)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn within(root: &Path, names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| {
                name.split('/')
                    .filter(|part| !part.is_empty())
                    .fold(root.to_path_buf(), |path, part| path.join(part))
            })
            .collect()
    }

    #[test]
    fn heavy_folders_wait_and_the_folders_above_them_are_marked_by_themselves() {
        let tree = Tree::new(&[
            "src/deep/er",
            "Target/debug",
            "apps/web/node_modules/left",
            "apps/web/src",
            "apps/cli",
            ".git/objects",
        ]);
        assert_eq!(
            plan(&tree.0).expect("plan"),
            Plan {
                alone: within(&tree.0, &["", "apps", "apps/web"]),
                parts: within(&tree.0, &[".git", "apps/cli", "apps/web/src", "src"]),
                later: within(&tree.0, &["Target", "apps/web/node_modules"]),
            }
        );
    }

    #[test]
    fn a_folder_with_nothing_heavy_is_whole_and_depth_is_bounded() {
        let plain = Tree::new(&["src/a", "docs"]);
        assert_eq!(plan(&plain.0).expect("plan"), Plan::default());
        // Four levels down is looked at, a fifth is not.
        let found = Tree::new(&["a/b/c/node_modules"]);
        assert_eq!(
            plan(&found.0).expect("plan").later,
            within(&found.0, &["a/b/c/node_modules"])
        );
        let too_deep = Tree::new(&["a/b/c/d/node_modules"]);
        assert_eq!(plan(&too_deep.0).expect("plan"), Plan::default());
    }

    #[test]
    fn a_heavy_folder_behind_a_link_is_not_part_of_the_folder() {
        let outside = Tree::new(&["node_modules"]);
        let tree = Tree::new(&["src"]);
        let link = tree.0.join("linked");
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .args([&link, &outside.0])
                .output()
                .expect("mklink");
            assert!(made.status.success());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside.0, &link).expect("symlink");
        assert_eq!(plan(&tree.0).expect("plan"), Plan::default());
        // Taken off before the trees are removed, so that nothing is reached through it.
        #[cfg(windows)]
        fs::remove_dir(&link).expect("remove the junction");
    }

    #[test]
    fn a_folder_that_is_not_there_is_an_error() {
        let tree = Tree::new(&[]);
        assert!(plan(&tree.0.join("none")).is_err());
    }
}
