//! The file tools through the registry, as a model calls them, in temporary directories.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_files::fs::{self, Glob};
use tempfile::TempDir;

struct Workspace {
    dir: TempDir,
    /// A directory next to the workspace: what an escape would reach.
    outside: TempDir,
    registry: ToolRegistry,
}

impl Workspace {
    fn new() -> Self {
        let mut registry = ToolRegistry::new();
        fs::register_all(&mut registry).unwrap();
        Self {
            dir: tempfile::tempdir().unwrap(),
            outside: tempfile::tempdir().unwrap(),
            registry,
        }
    }

    fn path(&self, relative: &str) -> std::path::PathBuf {
        self.dir.path().join(relative)
    }

    fn file(&self, relative: &str, content: impl AsRef<[u8]>) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    async fn call(&self, tool: &str, input: Value) -> ToolOutput {
        let ctx = ToolContext::new(self.dir.path(), CancellationToken::new());
        self.registry.call(tool, input, &ctx).await
    }

    async fn ok(&self, tool: &str, input: Value) -> String {
        let output = self.call(tool, input).await;
        assert!(!output.is_error, "{tool}: {}", output.text_content());
        output.text_content()
    }

    async fn error(&self, tool: &str, input: Value) -> String {
        let output = self.call(tool, input).await;
        assert!(output.is_error, "{tool} should fail: {}", output.text_content());
        output.text_content()
    }
}

/// Makes `link` point to the directory `target`. On Windows a junction, which needs no privilege.
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|output| output.status.success())
    }
}

/// Makes `link` point to the file `target`, if this system lets the test do it.
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        // Needs Developer Mode or an administrator.
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
}

#[test]
fn the_tools_that_change_nothing_say_so() {
    let ws = Workspace::new();
    let flags: Vec<(&str, bool)> = ws
        .registry
        .names()
        .map(|name| (name, ws.registry.is_read_only(name)))
        .collect();
    assert_eq!(
        flags,
        [
            ("read_file", true),
            ("write_file", false),
            ("edit_file", false),
            ("apply_patch", false),
            ("list_dir", true),
            ("glob", true)
        ]
    );
}

// ---- read_file ----

#[tokio::test]
async fn read_file_numbers_lines_and_pages() {
    let ws = Workspace::new();
    let lines = (1..=10).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\r\n") + "\r\n";
    ws.file("a.txt", &lines);

    let whole = ws.ok("read_file", json!({"path": "a.txt"})).await;
    assert!(whole.starts_with("     1\tline 1\n     2\tline 2\n"), "{whole:?}");
    assert!(
        whole.ends_with("    10\tline 10"),
        "CR is not shown and no footer when all is read: {whole:?}"
    );

    let part = ws
        .ok("read_file", json!({"path": "a.txt", "offset": 3, "limit": 2}))
        .await;
    assert_eq!(
        part,
        "     3\tline 3\n     4\tline 4\n[lines 3-4 of 10; read on with offset 5]"
    );
    let end = ws.ok("read_file", json!({"path": "a.txt", "offset": 9})).await;
    assert_eq!(end, "     9\tline 9\n    10\tline 10\n[lines 9-10 of 10]");

    let beyond = ws.error("read_file", json!({"path": "a.txt", "offset": 11})).await;
    assert_eq!(beyond, "`a.txt` has 10 lines; `offset` 11 is past its end");
    assert!(
        ws.error("read_file", json!({"path": "a.txt", "limit": 0}))
            .await
            .contains("at least 1")
    );
}

#[tokio::test]
async fn read_file_refuses_what_it_cannot_show() {
    let ws = Workspace::new();
    ws.file("empty.txt", "");
    ws.file("bin.dat", [0x89, b'P', b'N', b'G', 0, 1, 2]);
    ws.file("dir/x.txt", "x");
    ws.file("long.txt", "é".repeat(2500));

    assert_eq!(
        ws.ok("read_file", json!({"path": "empty.txt"})).await,
        "(`empty.txt` is empty)"
    );
    assert_eq!(
        ws.error("read_file", json!({"path": "bin.dat"})).await,
        "`bin.dat` is a binary file (7 bytes); read_file reads text, images, PDF, Word, Excel, PowerPoint and notebooks"
    );
    assert!(
        ws.error("read_file", json!({"path": "dir"}))
            .await
            .contains("is a directory; use list_dir")
    );
    assert_eq!(
        ws.error("read_file", json!({"path": "nope.txt"})).await,
        "`nope.txt` does not exist"
    );
    let long = ws.ok("read_file", json!({"path": "long.txt"})).await;
    assert!(
        long.ends_with(&format!("{}... [line cut at 2000 characters]", "é".repeat(2000))),
        "cut on a character"
    );
}

