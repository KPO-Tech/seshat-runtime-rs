//! A project's checks (14.20b): what is found in its files, what the person may keep, and the `run_checks` tool.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
use seshat_agent_tools::{CancellationToken, ToolContext, ToolOutput, ToolRegistry};
use seshat_tools_process::checks::{Check, CheckResult, RunChecks, detect, tail, validate};
use seshat_tools_process::shell::Shell;

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

fn pairs(checks: &[Check]) -> Vec<(&str, &str)> {
    checks.iter().map(|c| (c.name.as_str(), c.command.as_str())).collect()
}

#[test]
fn checks_are_found_from_the_project_files() {
    let empty = tempfile::tempdir().unwrap();
    assert!(detect(empty.path()).is_empty(), "nothing to go on, nothing proposed");

    let rust = tempfile::tempdir().unwrap();
    write(rust.path(), "Cargo.toml", "[package]\nname = \"x\"\n");
    assert_eq!(
        pairs(&detect(rust.path())),
        [
            ("lint", "cargo clippy --all-targets -- -D warnings"),
            ("test", "cargo test")
        ]
    );

    // The package manager of the lock file; npm's placeholder test is no test.
    let js = tempfile::tempdir().unwrap();
    write(
        js.path(),
        "package.json",
        r#"{"scripts": {"dev": "vite", "build": "vite build", "lint": "eslint .", "test": "echo \"Error: no test specified\" && exit 1"}}"#,
    );
    write(js.path(), "pnpm-lock.yaml", "");
    assert_eq!(
        pairs(&detect(js.path())),
        [("lint", "pnpm run lint"), ("build", "pnpm run build")]
    );

    let go = tempfile::tempdir().unwrap();
    write(go.path(), "go.mod", "module x\n");
    assert_eq!(
        pairs(&detect(go.path())),
        [
            ("lint", "go vet ./..."),
            ("test", "go test ./..."),
            ("build", "go build ./...")
        ]
    );

    let python = tempfile::tempdir().unwrap();
    write(
        python.path(),
        "pyproject.toml",
        "[tool.ruff]\n[tool.pytest.ini_options]\n",
    );
    assert_eq!(
        pairs(&detect(python.path())),
        [("lint", "ruff check ."), ("test", "pytest")]
    );

    // Two ecosystems at the root: a shared name says which one it is.
    let both = tempfile::tempdir().unwrap();
    write(both.path(), "Cargo.toml", "[workspace]\n");
    write(both.path(), "package.json", r#"{"scripts": {"test": "vitest"}}"#);
    write(
        both.path(),
        "Makefile",
        "build:\n\tcargo build\ncheck: build\n\tcargo xtask check\n",
    );
    assert_eq!(
        pairs(&detect(both.path())),
        [
            ("lint", "cargo clippy --all-targets -- -D warnings"),
            ("test (cargo)", "cargo test"),
            ("test (npm)", "npm run test"),
            ("check", "make check")
        ]
    );
}

#[test]
fn the_person_keeps_clean_checks_only() {
    let kept = validate(vec![Check::new("  test ", " cargo test  ")]).unwrap();
    assert_eq!(kept, [Check::new("test", "cargo test")]);
    assert!(validate(Vec::new()).unwrap().is_empty(), "no checks is a choice");
    for (checks, why) in [
        (vec![Check::new(" ", "cargo test")], "needs a name"),
        (vec![Check::new("test", "  ")], "has no command"),
        (vec![Check::new("test", "a"), Check::new("TEST", "b")], "two checks"),
        (vec![Check::new("x".repeat(41), "a")], "at most 40"),
        (
            (0..21).map(|i| Check::new(format!("c{i}"), "a")).collect(),
            "at most 20",
        ),
    ] {
        let error = validate(checks).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn the_tail_keeps_the_end_on_a_character_boundary() {
    assert_eq!(tail("short", 10), "short");
    assert_eq!(tail("ééééé", 2), "éé");
}

struct Run {
    registry: ToolRegistry,
    recorded: Arc<Mutex<Vec<Vec<CheckResult>>>>,
    dir: tempfile::TempDir,
}

impl Run {
    fn new(confirmed: Option<Vec<Check>>, found: Vec<Check>) -> Self {
        let recorded: Arc<Mutex<Vec<Vec<CheckResult>>>> = Arc::default();
        let kept = Arc::clone(&recorded);
        let tool =
            RunChecks::new(confirmed, found, Shell::detect()).on_run(Arc::new(move |results: &[CheckResult]| {
                kept.lock().unwrap().push(results.to_vec());
            }));
        let mut registry = ToolRegistry::new();
        registry.register_typed(tool).unwrap();
        Self {
            registry,
            recorded,
            dir: tempfile::tempdir().unwrap(),
        }
    }

    async fn call(&self, input: serde_json::Value) -> ToolOutput {
        let ctx = ToolContext::new(self.dir.path(), CancellationToken::new());
        self.registry.call("run_checks", input, &ctx).await
    }
}

#[tokio::test]
async fn unconfirmed_checks_run_nothing_and_say_where_to_confirm() {
    let run = Run::new(None, vec![Check::new("test", "cargo test")]);
    let output = run.call(json!({})).await;
    assert!(output.is_error);
    let text = output.text_content();
    assert!(
        text.contains("Nothing was run") && text.contains("- test: `cargo test`"),
        "{text}"
    );
    assert!(text.contains("project's page (Checks)"), "{text}");
    assert!(run.recorded.lock().unwrap().is_empty());

    let none = Run::new(Some(Vec::new()), Vec::new());
    let output = none.call(json!({})).await;
    assert!(output.is_error && output.text_content().contains("chose no checks"));
}

#[tokio::test]
async fn a_failing_check_is_reported_failing_with_its_output() {
    // `echo` and `exit` mean the same in a POSIX shell and in PowerShell, whichever is found.
    let run = Run::new(
        Some(vec![
            Check::new("build", "echo built"),
            Check::new("test", "echo one test failed; exit 3"),
        ]),
        Vec::new(),
    );
    let output = run.call(json!({})).await;
    assert!(output.is_error, "a failed check makes the answer an error");
    let text = output.text_content();
    assert!(text.starts_with("1 of 2 checks FAILED"), "{text}");
    assert!(text.contains("passed build: `echo built` (exit code 0,"), "{text}");
    assert!(
        text.contains("FAILED test: `echo one test failed; exit 3` (exit code 3,"),
        "{text}"
    );
    assert!(text.contains("--- the end of `test` ---\none test failed"), "{text}");
    assert!(
        !text.contains("the end of `build`"),
        "a passed check's output is not repeated: {text}"
    );

    let recorded = run.recorded.lock().unwrap();
    let results = &recorded[0];
    assert_eq!(results.len(), 2);
    assert!(results[0].passed && results[0].exit_code == Some(0));
    assert!(!results[1].passed && results[1].exit_code == Some(3));
    assert_eq!(results[1].stdout_tail, "one test failed");
    let structured = output.structured.unwrap();
    assert_eq!(structured["results"][1]["passed"], false);
}

#[tokio::test]
async fn only_the_named_checks_run_and_an_unknown_name_is_refused() {
    let run = Run::new(
        Some(vec![Check::new("build", "echo built"), Check::new("test", "exit 1")]),
        Vec::new(),
    );
    let output = run.call(json!({"only": ["build"]})).await;
    assert!(!output.is_error, "{}", output.text_content());
    assert!(output.text_content().starts_with("all 1 checks passed"));

    let output = run.call(json!({"only": ["deploy"]})).await;
    assert!(output.is_error);
    assert!(
        output
            .text_content()
            .contains("no check `deploy`; this project's checks: build, test")
    );
    assert_eq!(run.recorded.lock().unwrap().len(), 1, "a refused call records nothing");
}
