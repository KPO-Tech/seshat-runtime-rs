//! `cargo xtask clean`: removes the build folders cargo leaves behind (a `target` grows without limit, and a machine with
//! several sessions, worktrees and test runs ends up with a hundred gigabytes of them).
//!
//! It touches only a folder that cargo itself marked: the `CACHEDIR.TAG` file cargo writes in every `target` folder, with
//! cargo's signature on its first line. Nothing else is ever removed, whatever its name, and a link is removed as a link,
//! never followed. A folder where something changed in the last ten minutes is left alone (a build may be running there)
//! unless `--now` says otherwise.
//!
//! Where it looks: the repository's `target`, `CARGO_TARGET_DIR`, the folders next to the repository (and their `target`),
//! the home folder, the root of the drive the repository, the home folder and `CARGO_TARGET_DIR` are on, the temporary
//! folder, and any `--root <folder>` given. Inside Linux (WSL), run it there too: its folders are not seen from Windows.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

/// The first line cargo writes in the `CACHEDIR.TAG` of its folders.
const SIGNATURE: &str = "Signature: 8a477f597d28d172789f06886806bc55";
/// A folder changed more recently than this may have a build running in it.
const BUSY: Duration = Duration::from_mins(10);
/// The tag stays, so that the folder is still known for what it is.
const TAG: &str = "CACHEDIR.TAG";

/// What `cargo xtask clean` was asked.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    /// Only say what would be removed.
    pub(crate) dry_run: bool,
    /// Remove only the test programs (and their debug files), which are most of the size, and keep the compiled libraries.
    pub(crate) tests_only: bool,
    /// Clean a folder even if it changed in the last ten minutes.
    pub(crate) now: bool,
    /// More folders to look in, next to the usual ones.
    pub(crate) roots: Vec<PathBuf>,
}

/// The command line after `clean`, or `None` when something in it is not understood.
pub(crate) fn asked(args: &[String]) -> Option<Asked> {
    let mut asked = Asked::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dry-run" => asked.dry_run = true,
            "--tests-only" => asked.tests_only = true,
            "--now" => asked.now = true,
            "--root" => asked.roots.push(PathBuf::from(args.next()?)),
            _ => return None,
        }
    }
    Some(asked)
}

/// Whether `dir` is a build folder of cargo: a real folder (not a link) whose `CACHEDIR.TAG` carries cargo's signature.
pub(crate) fn is_cargo_target(dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    fs::read_to_string(dir.join(TAG)).is_ok_and(|text| text.starts_with(SIGNATURE))
}

fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .collect()
        })
        .unwrap_or_default()
}

/// The build folders among `direct` (taken as they are), the folders and the children of `shallow`, and, for `deep`, also
/// the `target` of each of those.
pub(crate) fn find_targets(direct: &[PathBuf], shallow: &[PathBuf], deep: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = direct.to_vec();
    for root in shallow {
        candidates.push(root.clone());
        candidates.extend(children(root));
    }
    for root in deep {
        candidates.push(root.clone());
        candidates.push(root.join("target"));
        for child in children(root) {
            candidates.push(child.join("target"));
            candidates.push(child);
        }
    }
    let mut seen = BTreeSet::new();
    let mut found: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|dir| seen.insert(dir.to_string_lossy().replace('\\', "/").to_lowercase()))
        .filter(|dir| is_cargo_target(dir))
        .collect();
    found.sort();
    found
}

/// The bytes under `path`, links counted for themselves and not followed.
fn size_of(path: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(meta) = fs::symlink_metadata(&next) else {
            continue;
        };
        if meta.is_dir() {
            pending.extend(children(&next));
        } else {
            total += meta.len();
        }
    }
    total
}

/// Whether something under `dir` changed within [`BUSY`] of `now`.
fn recently_used(dir: &Path, now: SystemTime) -> bool {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(meta) = fs::symlink_metadata(&next) else {
            continue;
        };
        let recent = meta
            .modified()
            .ok()
            .and_then(|changed| now.duration_since(changed).ok())
            .is_some_and(|age| age < BUSY);
        if recent {
            return true;
        }
        if meta.is_dir() {
            pending.extend(children(&next));
        }
    }
    false
}

/// Removes a file, a link, or a folder with all it holds. `false` when something could not be removed (a program that is
/// running cannot be, on Windows).
fn remove(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return true;
    };
    let done = if meta.is_dir() {
        fs::remove_dir_all(path).is_ok()
    } else {
        // A link to a folder is removed as a folder on Windows, as a file elsewhere.
        fs::remove_file(path).is_ok() || fs::remove_dir(path).is_ok()
    };
    done || !path.exists()
}