// ---- write_file ----

#[tokio::test]
async fn write_file_creates_and_replaces() {
    let ws = Workspace::new();
    assert_eq!(
        ws.ok(
            "write_file",
            json!({"path": "src/new/mod.rs", "content": "fn a() {}\n"})
        )
        .await,
        "created `src/new/mod.rs` (10 bytes)"
    );
    assert_eq!(
        std::fs::read_to_string(ws.path("src/new/mod.rs")).unwrap(),
        "fn a() {}\n"
    );
    assert_eq!(
        ws.ok("write_file", json!({"path": "src/new/mod.rs", "content": "x"}))
            .await,
        "replaced `src/new/mod.rs` (1 bytes)"
    );
    assert!(
        ws.error("write_file", json!({"path": "src", "content": "x"}))
            .await
            .contains("is a directory")
    );
}

// ---- edit_file ----

#[tokio::test]
async fn edit_file_replaces_exact_unique_text() {
    let ws = Workspace::new();
    ws.file("a.rs", "let a = 1;\nlet b = 1;\nlet c = 2;\n");

    assert_eq!(
        ws.ok(
            "edit_file",
            json!({"path": "a.rs", "old_string": "let c = 2;", "new_string": "let c = 3;"})
        )
        .await,
        "edited `a.rs`: 1 place changed\nfrom line 3"
    );
    let several = ws
        .error(
            "edit_file",
            json!({"path": "a.rs", "old_string": "= 1;", "new_string": "= 9;"}),
        )
        .await;
    assert!(
        several.starts_with("`old_string` occurs 2 times in `a.rs`"),
        "{several}"
    );
    assert_eq!(
        ws.ok(
            "edit_file",
            json!({"path": "a.rs", "old_string": "= 1;", "new_string": "= 9;", "replace_all": true})
        )
        .await,
        "edited `a.rs`: 2 places changed\nfrom line 1, 2 occurrences"
    );
    assert_eq!(
        std::fs::read_to_string(ws.path("a.rs")).unwrap(),
        "let a = 9;\nlet b = 9;\nlet c = 3;\n"
    );

    let missing = ws
        .error(
            "edit_file",
            json!({"path": "a.rs", "old_string": "let d", "new_string": "x"}),
        )
        .await;
    assert!(missing.starts_with("`old_string` was not found in `a.rs`"), "{missing}");
    assert!(
        ws.error(
            "edit_file",
            json!({"path": "a.rs", "old_string": "", "new_string": "x"})
        )
        .await
        .contains("use write_file")
    );
    assert!(
        ws.error(
            "edit_file",
            json!({"path": "a.rs", "old_string": "a", "new_string": "a"})
        )
        .await
        .contains("the same")
    );
    assert_eq!(
        ws.error(
            "edit_file",
            json!({"path": "b.rs", "old_string": "a", "new_string": "b"})
        )
        .await,
        "`b.rs` does not exist"
    );
    ws.file("latin1.txt", [0xE9, b'\n']);
    assert!(
        ws.error(
            "edit_file",
            json!({"path": "latin1.txt", "old_string": "a", "new_string": "b"})
        )
        .await
        .contains("not UTF-8")
    );
}

#[tokio::test]
async fn edit_file_matches_bare_line_ends_in_a_crlf_file() {
    let ws = Workspace::new();
    ws.file("w.txt", "one\r\ntwo\r\nthree\r\n");
    ws.ok(
        "edit_file",
        json!({"path": "w.txt", "old_string": "one\ntwo", "new_string": "1\n2"}),
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(ws.path("w.txt")).unwrap(),
        "1\r\n2\r\nthree\r\n",
        "line ends kept as CRLF"
    );
}

// ---- list_dir ----

