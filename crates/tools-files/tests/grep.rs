//! The grep tool through the registry, in temporary directories.
#![cfg(feature = "search")]
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_files::fs::Grep;
use tempfile::TempDir;

fn workspace(files: &[(&str, &[u8])]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    dir
}

async fn grep_with(tool: Grep, dir: &TempDir, input: Value) -> ToolOutput {
    let mut registry = ToolRegistry::new();
    registry.register_typed(tool).unwrap();
    registry
        .call("grep", input, &ToolContext::new(dir.path(), CancellationToken::new()))
        .await
}

async fn grep(dir: &TempDir, input: Value) -> String {
    let output = grep_with(Grep::default(), dir, input).await;
    assert!(!output.is_error, "{}", output.text_content());
    output.text_content()
}

fn tree() -> TempDir {
    workspace(&[
        ("src/lib.rs", b"pub fn alpha() {}\nfn beta() {}\r\npub fn Gamma() {}\n"),
        ("src/deep/mod.rs", b"pub struct Alpha;\n"),
        ("README.md", b"alpha and beta\n"),
        ("target/out.rs", b"pub fn alpha_generated() {}\n"),
        (".gitignore", b"target/\n"),
        ("image.bin", b"pub fn alpha\0\x01\x02"),
    ])
}

#[tokio::test]
async fn finds_lines_sorted_by_path_and_skips_ignored_and_binary_files() {
    let dir = tree();
    assert_eq!(
        grep(&dir, json!({"pattern": r"pub fn \w+"})).await,
        "src/lib.rs:1: pub fn alpha() {}\nsrc/lib.rs:3: pub fn Gamma() {}",
        "target/ is gitignored and image.bin is binary"
    );
    assert_eq!(
        grep(&dir, json!({"pattern": "^fn beta"})).await,
        "src/lib.rs:2: fn beta() {}",
        "CRLF is not shown"
    );
}

#[tokio::test]
async fn case_glob_and_path_narrow_the_search() {
    let dir = tree();
    assert_eq!(
        grep(
            &dir,
            json!({"pattern": "alpha", "case_insensitive": true, "glob": "**/*.rs"})
        )
        .await,
        "src/deep/mod.rs:1: pub struct Alpha;\nsrc/lib.rs:1: pub fn alpha() {}"
    );
    assert_eq!(
        grep(&dir, json!({"pattern": "alpha", "glob": "*.md"})).await,
        "README.md:1: alpha and beta"
    );
    assert_eq!(
        grep(&dir, json!({"pattern": "Alpha", "path": "src/deep"})).await,
        "src/deep/mod.rs:1: pub struct Alpha;"
    );
    assert_eq!(
        grep(&dir, json!({"pattern": "beta", "path": "README.md"})).await,
        "README.md:1: alpha and beta"
    );
}

#[tokio::test]
async fn results_and_lines_are_capped() {
    let lines: String = (0..10).map(|n| format!("match {n}\n")).collect::<Vec<_>>().concat();
    let long = format!("match {}\n", "x".repeat(500));
    let dir = workspace(&[("a.txt", lines.as_bytes()), ("b.txt", long.as_bytes())]);

    let mut three = Grep::default();
    three.max_matches = 3;
    let capped = grep_with(three, &dir, json!({"pattern": "match"})).await;
    assert_eq!(
        capped.text_content(),
        "a.txt:1: match 0\na.txt:2: match 1\na.txt:3: match 2\n[more matches not shown; narrow the pattern, the path or the glob]"
    );
    let cut = grep(&dir, json!({"pattern": "x{100}"})).await;
    assert_eq!(cut, format!("b.txt:1: match {}...", "x".repeat(294)));
}

#[tokio::test]
async fn bad_input_is_an_error_the_model_can_read() {
    let dir = tree();
    let invalid = grep_with(Grep::default(), &dir, json!({"pattern": "fn ("})).await;
    assert!(
        invalid.is_error
            && invalid
                .text_content()
                .starts_with("`fn (` is not a valid regular expression")
    );
    let glob = grep_with(Grep::default(), &dir, json!({"pattern": "a", "glob": "[x"})).await;
    assert!(glob.is_error && glob.text_content().starts_with("the glob is not valid"));
    let outside = grep_with(Grep::default(), &dir, json!({"pattern": "a", "path": ".."})).await;
    assert!(outside.is_error && outside.text_content().contains("outside the working directory"));
    let missing = grep_with(Grep::default(), &dir, json!({"pattern": "a", "path": "nope"})).await;
    assert_eq!(missing.text_content(), "`nope` does not exist");
    assert_eq!(grep(&dir, json!({"pattern": "zebra"})).await, "no line matches `zebra`");
}
