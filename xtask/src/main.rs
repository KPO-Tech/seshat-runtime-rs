//! Project tasks, run with `cargo xtask <task>`.
//!
//! `check` runs every validation step of `AGENTS.md` in order and stops at the first failure, so a contributor and the
//! CI run exactly the same thing on every OS. It is a Rust program rather than a shell script for that reason.
//!
//! `check --fast` is for the work in progress: the same format, Clippy and test steps, but only on the crates the change
//! touches and the crates that depend on them, and no doc step. The full `check` stays what is run before saying a step is
//! done and pushing. A change outside every crate (`Cargo.lock`, the root manifest, this program) takes the full check.
//!
//! Since the GPUI client left the workspace (ADR 0017, step 19.1) there is one scope: every crate, all features, on every
//! OS.
//!
//! `clean` removes the build folders cargo leaves behind, on every disk it knows of (see `clean.rs`).
//!
//! `sandbox` is the standing check of the sandbox (phase 23, step 23.8), run before a release: the sidecar's own checks,
//! the tests that need its program, then commands confined by it, timed (`crates/seshat-host/tests/standing.rs`).

// This program talks to the person running it: printing is its job.
#![allow(clippy::print_stdout, clippy::print_stderr)]

mod clean;

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// One validation step: a cargo invocation, with extra environment variables.
#[derive(Default)]
struct Step {
    name: &'static str,
    args: Vec<&'static str>,
    env: Vec<(&'static str, OsString)>,
    /// Variables of the caller the step must not see.
    unset: &'static [&'static str],
    /// A folder with a toolchain of its own, where the step runs; the folder of the caller without one.
    folder: Option<PathBuf>,
}

impl Step {
    fn new(name: &'static str, args: Vec<&'static str>) -> Self {
        Self {
            name,
            args,
            ..Self::default()
        }
    }

    fn env(mut self, name: &'static str, value: impl Into<OsString>) -> Self {
        self.env.push((name, value.into()));
        self
    }
}

/// Which packages and features a cargo command covers.
const ALL: &[&str] = &["--workspace", "--all-features"];
/// Broken intra-doc links and invalid doc markup fail the build, like Clippy warnings.
const DOC_ENV: &[(&str, &str)] = &[("RUSTDOCFLAGS", "-D warnings")];

/// The steps of the fast check for `packages`: the full format check, then Clippy and the tests of those packages only.
fn fast_steps(packages: &[String]) -> Vec<Step> {
    let mut scope: Vec<&'static str> = Vec::new();
    for package in packages {
        scope.push("-p");
        // The step list lives for the whole run, so the names are leaked once instead of copied around.
        scope.push(Box::leak(package.clone().into_boxed_str()));
    }
    let mut steps = vec![Step::new("format", vec!["fmt", "--all", "--", "--check"])];
    if !packages.is_empty() {
        steps.push(Step::new(
            "clippy",
            [
                &["clippy", "--all-targets"][..],
                &scope,
                &["--all-features", "--", "-D", "warnings"],
            ]
            .concat(),
        ));
        steps.push(Step::new("test", [&["test"][..], &scope, &["--all-features"]].concat()));
    }
    steps
}

/// A workspace package, as far as the fast check needs to know it.
#[derive(Debug, PartialEq, Eq)]
struct Package {
    name: String,
    /// Its folder, relative to the repository, with `/`.
    folder: String,
    /// The names of the packages it depends on.
    depends_on: Vec<String>,
}