#[tokio::test]
async fn list_dir_sorts_and_marks_directories() {
    let ws = Workspace::new();
    ws.file("b.txt", "");
    ws.file("a/inner.txt", "");
    ws.file(".hidden", "");
    std::fs::create_dir(ws.path("empty")).unwrap();

    assert_eq!(ws.ok("list_dir", json!({})).await, ".hidden\na/\nb.txt\nempty/");
    assert_eq!(ws.ok("list_dir", json!({"path": "a"})).await, "inner.txt");
    assert_eq!(ws.ok("list_dir", json!({"path": "empty"})).await, "(`empty` is empty)");
    assert!(
        ws.error("list_dir", json!({"path": "b.txt"}))
            .await
            .contains("is a file; use read_file")
    );
}

// ---- glob ----

#[tokio::test]
async fn glob_matches_paths_newest_first_and_skips_ignored_files() {
    let ws = Workspace::new();
    let now = SystemTime::now();
    for (index, path) in [
        "src/lib.rs",
        "src/deep/mod.rs",
        "main.rs",
        "target/gen.rs",
        ".github/ci.rs",
        "notes.md",
    ]
    .iter()
    .enumerate()
    {
        ws.file(path, "x");
        let file = std::fs::File::options().write(true).open(ws.path(path)).unwrap();
        file.set_modified(now - Duration::from_secs(100 - index as u64 * 10))
            .unwrap();
    }
    ws.file(".gitignore", "target/\n");
    ws.file(".git/hooks/x.rs", "x");

    assert_eq!(
        ws.ok("glob", json!({"pattern": "**/*.rs"})).await,
        ".github/ci.rs\nmain.rs\nsrc/deep/mod.rs\nsrc/lib.rs",
        "newest first; target/ is gitignored; .git is skipped; hidden directories are searched"
    );
    assert_eq!(
        ws.ok("glob", json!({"pattern": "*.rs"})).await,
        "main.rs",
        "`*` stays in its directory"
    );
    assert_eq!(
        ws.ok("glob", json!({"pattern": "*.rs", "path": "src"})).await,
        "src/lib.rs",
        "relative to `path`, shown from the root"
    );
    assert_eq!(
        ws.ok("glob", json!({"pattern": "*.py"})).await,
        "no file matches `*.py`"
    );
    assert!(
        ws.error("glob", json!({"pattern": "src/[x"}))
            .await
            .contains("is not a valid glob")
    );

    let mut capped = ToolRegistry::new();
    let mut glob = Glob::default();
    glob.max_results = 2;
    capped.register_typed(glob).unwrap();
    let ctx = ToolContext::new(ws.dir.path(), CancellationToken::new());
    let output = capped.call("glob", json!({"pattern": "**/*.rs"}), &ctx).await;
    assert_eq!(
        output.text_content(),
        ".github/ci.rs\nmain.rs\n[2 more matches; narrow the pattern]"
    );
}

// ---- Escapes ----

#[tokio::test]
async fn dot_dot_and_absolute_paths_outside_are_refused_by_every_tool() {
    let ws = Workspace::new();
    let secret = ws.outside.path().join("secret.txt");
    std::fs::write(&secret, "secret").unwrap();
    let outside_name = ws.outside.path().file_name().unwrap().to_str().unwrap().to_owned();
    let dot_dot = format!("../{outside_name}/secret.txt");
    let absolute = secret.to_str().unwrap().to_owned();

    for path in [dot_dot.as_str(), absolute.as_str()] {
        for (tool, input) in [
            ("read_file", json!({"path": path})),
            ("write_file", json!({"path": path, "content": "pwned"})),
            (
                "edit_file",
                json!({"path": path, "old_string": "secret", "new_string": "pwned"}),
            ),
            ("list_dir", json!({"path": path})),
            ("glob", json!({"pattern": "*", "path": path})),
        ] {
            let error = ws.error(tool, input).await;
            assert!(
                error.contains("is outside the working directory"),
                "{tool} {path}: {error}"
            );
        }
    }
    assert_eq!(
        std::fs::read_to_string(&secret).unwrap(),
        "secret",
        "nothing was written outside"
    );
}

