//! The language servers of the standard tools (14.10g3b): which ones the host knows, found on the `PATH`, and the
//! servers kept per working folder across turns.
//!
//! They start through the shells' [`ExecutorStart`], so in a sandbox session of their own when the sandbox runs; the
//! shells and their servers are replaced together when it starts or stops.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use seshat_tools_code::lsp::{LanguageServers, ServerSpec};
use seshat_tools_process::jobs::ExecutorStart;

/// How many working folders keep their servers: a fourth stops those of the least recently used (a rust-analyzer can
/// hold a gigabyte).
const KEPT: usize = 3;

/// The language servers installed on this machine: rust-analyzer, gopls, Pyright and TypeScript's, each when its
/// program is on the `PATH`. One not installed is left out, so nothing is said about it.
#[must_use]
pub fn language_server_specs() -> Vec<ServerSpec> {
    let extensions = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    let shell = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_owned());
    match std::env::var_os("PATH") {
        Some(path) => specs_on(&path, &extensions, &shell),
        None => Vec::new(),
    }
}

/// The specs whose program is found in the folders of `path`, trying each of `extensions` (`""` for none); an npm
/// shim (`.cmd`, `.bat`) runs through `shell`.
///
/// Each command ends with an argument: the sandbox's protocol runs a shell and a script, so a sandboxed command sends
/// its last argument as the script, and a program alone cannot be sent (rust-analyzer's `-q` only quiets its log,
/// `gopls serve` is gopls without arguments).
fn specs_on(path: &OsStr, extensions: &[String], shell: &str) -> Vec<ServerSpec> {
    let found = |name: &str| locate(name, path, extensions);
    let mut specs = Vec::new();
    if let Some(program) = found("rust-analyzer") {
        // The workspace's root holds `Cargo.lock`; each member's `Cargo.toml` would start a server per crate.
        specs.push(ServerSpec::new(
            "rust-analyzer",
            "rust",
            &["rs"],
            &["Cargo.lock", "rust-toolchain.toml", "rust-toolchain"],
            command(&program, &["-q"], shell),
        ));
    }
    if let Some(program) = found("gopls") {
        specs.push(ServerSpec::new(
            "gopls",
            "go",
            &["go"],
            &["go.work", "go.mod"],
            command(&program, &["serve"], shell),
        ));
    }
    if let Some(program) = found("pyright-langserver") {
        specs.push(ServerSpec::new(
            "pyright",
            "python",
            &["py", "pyi"],
            &["pyrightconfig.json", "pyproject.toml", "setup.py", "setup.cfg"],
            command(&program, &["--stdio"], shell),
        ));
    }
    if let Some(spec) = typescript_spec(&found, shell) {
        specs.push(spec);
    }
    specs
}

/// TypeScript's server (14.10g8). typescript-language-server drives `tsserver.js`, found in the project or given as
/// `tsserver.path` (the global `typescript`'s); TypeScript 7, the native port, has no `tsserver.js` and serves LSP
/// itself (`node <typescript>/lib/tsc.js --lsp --stdio`: through its npm shim the server's input went to `cmd`).
fn typescript_spec(found: &impl Fn(&str) -> Option<PathBuf>, shell: &str) -> Option<ServerSpec> {
    let package = found("tsc").and_then(|tsc| typescript_package(&tsc));
    let tsserver = package.as_ref().map(|package| package.join("lib").join("tsserver.js"));
    let native = package
        .as_ref()
        .map(|package| package.join("lib").join("tsc.js"))
        .filter(|tsc| tsc.is_file() && !tsserver.as_ref().is_some_and(|server| server.is_file()));
    let (name, command, initialization) = match (found("typescript-language-server"), native) {
        (_, Some(tsc)) => {
            let node = found("node")?;
            let words = vec![
                node.display().to_string(),
                tsc.display().to_string(),
                "--lsp".to_owned(),
                "--stdio".to_owned(),
            ];
            ("typescript", words, None)
        }
        (Some(program), None) => {
            let given = tsserver
                .filter(|server| server.is_file())
                .map(|server| serde_json::json!({"tsserver": {"path": server.display().to_string()}}));
            (
                "typescript-language-server",
                command(&program, &["--stdio"], shell),
                given,
            )
        }
        (None, None) => return None,
    };
    let mut spec = ServerSpec::new(
        name,
        "typescript",
        &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"],
        &["tsconfig.json", "jsconfig.json", "package.json"],
        command,
    )
    .language("tsx", "typescriptreact")
    .language("js", "javascript")
    .language("mjs", "javascript")
    .language("cjs", "javascript")
    .language("jsx", "javascriptreact");
    if let Some(options) = initialization {
        spec = spec.initialization(options);
    }
    Some(spec)
}