/// Whether a file of `deps` is a test program or its debug file, not a library the next build would need.
fn is_test_program(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if cfg!(windows) {
        return extension.eq_ignore_ascii_case("exe") || extension.eq_ignore_ascii_case("pdb");
    }
    // Elsewhere a program has no extension and is executable; libraries are `lib*` with an extension.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let executable =
            fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);
        extension.is_empty() && !name.starts_with("lib") && executable
    }
    #[cfg(not(unix))]
    {
        let _ = (name, extension);
        false
    }
}

/// What a clean of one folder left undone.
struct Cleaned {
    left: usize,
}

fn clean_target(target: &Path, tests_only: bool) -> Cleaned {
    let mut left = 0;
    if tests_only {
        for profile in children(target) {
            let deps = profile.join("deps");
            for file in children(&deps) {
                if is_test_program(&file) && !remove(&file) {
                    left += 1;
                }
            }
        }
    } else {
        for entry in children(target) {
            if entry.file_name().is_some_and(|name| name == TAG) {
                continue;
            }
            if !remove(&entry) {
                left += 1;
            }
        }
    }
    Cleaned { left }
}

fn gigabytes(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)] // a size to show, to one decimal
    let value = bytes as f64 / 1_073_741_824.0;
    format!("{value:.1} GB")
}