#[tokio::test]
async fn links_that_lead_outside_are_refused() {
    let ws = Workspace::new();
    std::fs::write(ws.outside.path().join("secret.txt"), "secret").unwrap();
    assert!(
        link_dir(ws.outside.path(), &ws.path("door")),
        "a directory link could not be made"
    );

    // Through the link: reading, writing a new file below it, editing, listing, searching.
    for (tool, input) in [
        ("read_file", json!({"path": "door/secret.txt"})),
        ("write_file", json!({"path": "door/new.txt", "content": "x"})),
        ("write_file", json!({"path": "door/sub/new.txt", "content": "x"})),
        (
            "edit_file",
            json!({"path": "door/secret.txt", "old_string": "secret", "new_string": "x"}),
        ),
        ("list_dir", json!({"path": "door"})),
        ("glob", json!({"pattern": "*", "path": "door"})),
    ] {
        let error = ws.error(tool, input.clone()).await;
        assert!(
            error.contains("is outside the working directory"),
            "{tool} {input}: {error}"
        );
    }
    assert!(!ws.outside.path().join("new.txt").exists() && !ws.outside.path().join("sub").exists());
    assert_eq!(
        std::fs::read_to_string(ws.outside.path().join("secret.txt")).unwrap(),
        "secret"
    );

    // Seen from inside, the link is shown, not followed.
    assert_eq!(ws.ok("list_dir", json!({})).await, "door@");
    assert_eq!(
        ws.ok("glob", json!({"pattern": "**/*"})).await,
        "no file matches `**/*`"
    );

    // A link to a file outside, where the system lets the test make one.
    if link_file(&ws.outside.path().join("secret.txt"), &ws.path("leak.txt")) {
        assert!(
            ws.error("read_file", json!({"path": "leak.txt"}))
                .await
                .contains("outside the working directory")
        );
        assert!(
            ws.error("write_file", json!({"path": "leak.txt", "content": "x"}))
                .await
                .contains("outside")
        );
    } else {
        eprintln!("note: file links cannot be made here (Windows without Developer Mode); that case was not run");
    }
}

#[tokio::test]
async fn a_link_inside_the_working_directory_is_fine() {
    let ws = Workspace::new();
    ws.file("real/a.txt", "inside");
    assert!(link_dir(&ws.path("real"), &ws.path("alias")));
    assert_eq!(
        ws.ok("read_file", json!({"path": "alias/a.txt"})).await,
        "     1\tinside"
    );
}

#[tokio::test]
async fn a_place_the_person_granted_is_reached_by_every_file_tool_and_only_as_far_as_granted() {
    let states = fs::FileStates::default();
    let mut registry = ToolRegistry::new();
    fs::register_all_with(&mut registry, &states).unwrap();
    let work = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let ctx = ToolContext::new(work.path(), CancellationToken::new());
    std::fs::write(other.path().join("a.txt"), "outside\n").unwrap();
    let outside = std::fs::canonicalize(other.path()).unwrap();
    let file = outside.join("a.txt").display().to_string();

    let refused = registry.call("read_file", json!({"path": file}), &ctx).await;
    assert!(
        refused.is_error && refused.text_content().contains("outside the working directory"),
        "{}",
        refused.text_content()
    );

    // Read only: reading, listing and searching work, writing does not.
    states.grant(&outside, false, false).unwrap();
    assert!(!registry.call("read_file", json!({"path": file}), &ctx).await.is_error);
    let listed = registry
        .call("list_dir", json!({"path": outside.display().to_string()}), &ctx)
        .await;
    assert!(listed.text_content().contains("a.txt"), "{}", listed.text_content());
    let blocked = registry
        .call("write_file", json!({"path": file, "content": "x"}), &ctx)
        .await;
    assert!(
        blocked.is_error && blocked.text_content().contains("reading only"),
        "{}",
        blocked.text_content()
    );

    // Read and write: the write lands there, and a path that leaves the granted folder is still refused.
    states.grant(&outside, true, false).unwrap();
    let written = registry
        .call(
            "write_file",
            json!({"path": outside.join("b.txt").display().to_string(), "content": "new\n"}),
            &ctx,
        )
        .await;
    assert!(!written.is_error, "{}", written.text_content());
    assert_eq!(std::fs::read_to_string(other.path().join("b.txt")).unwrap(), "new\n");
    let escape = outside.join("..").join("elsewhere.txt").display().to_string();
    let escaped = registry
        .call("write_file", json!({"path": escape, "content": "x"}), &ctx)
        .await;
    assert!(escaped.is_error, "{}", escaped.text_content());

    // The turn ends: back to the working directory alone.
    states.end_turn();
    assert!(registry.call("read_file", json!({"path": file}), &ctx).await.is_error);
}