/// The `typescript` package of a `tsc` found on the `PATH`: beside an npm shim on Windows
/// (`<npm>/node_modules/typescript`), beside a project's `node_modules/.bin` (which `npm run` puts first on the
/// `PATH`), or the folder its link points into elsewhere (`.../typescript/bin/tsc`).
fn typescript_package(tsc: &Path) -> Option<PathBuf> {
    let folder = tsc.parent()?;
    let beside = if folder.file_name()? == ".bin" {
        folder.parent()?.join("typescript")
    } else {
        folder.join("node_modules").join("typescript")
    };
    if beside.is_dir() {
        return Some(beside);
    }
    let real = std::fs::canonicalize(tsc).ok()?;
    let package = real.parent()?.parent()?;
    (package.file_name()? == "typescript").then(|| package.to_path_buf())
}

/// The first `name` + one of `extensions` that is a file in a folder of `path`.
fn locate(name: &str, path: &OsStr, extensions: &[String]) -> Option<PathBuf> {
    std::env::split_paths(path).find_map(|dir| {
        extensions
            .iter()
            .map(|ext| dir.join(format!("{name}{ext}")))
            .find(|candidate| candidate.is_file())
    })
}

/// `program` with `args`; a batch file (an npm shim) through `shell /d /c`, since it is no program of its own.
fn command(program: &Path, args: &[&str], shell: &str) -> Vec<String> {
    let batch = program
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    let mut words = if batch {
        vec![shell.to_owned(), "/d".to_owned(), "/c".to_owned()]
    } else {
        Vec::new()
    };
    words.push(program.display().to_string());
    words.extend(args.iter().map(|arg| (*arg).to_owned()));
    words
}

/// The language servers of each working folder, the last [`KEPT`] used. Cloning shares them.
#[derive(Clone, Default)]
pub(crate) struct ProjectServers {
    /// The least recently used first.
    kept: Arc<Mutex<Vec<(PathBuf, LanguageServers)>>>,
}