/// The workspace packages from `cargo metadata --no-deps`, with folders relative to `root`.
fn packages_of(metadata: &str, root: &Path) -> Option<Vec<Package>> {
    let value: serde_json::Value = serde_json::from_str(metadata).ok()?;
    let root = root
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase();
    value
        .get("packages")?
        .as_array()?
        .iter()
        .map(|package| {
            let manifest = package.get("manifest_path")?.as_str()?.replace('\\', "/");
            let folder = manifest.rsplit_once('/')?.0.to_lowercase();
            let folder = folder.strip_prefix(&root)?.trim_matches('/').to_owned();
            Some(Package {
                name: package.get("name")?.as_str()?.to_owned(),
                folder,
                depends_on: package
                    .get("dependencies")?
                    .as_array()?
                    .iter()
                    .filter_map(|dependency| dependency.get("name")?.as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}

/// The packages a change touches and, after them, those that depend on them. `None` when a file is in no package and is not
/// a plain document, so that the full check is the answer: a lockfile or a root manifest can change every crate.
fn affected(changed: &[String], packages: &[Package]) -> Option<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for file in changed {
        let file = file.replace('\\', "/");
        // The deepest folder that holds the file: a crate inside another is its own.
        let owner = packages
            .iter()
            .filter(|package| !package.folder.is_empty() && file.starts_with(&format!("{}/", package.folder)))
            .max_by_key(|package| package.folder.len());
        match owner {
            Some(package) if package.name == "xtask" => return None,
            Some(package) => {
                if !names.contains(&package.name) {
                    names.push(package.name.clone());
                }
            }
            None if is_document(&file) => {}
            None => return None,
        }
    }
    // Whoever depends on a touched package may be broken by it.
    loop {
        let more: Vec<String> = packages
            .iter()
            .filter(|package| {
                !names.contains(&package.name) && package.depends_on.iter().any(|dependency| names.contains(dependency))
            })
            .map(|package| package.name.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        names.extend(more);
    }
    names.sort();
    Some(names)
}

/// A file that no build reads: the docs and the project's notes.
fn is_document(file: &str) -> bool {
    file.starts_with("docs/")
        || file.starts_with("private/")
        || std::path::Path::new(file)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// Runs a program in `root` and returns its lines, or `None` when it fails.
fn lines_of(program: &str, args: &[&str], root: &Path) -> Option<String> {
    let output = Command::new(program).args(args).current_dir(root).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The steps of the fast check for what changed since `origin/dev` (committed or not, new files included), or the full
/// steps when that cannot be told.
fn fast_or_full() -> Vec<Step> {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned()))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let packages = lines_of(&cargo, &["metadata", "--format-version", "1", "--no-deps"], &root)
        .and_then(|metadata| packages_of(&metadata, &root));
    let tracked = lines_of("git", &["diff", "--name-only", "origin/dev"], &root);
    let new = lines_of("git", &["ls-files", "--others", "--exclude-standard"], &root);
    let (Some(packages), Some(tracked), Some(new)) = (packages, tracked, new) else {
        println!("==> fast: what changed cannot be told here, so the full check runs");
        return steps();
    };
    let changed: Vec<String> = tracked.lines().chain(new.lines()).map(str::to_owned).collect();
    let Some(names) = affected(&changed, &packages) else {
        println!("==> fast: a file outside the crates changed, so the full check runs");
        return steps();
    };
    println!(
        "==> fast: {} changed file(s), {} package(s): {}",
        changed.len(),
        names.len(),
        names.join(", ")
    );
    fast_steps(&names)
}

fn steps() -> Vec<Step> {
    let doc = DOC_ENV.iter().fold(
        Step::new("doc", [&["doc", "--no-deps"][..], ALL].concat()),
        |step, (name, value)| step.env(name, value),
    );
    vec![
        Step::new("format", vec!["fmt", "--all", "--", "--check"]),
        Step::new(
            "clippy",
            [&["clippy", "--all-targets"][..], ALL, &["--", "-D", "warnings"]].concat(),
        ),
        Step::new("test", [&["test"][..], ALL].concat()),
        doc,
    ]
}

/// What `cargo xtask sandbox` was asked.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    /// Run the checks that reach the registries.
    live: bool,
    /// The files of the project whose preparation is timed; the check's own number without one.
    files: Option<usize>,
}

fn asked(args: &[String]) -> Option<Asked> {
    let mut asked = Asked::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--live" => asked.live = true,
            "--files" => asked.files = Some(args.next()?.parse().ok()?),
            _ => return None,
        }
    }
    Some(asked)
}

/// The variables a cargo of another workspace must not take from the cargo running this task.
const OWN_TOOLCHAIN: &[&str] = &["CARGO", "RUSTC", "RUSTDOC", "RUSTUP_TOOLCHAIN"];
/// What would make the tests of the crates reach services, or run the standing check among them.
const NOT_AMONG_THE_TESTS: &[&str] = &["SESHAT_LIVE_TESTS", "SESHAT_SANDBOX_SUITE"];

/// The steps of the standing check of the sandbox, and the table it writes: `root` is the repository, `target` the
/// folder cargo was told to build in, if any.
fn sandbox_steps(asked: &Asked, root: &Path, target: Option<&Path>) -> (Vec<Step>, PathBuf) {
    let sidecar = root.join("sidecars").join("seshat-sandboxd");
    let program = target
        .map_or_else(|| sidecar.join("target"), Path::to_path_buf)
        .join("release")
        .join(format!("seshat-sandboxd{}", env::consts::EXE_SUFFIX));
    let report = target
        .map_or_else(|| root.join("target"), Path::to_path_buf)
        .join(format!("sandbox-standing-{}.md", env::consts::OS));
    let apart = |name, args| {
        let mut step = Step::new(name, args);
        step.folder = Some(sidecar.clone());
        step.unset = OWN_TOOLCHAIN;
        // One folder for both workspaces, named in full: a relative one would be read from the sidecar's.
        match target {
            Some(target) => step.env("CARGO_TARGET_DIR", target),
            None => step,
        }
    };
    let tests = [
        "test",
        "-p",
        "seshat-agent-sandbox",
        "-p",
        "seshat-host",
        "-p",
        "seshat-cli",
        "--all-features",
    ];
    let mut with_program = Step::new("tests with the sidecar", tests.to_vec()).env("SESHAT_SANDBOXD", &program);
    with_program.unset = NOT_AMONG_THE_TESTS;
    let args = [
        "test",
        "-p",
        "seshat-host",
        "--all-features",
        "--test",
        "standing",
        "--",
        "--nocapture",
    ];
    let mut standing = Step::new("standing check", args.to_vec())
        .env("SESHAT_SANDBOXD", &program)
        .env("SESHAT_SANDBOX_SUITE", &report);
    // What is asked of the check is what the command line says.
    standing.unset = &["SESHAT_LIVE_TESTS", "SESHAT_SUITE_FILES"];
    if asked.live {
        standing = standing.env("SESHAT_LIVE_TESTS", "1");
    }
    if let Some(files) = asked.files {
        standing = standing.env("SESHAT_SUITE_FILES", files.to_string());
    }
    let steps = vec![
        apart("sidecar format", vec!["fmt", "--", "--check"]),
        apart(
            "sidecar clippy",
            vec!["clippy", "--all-targets", "--locked", "--", "-D", "warnings"],
        ),
        apart("sidecar test", vec!["test", "--locked"]),
        apart("sidecar build", vec!["build", "--release", "--locked"]),
        with_program,
        standing,
    ];
    (steps, report)
}

fn sandbox(asked: &Asked) -> ExitCode {
    // This crate sits in the repository's root. Cargo says where when it runs the task: the path built into the program
    // may be another checkout's, where one target folder serves several.
    let manifest =
        env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from);
    let root = manifest.parent().unwrap_or(&manifest);
    let target = env::var_os("CARGO_TARGET_DIR")
        .filter(|folder| !folder.is_empty())
        .and_then(|folder| std::path::absolute(folder).ok());
    let (steps, report) = sandbox_steps(asked, root, target.as_deref());
    // A table left by an earlier run must not be taken for this one's.
    let _ = std::fs::remove_file(&report);
    let ended = run(&steps);
    if report.is_file() {
        println!("==> the table of the standing check: {}", report.display());
    }
    ended
}

/// `cargo xtask prompt [folder]`: writes what the agent receives before the first message (the system prompt and the
/// tools, everything switched on) into `folder`, `tmp/prompts` by default, with a table of sizes.
fn prompt(folder: Option<&str>) -> ExitCode {
    let manifest =
        env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from);
    let root = manifest.parent().unwrap_or(&manifest);
    let out = folder.map_or_else(|| root.join("tmp").join("prompts"), PathBuf::from);
    let out = std::path::absolute(&out).unwrap_or(out);
    let step =
        Step::new("prompt", vec!["test", "-p", "seshat-host", "--test", "prompt_dump"]).env("SESHAT_PROMPT_DIR", &out);
    let ended = run(&[step]);
    println!("==> the prompts: {}", out.display());
    ended
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.split_first() {
        Some((task, [])) if task == "check" => return run(&steps()),
        Some((task, [flag])) if task == "check" && flag == "--fast" => return run(&fast_or_full()),
        Some((task, rest)) if task == "clean" => {
            if let Some(asked) = clean::asked(rest) {
                return clean::run(&asked);
            }
        }
        Some((task, rest)) if task == "sandbox" => {
            if let Some(asked) = asked(rest) {
                return sandbox(&asked);
            }
        }
        Some((task, rest)) if task == "prompt" && rest.len() <= 1 => return prompt(rest.first().map(String::as_str)),
        _ => {}
    }
    eprintln!("usage: cargo xtask check [--fast]");
    eprintln!("       cargo xtask clean [--dry-run] [--tests-only] [--now] [--root <folder>]");
    eprintln!("       cargo xtask sandbox [--live] [--files <n>]");
    eprintln!("       cargo xtask prompt [folder]");
    eprintln!();
    eprintln!("  check     format, clippy, test and doc: the validation of AGENTS.md");
    eprintln!(
        "            --fast: only the crates changed since origin/dev and their dependents, no doc (not for a push)"
    );
    eprintln!("  clean     removes the build folders cargo left (only folders it marked); --dry-run lists them first");
    eprintln!(
        "  prompt    writes what the agent receives (system prompt and tools) into a folder, default tmp/prompts"
    );
    eprintln!("  sandbox   the standing check of the sandbox, before a release; --live reaches the registries");
    ExitCode::FAILURE
}