/// The drive root (`C:\`) or the root (`/`) a path is on.
fn root_of(path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    let first = parts.next()?;
    let second = parts.next();
    match (first, second) {
        (first @ std::path::Component::Prefix(_), Some(second @ std::path::Component::RootDir)) => {
            Some([first, second].iter().collect())
        }
        (first @ std::path::Component::RootDir, _) => Some([first].iter().collect()),
        _ => None,
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Runs the clean and prints what it did.
pub(crate) fn run(asked: &Asked) -> ExitCode {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    let home = home();
    let mut direct = vec![repository.join("target")];
    let mut shallow: Vec<PathBuf> = asked.roots.clone();
    shallow.push(std::env::temp_dir());
    if let Some(target_dir) = &target_dir {
        direct.push(target_dir.clone());
        shallow.extend(target_dir.parent().map(Path::to_path_buf));
    }
    shallow.extend(home.clone());
    for known in [Some(repository.as_path()), home.as_deref(), target_dir.as_deref()]
        .into_iter()
        .flatten()
    {
        shallow.extend(root_of(known));
    }
    let deep: Vec<PathBuf> = repository.parent().map(Path::to_path_buf).into_iter().collect();
    let found = find_targets(&direct, &shallow, &deep);
    if found.is_empty() {
        println!("==> clean: no cargo build folder found");
        return ExitCode::SUCCESS;
    }
    let now = SystemTime::now();
    let (mut freed, mut left) = (0_u64, 0_usize);
    for target in &found {
        let before = size_of(target);
        if !asked.now && recently_used(target, now) {
            println!(
                "==> {} ({}): changed in the last 10 minutes, a build may be running there; left alone (--now cleans it anyway)",
                target.display(),
                gigabytes(before)
            );
            continue;
        }
        if asked.dry_run {
            println!("==> {} ({}): would be cleaned", target.display(), gigabytes(before));
            freed += before;
            continue;
        }
        let cleaned = clean_target(target, asked.tests_only);
        let gained = before.saturating_sub(size_of(target));
        freed += gained;
        left += cleaned.left;
        println!(
            "==> {}: cleaned, {} freed{}",
            target.display(),
            gigabytes(gained),
            if cleaned.left == 0 {
                String::new()
            } else {
                format!(
                    ", {} entries in use were left (the program running this one is one)",
                    cleaned.left
                )
            }
        );
    }
    let verb = if asked.dry_run { "would free" } else { "freed" };
    println!("==> clean: {verb} {} in {} folder(s)", gigabytes(freed), found.len());
    if left > 0 {
        println!("==> run it again once nothing uses them to remove the {left} that stayed");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    use super::{Asked, SIGNATURE, asked, clean_target, find_targets, is_cargo_target, recently_used};

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    /// A folder that looks like what cargo leaves: its tag, `debug/deps` with a program, a library and a debug file.
    fn target(at: &Path) -> PathBuf {
        let deps = at.join("debug").join("deps");
        fs::create_dir_all(&deps).unwrap();
        fs::write(at.join("CACHEDIR.TAG"), format!("{SIGNATURE}\n# a cache\n")).unwrap();
        fs::write(deps.join("libdep.rlib"), "library").unwrap();
        fs::write(deps.join(if cfg!(windows) { "t.exe" } else { "t-1a2b" }), "program").unwrap();
        #[cfg(windows)]
        fs::write(deps.join("t.pdb"), "debug").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let program = deps.join("t-1a2b");
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(at.join("debug").join("note.txt"), "x").unwrap();
        at.to_path_buf()
    }

    #[test]
    fn the_command_line_is_read_and_anything_else_refused() {
        assert_eq!(asked(&[]), Some(Asked::default()));
        let all = Asked {
            dry_run: true,
            tests_only: true,
            now: true,
            roots: vec![PathBuf::from("/x")],
        };
        assert_eq!(
            asked(&words(&["--dry-run", "--tests-only", "--now", "--root", "/x"])),
            Some(all)
        );
        for wrong in [&["--root"][..], &["--all"], &["x"]] {
            assert_eq!(asked(&words(wrong)), None, "{wrong:?}");
        }
    }

    #[test]
    fn only_a_folder_marked_by_cargo_is_a_build_folder() {
        let dir = tempfile::tempdir().unwrap();
        let ours = target(&dir.path().join("target"));
        assert!(is_cargo_target(&ours));
        // No tag, a tag of something else, a file, and nothing at all are not.
        let plain = dir.path().join("plain");
        fs::create_dir_all(plain.join("debug")).unwrap();
        assert!(!is_cargo_target(&plain));
        let other = dir.path().join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("CACHEDIR.TAG"), "Signature: something else").unwrap();
        assert!(!is_cargo_target(&other));
        assert!(!is_cargo_target(&ours.join("CACHEDIR.TAG")));
        assert!(!is_cargo_target(&dir.path().join("missing")));
    }

    #[test]
    fn the_search_finds_marked_folders_next_to_the_roots_and_under_projects_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        target(&root.join("cargo-target-a"));
        target(&root.join("project").join("target"));
        let not_marked = root.join("docs");
        fs::create_dir_all(not_marked.join("target")).unwrap();
        // A marked folder two levels down from a shallow root is not looked for.
        target(&root.join("far").join("deeper").join("target"));
        let shallow = find_targets(&[], &[root.to_path_buf()], &[]);
        assert_eq!(shallow, vec![root.join("cargo-target-a")]);
        let deep = find_targets(&[], &[], &[root.to_path_buf()]);
        assert_eq!(
            deep,
            vec![root.join("cargo-target-a"), root.join("project").join("target")]
        );
        // The same folder found twice is cleaned once.
        let twice = find_targets(&[root.join("cargo-target-a")], &[root.to_path_buf()], &[]);
        assert_eq!(twice.len(), 1);
    }

    #[test]
    fn a_full_clean_empties_a_build_folder_and_keeps_its_tag_and_what_is_not_inside() {
        let dir = tempfile::tempdir().unwrap();
        let ours = target(&dir.path().join("target"));
        let neighbour = dir.path().join("neighbour.txt");
        fs::write(&neighbour, "mine").unwrap();
        let cleaned = clean_target(&ours, false);
        assert_eq!(cleaned.left, 0);
        assert!(!ours.join("debug").exists());
        assert!(is_cargo_target(&ours), "the tag stays, so the folder is still known");
        assert_eq!(fs::read_to_string(&neighbour).unwrap(), "mine");
    }

    #[test]
    fn a_tests_only_clean_removes_the_programs_and_keeps_the_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let ours = target(&dir.path().join("target"));
        let cleaned = clean_target(&ours, true);
        assert_eq!(cleaned.left, 0);
        let deps = ours.join("debug").join("deps");
        assert!(deps.join("libdep.rlib").exists(), "a library is kept");
        assert!(ours.join("debug").join("note.txt").exists());
        let names: Vec<String> = fs::read_dir(&deps)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["libdep.rlib"], "the program and its debug file are gone");
    }

    #[test]
    fn a_folder_changed_a_moment_ago_counts_as_in_use_and_an_old_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let ours = target(&dir.path().join("target"));
        assert!(recently_used(&ours, SystemTime::now()));
        let later = SystemTime::now() + std::time::Duration::from_hours(1);
        assert!(!recently_used(&ours, later));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_a_build_folder_is_removed_as_a_link_and_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let ours = target(&dir.path().join("target"));
        let outside = dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "kept").unwrap();
        std::os::unix::fs::symlink(&outside, ours.join("link")).unwrap();
        clean_target(&ours, false);
        assert!(!ours.join("link").exists());
        assert_eq!(fs::read_to_string(outside.join("keep.txt")).unwrap(), "kept");
    }
}