impl ProjectServers {
    /// The servers of `dir`: those already kept, else new ones of `specs` started through `start`. `None` without
    /// specs.
    pub(crate) fn for_dir(&self, dir: &Path, specs: &[ServerSpec], start: &ExecutorStart) -> Option<LanguageServers> {
        if specs.is_empty() {
            return None;
        }
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = kept.iter().position(|(kept_dir, _)| kept_dir == dir) {
            let entry = kept.remove(at);
            let servers = entry.1.clone();
            kept.push(entry);
            return Some(servers);
        }
        let servers = LanguageServers::new(specs.to_vec(), Arc::clone(start));
        kept.push((dir.to_path_buf(), servers.clone()));
        if kept.len() > KEPT {
            // Its servers stop once the turns that use them end.
            kept.remove(0);
        }
        Some(servers)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn the_installed_servers_are_found_and_a_shim_runs_through_the_shell() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("gopls.exe"), "").unwrap();
        std::fs::write(dir.path().join("typescript-language-server.cmd"), "@echo off").unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        let extensions = vec![".exe".to_owned(), ".cmd".to_owned()];
        let specs = specs_on(&path, &extensions, "C:\\Windows\\cmd.exe");
        let names: Vec<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(
            names,
            ["gopls", "typescript-language-server"],
            "the others are not here"
        );
        assert_eq!(
            specs[0].command,
            [dir.path().join("gopls.exe").display().to_string(), "serve".to_owned()]
        );
        assert_eq!(
            specs[1].command,
            [
                "C:\\Windows\\cmd.exe".to_owned(),
                "/d".to_owned(),
                "/c".to_owned(),
                dir.path().join("typescript-language-server.cmd").display().to_string(),
                "--stdio".to_owned(),
            ]
        );
        assert!(
            specs[1]
                .languages
                .contains(&("tsx".to_owned(), "typescriptreact".to_owned()))
        );
        assert!(
            specs_on(&path, &[String::new()], "sh").is_empty(),
            "no extension, no match"
        );
    }

    /// An npm folder with `tsc` and the `typescript` package, holding `files` under its `lib`.
    fn npm_with_typescript(dir: &Path, files: &[&str]) {
        std::fs::write(dir.join("tsc.cmd"), "@echo off").unwrap();
        std::fs::write(dir.join("typescript-language-server.cmd"), "@echo off").unwrap();
        let lib = dir.join("node_modules").join("typescript").join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        for file in files {
            std::fs::write(lib.join(file), "").unwrap();
        }
    }

    #[test]
    fn typescript_7_serves_itself_and_typescript_5_through_its_server() {
        let extensions = vec![".exe".to_owned(), ".cmd".to_owned()];
        let typescript = |dir: &Path| {
            let path = std::env::join_paths([dir]).unwrap();
            specs_on(&path, &extensions, "cmd.exe").pop().unwrap()
        };

        let seven = tempfile::tempdir().unwrap();
        npm_with_typescript(seven.path(), &["tsc.js"]);
        std::fs::write(seven.path().join("node.exe"), "").unwrap();
        let spec = typescript(seven.path());
        let tsc = seven
            .path()
            .join("node_modules")
            .join("typescript")
            .join("lib")
            .join("tsc.js");
        assert_eq!(spec.name, "typescript");
        assert_eq!(
            spec.command,
            [
                seven.path().join("node.exe").display().to_string(),
                tsc.display().to_string(),
                "--lsp".to_owned(),
                "--stdio".to_owned(),
            ]
        );
        assert!(spec.initialization.is_none());

        let five = tempfile::tempdir().unwrap();
        npm_with_typescript(five.path(), &["tsc.js", "tsserver.js"]);
        let spec = typescript(five.path());
        let server = five
            .path()
            .join("node_modules")
            .join("typescript")
            .join("lib")
            .join("tsserver.js");
        assert_eq!(spec.name, "typescript-language-server");
        assert_eq!(spec.command.last().map(String::as_str), Some("--stdio"));
        assert_eq!(
            spec.initialization,
            Some(serde_json::json!({"tsserver": {"path": server.display().to_string()}}))
        );

        // A project's `node_modules/.bin` first on the `PATH`, as `npm run` puts it (found in Studio's window): its
        // TypeScript is the one beside `.bin`.
        let project = tempfile::tempdir().unwrap();
        let bin = project.path().join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("tsc.cmd"), "@echo off").unwrap();
        let local = project.path().join("node_modules").join("typescript").join("lib");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("tsserver.js"), "").unwrap();
        let path = std::env::join_paths([bin.as_path(), five.path()]).unwrap();
        let spec = specs_on(&path, &extensions, "cmd.exe").pop().unwrap();
        assert_eq!(
            spec.initialization,
            Some(serde_json::json!({"tsserver": {"path": local.join("tsserver.js").display().to_string()}}))
        );
    }

    #[tokio::test]
    async fn each_folder_keeps_its_servers_and_the_least_used_go_first() {
        let root = tempfile::tempdir().unwrap();
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        // Each new set of servers starts once for its first file, fails, and remembers it.
        let start: ExecutorStart = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                Err(seshat_core_types::Error::new(
                    seshat_core_types::ErrorKind::Tool,
                    "no executor",
                ))
            })
        });
        let specs = vec![ServerSpec::new("x", "x", &["x"], &[], vec!["x".to_owned()])];
        let projects = ProjectServers::default();
        let use_dir = |name: &str| {
            let dir = root.path().join(name);
            let servers = projects.for_dir(&dir, &specs, &start).unwrap();
            async move { servers.check(&dir, &dir.join("a.x"), "").await }
        };
        for name in ["a", "b", "c", "a"] {
            assert!(use_dir(name).await.unwrap().is_err());
        }
        assert_eq!(starts.load(Ordering::SeqCst), 3, "`a` kept its servers");
        use_dir("d").await;
        use_dir("a").await;
        assert_eq!(starts.load(Ordering::SeqCst), 4, "`a` still kept");
        use_dir("b").await;
        assert_eq!(
            starts.load(Ordering::SeqCst),
            5,
            "`b` was the least used, its servers went"
        );
        assert!(
            projects.for_dir(root.path(), &[], &start).is_none(),
            "no spec, no servers"
        );
    }
}