fn run(steps: &[Step]) -> ExitCode {
    // The cargo that started this task, so the pinned toolchain is used for every step.
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    // A full check rebuilds nearly everything, so the incremental cache only costs disk (about half of a day's
    // `target`); it is off unless the caller set `CARGO_INCREMENTAL` itself.
    let incremental = env::var_os("CARGO_INCREMENTAL")
        .is_none()
        .then_some(("CARGO_INCREMENTAL", "0"));
    for step in steps {
        println!("==> {}: cargo {}", step.name, step.args.join(" "));
        // In a folder with a toolchain of its own, the `cargo` of the path reads it.
        let program = if step.folder.is_some() { "cargo" } else { &cargo };
        let mut command = Command::new(program);
        command.args(&step.args).envs(incremental);
        for name in step.unset {
            command.env_remove(name);
        }
        command.envs(step.env.iter().map(|(name, value)| (name, value)));
        if let Some(folder) = &step.folder {
            command.current_dir(folder);
        }
        match command.status() {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!("==> {} failed ({status})", step.name);
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("==> {} could not start cargo: {error}", step.name);
                return ExitCode::FAILURE;
            }
        }
    }
    println!("==> all checks passed");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::{Asked, Package, Step, affected, asked, fast_steps, packages_of, sandbox_steps};

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn value<'a>(step: &'a Step, name: &str) -> Option<&'a OsString> {
        step.env.iter().find(|(set, _)| *set == name).map(|(_, value)| value)
    }

    #[test]
    fn what_the_sandbox_check_is_asked_is_read_and_anything_else_refused() {
        assert_eq!(asked(&[]), Some(Asked::default()));
        let all = Asked {
            live: true,
            files: Some(150_000),
        };
        assert_eq!(asked(&words(&["--files", "150000", "--live"])), Some(all));
        for wrong in [&["--files"][..], &["--files", "many"], &["--lived"]] {
            assert_eq!(asked(&words(wrong)), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_steps_name_one_program_and_only_the_standing_check_reaches_services() {
        let live = Asked {
            live: true,
            files: None,
        };
        let (steps, report) = sandbox_steps(&live, Path::new("repo"), Some(Path::new("built")));
        assert!(report.starts_with("built"), "{}", report.display());
        let program = Path::new("built")
            .join("release")
            .join(format!("seshat-sandboxd{}", std::env::consts::EXE_SUFFIX));
        let (sidecar, rest) = steps.split_at(4);
        // The sidecar's steps run in its folder, with its toolchain, and build where the program is looked for.
        for step in sidecar {
            assert!(
                step.folder.is_some() && step.unset.contains(&"RUSTUP_TOOLCHAIN"),
                "{}",
                step.name
            );
            assert_eq!(value(step, "CARGO_TARGET_DIR"), Some(&OsString::from("built")));
        }
        for step in rest {
            assert_eq!(value(step, "SESHAT_SANDBOXD"), Some(&program.clone().into_os_string()));
        }
        assert!(rest[0].unset.contains(&"SESHAT_LIVE_TESTS"));
        assert_eq!(value(&rest[0], "SESHAT_LIVE_TESTS"), None);
        assert_eq!(value(&rest[1], "SESHAT_LIVE_TESTS"), Some(&OsString::from("1")));

        let (steps, _) = sandbox_steps(&Asked::default(), Path::new("repo"), None);
        assert_eq!(value(&steps[5], "SESHAT_LIVE_TESTS"), None);
        let program = value(&steps[5], "SESHAT_SANDBOXD").map(Path::new);
        assert!(
            program.is_some_and(|program| program.starts_with(Path::new("repo").join("sidecars"))),
            "{program:?}"
        );
    }

    fn package(name: &str, folder: &str, depends_on: &[&str]) -> Package {
        Package {
            name: name.to_owned(),
            folder: folder.to_owned(),
            depends_on: depends_on.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn workspace() -> Vec<Package> {
        vec![
            package("api", "crates/api", &["serde"]),
            package("host", "crates/host", &["api"]),
            package("cli", "crates/cli", &["host"]),
            package("other", "crates/other", &[]),
            package("xtask", "xtask", &[]),
        ]
    }

    #[test]
    fn a_change_takes_its_crate_and_everything_that_depends_on_it() {
        let changed = |files: &[&str]| affected(&words(files), &workspace());
        assert_eq!(
            changed(&["crates/api/src/lib.rs"]),
            Some(words(&["api", "cli", "host"]))
        );
        assert_eq!(changed(&["crates/other/tests/t.rs"]), Some(words(&["other"])));
        assert_eq!(
            changed(&["crates/cli/src/main.rs", "crates/other/Cargo.toml"]),
            Some(words(&["cli", "other"]))
        );
        // A document is no package; with only documents nothing but the format is checked.
        assert_eq!(changed(&["docs/roadmap/README.md", "AGENTS.md"]), Some(Vec::new()));
        assert_eq!(changed(&[]), Some(Vec::new()));
    }

    #[test]
    fn a_change_that_can_touch_every_crate_takes_the_full_check() {
        let changed = |files: &[&str]| affected(&words(files), &workspace());
        for file in [
            "Cargo.lock",
            "Cargo.toml",
            "rust-toolchain.toml",
            "xtask/src/main.rs",
            ".github/workflows/ci.yml",
        ] {
            assert_eq!(changed(&[file]), None, "{file}");
        }
        assert_eq!(changed(&["crates/api/src/lib.rs", "Cargo.lock"]), None);
    }

    #[test]
    fn the_packages_are_read_from_cargo_metadata_with_folders_under_the_repository() {
        let metadata = r#"{"packages":[
            {"name":"api","manifest_path":"C:\\Repo\\crates\\api\\Cargo.toml","dependencies":[{"name":"serde"}]},
            {"name":"host","manifest_path":"C:/Repo/crates/host/Cargo.toml","dependencies":[{"name":"api"}]}]}"#;
        let packages = packages_of(metadata, Path::new("C:/Repo")).unwrap();
        assert_eq!(packages[0], package("api", "crates/api", &["serde"]));
        assert_eq!(packages[1], package("host", "crates/host", &["api"]));
        assert!(packages_of("nonsense", Path::new("C:/Repo")).is_none());
    }

    #[test]
    fn the_fast_steps_check_the_format_and_only_the_named_packages() {
        let steps = fast_steps(&words(&["api", "host"]));
        let names: Vec<&str> = steps.iter().map(|step| step.name).collect();
        assert_eq!(names, ["format", "clippy", "test"]);
        assert!(steps[1].args.windows(2).any(|pair| pair == ["-p", "api"]) && steps[1].args.contains(&"-D"));
        assert!(steps[2].args.windows(2).any(|pair| pair == ["-p", "host"]));
        assert!(!steps.iter().any(|step| step.args.contains(&"--workspace")));
        assert_eq!(fast_steps(&[]).len(), 1, "only the format when no crate changed");
    }
}
