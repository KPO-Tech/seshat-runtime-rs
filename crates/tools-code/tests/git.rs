//! The git tools on a repository made in a temporary folder: its status, its diffs and its commits, through the tools
//! as the model calls them. Needs `git` on the `PATH` (every CI runner has it); without it the tests say so and pass.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolOutput};
use seshat_tools_code::git::Git;

/// Whether `git` runs here.
fn git_here() -> bool {
    let found = Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    if !found {
        eprintln!("skipped: git is not on the PATH");
    }
    found
}

/// Runs `git` in `dir` with a fixed identity and no signing, failing the test if it fails.
fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Ana",
            "-c",
            "user.email=ana@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(["-c", "init.defaultBranch=main", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn call(tools: &[Arc<dyn Tool>], name: &str, dir: &Path, input: Value) -> ToolOutput {
    let tool = tools
        .iter()
        .find(|tool| tool.spec().name == name)
        .unwrap_or_else(|| panic!("no tool {name}"));
    tool.call(input, &ToolContext::new(dir, CancellationToken::new())).await
}

fn json_of(output: &ToolOutput) -> Value {
    assert!(!output.is_error, "{}", output.text_content());
    serde_json::from_str(&output.text_content()).unwrap()
}

/// A repository `work`, cloned from `origin`, one commit ahead of it and one behind, with a change of every kind.
fn repository(root: &Path) -> std::path::PathBuf {
    let origin = root.join("origin");
    std::fs::create_dir(&origin).unwrap();
    git(&origin, &["init", "-q"]);
    std::fs::write(origin.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(origin.join("old.txt"), "moved\n").unwrap();
    std::fs::write(origin.join("gone.txt"), "bye\n").unwrap();
    git(&origin, &["add", "."]);
    git(
        &origin,
        &["commit", "-q", "-m", "First commit", "-m", "Why it was made."],
    );
    git(root, &["clone", "-q", "origin", "work"]);
    let work = root.join("work");

    // One commit only `work` has, one only `origin` has.
    std::fs::write(work.join("mine.txt"), "mine\n").unwrap();
    git(&work, &["add", "mine.txt"]);
    git(&work, &["commit", "-q", "-m", "Mine"]);
    std::fs::write(origin.join("theirs.txt"), "theirs\n").unwrap();
    git(&origin, &["add", "theirs.txt"]);
    git(&origin, &["commit", "-q", "-m", "Theirs"]);
    git(&work, &["fetch", "-q"]);

    // Staged: a change and a rename; not staged: a change and a deletion; untracked: a file.
    std::fs::write(work.join("a.txt"), "one\nTWO\n").unwrap();
    git(&work, &["add", "a.txt"]);
    git(&work, &["mv", "old.txt", "new.txt"]);
    std::fs::write(work.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    std::fs::remove_file(work.join("gone.txt")).unwrap();
    std::fs::write(work.join("loose.txt"), "?\n").unwrap();
    work
}

#[tokio::test]
async fn the_status_says_the_branch_its_upstream_and_every_change() {
    if !git_here() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let work = repository(root.path());
    let tools = Git::new().tools();

    let status = json_of(&call(&tools, "git_status", &work, json!({})).await);
    assert_eq!(status["branch"], "main");
    assert_eq!(status["upstream"], "origin/main");
    assert_eq!(
        (status["ahead"].as_u64(), status["behind"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(status["clean"], false);
    let staged = &status["staged"];
    assert!(
        staged
            .as_array()
            .unwrap()
            .contains(&json!({"path": "a.txt", "kind": "modified"})),
        "{status}"
    );
    assert!(
        staged
            .as_array()
            .unwrap()
            .contains(&json!({"path": "new.txt", "kind": "renamed", "from": "old.txt"})),
        "{status}"
    );
    let unstaged = status["unstaged"].as_array().unwrap();
    assert!(
        unstaged.contains(&json!({"path": "a.txt", "kind": "modified"})),
        "{status}"
    );
    assert!(
        unstaged.contains(&json!({"path": "gone.txt", "kind": "deleted"})),
        "{status}"
    );
    assert_eq!(status["untracked"], json!(["loose.txt"]));

    // Limited to one file.
    let one = json_of(&call(&tools, "git_status", &work, json!({"path": "gone.txt"})).await);
    assert_eq!(one["staged"], json!([]));
    assert_eq!(one["unstaged"], json!([{"path": "gone.txt", "kind": "deleted"}]));
}

#[tokio::test]
async fn diffs_compare_the_tree_the_index_and_commits() {
    if !git_here() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let work = repository(root.path());
    let tools = Git::new().tools();

    let unstaged = call(&tools, "git_diff", &work, json!({"path": "a.txt"})).await;
    let text = unstaged.text_content();
    assert!(
        !unstaged.is_error && text.contains("+three") && !text.contains("+TWO"),
        "{text}"
    );
    let staged = call(&tools, "git_diff", &work, json!({"staged": true, "path": "a.txt"})).await;
    let text = staged.text_content();
    assert!(
        text.contains("-two") && text.contains("+TWO") && !text.contains("+three"),
        "{text}"
    );
    let stat = call(&tools, "git_diff", &work, json!({"staged": true, "stat_only": true})).await;
    let text = stat.text_content();
    assert!(
        text.contains("a.txt") && text.contains("rename old.txt => new.txt"),
        "{text}"
    );
    let between = call(&tools, "git_diff", &work, json!({"base": "main..origin/main"})).await;
    assert!(between.text_content().contains("+theirs"), "{}", between.text_content());
    let none = call(&tools, "git_diff", &work, json!({"path": "mine.txt"})).await;
    assert!(none.text_content().starts_with("No changes"), "{}", none.text_content());

    // Refused before git runs: an option given as a commit, a path outside the working directory.
    let option = call(&tools, "git_diff", &work, json!({"base": "--output=x.txt"})).await;
    assert!(option.is_error && option.text_content().contains("cannot start with `-`"));
    assert!(!work.join("x.txt").exists());
    let outside = call(&tools, "git_diff", &work, json!({"path": "../origin/a.txt"})).await;
    assert!(outside.is_error, "{}", outside.text_content());
}

#[tokio::test]
async fn the_log_lists_commits_newest_first_and_filters_them() {
    if !git_here() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let work = repository(root.path());
    let tools = Git::new().tools();

    let log = json_of(&call(&tools, "git_log", &work, json!({})).await);
    let subjects: Vec<&str> = log["commits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|commit| commit["subject"].as_str().unwrap())
        .collect();
    assert_eq!(subjects, ["Mine", "First commit"]);
    let first = &log["commits"][1];
    assert_eq!(first["author"], "Ana <ana@example.com>");
    assert_eq!(first["body"], "Why it was made.");
    assert_eq!(first["hash"].as_str().unwrap().len(), 40);

    let theirs = json_of(&call(&tools, "git_log", &work, json!({"revision": "main..origin/main"})).await);
    assert_eq!(theirs["count"], 1);
    assert_eq!(theirs["commits"][0]["subject"], "Theirs");
    let one = json_of(&call(&tools, "git_log", &work, json!({"limit": 1})).await);
    assert_eq!(one["count"], 1);
    let touching = json_of(&call(&tools, "git_log", &work, json!({"path": "mine.txt"})).await);
    assert_eq!(touching["count"], 1);
    let found = json_of(&call(&tools, "git_log", &work, json!({"grep": "First"})).await);
    assert_eq!(found["commits"][0]["subject"], "First commit");
}

#[tokio::test]
async fn a_folder_outside_a_repository_is_an_error_that_says_so() {
    if !git_here() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let plain = root.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let inside = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(&plain)
        .output()
        .unwrap();
    if inside.status.success() {
        eprintln!("skipped: the temporary folder is inside a repository on this machine");
        return;
    }
    let tools = Git::new().tools();
    let output = call(&tools, "git_status", &plain, json!({})).await;
    assert!(output.is_error, "{}", output.text_content());
    assert!(
        output.text_content().contains("not a git repository"),
        "{}",
        output.text_content()
    );
}

/// A repository with one commit, its identity and signing set in its own configuration (the tools read the
/// repository's configuration, not the test's `-c`).
fn small_repository(root: &Path) -> std::path::PathBuf {
    let work = root.join("small");
    std::fs::create_dir(&work).unwrap();
    git(&work, &["init", "-q"]);
    git(&work, &["config", "user.name", "Ana"]);
    git(&work, &["config", "user.email", "ana@example.com"]);
    git(&work, &["config", "commit.gpgsign", "false"]);
    git(&work, &["config", "core.autocrlf", "false"]);
    std::fs::write(work.join("tracked.txt"), "one\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "Start"]);
    work
}

/// The subjects of the commits, newest first, and the files the last one changed.
fn history(tools: &[Arc<dyn Tool>], work: &Path) -> impl std::future::Future<Output = Vec<String>> {
    let tools = tools.to_vec();
    let work = work.to_path_buf();
    async move {
        let log = json_of(&call(&tools, "git_log", &work, json!({})).await);
        log["commits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|commit| commit["subject"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn a_commit_takes_the_paths_given_or_every_tracked_change() {
    if !git_here() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let work = small_repository(root.path());
    let tools = Git::new().tools();
    let commit_tool = tools.iter().find(|tool| tool.spec().name == "git_commit").unwrap();
    assert!(!commit_tool.read_only(), "a commit changes the repository");

    // The paths given, a new file among them; another new file is left out.
    std::fs::create_dir(work.join("docs")).unwrap();
    std::fs::write(work.join("docs/new.txt"), "new\n").unwrap();
    std::fs::write(work.join("other.txt"), "other\n").unwrap();
    let message = "Add the docs\n\nWhy: they were missing.\n--amend is only text here.";
    let done = json_of(
        &call(
            &tools,
            "git_commit",
            &work,
            json!({"message": message, "paths": ["docs"]}),
        )
        .await,
    );
    assert_eq!(done["hash"].as_str().unwrap().len(), 40);
    assert_eq!(done["branch"], "main");
    assert!(done["summary"].as_str().unwrap().contains("1 file changed"), "{done}");
    let log = json_of(&call(&tools, "git_log", &work, json!({"limit": 1})).await);
    assert_eq!(log["commits"][0]["subject"], "Add the docs");
    assert_eq!(
        log["commits"][0]["body"], "Why: they were missing.\n--amend is only text here.",
        "the message kept whole"
    );
    let status = json_of(&call(&tools, "git_status", &work, json!({})).await);
    assert_eq!(status["untracked"], json!(["other.txt"]));

    // Every tracked change: the untracked file stays out.
    std::fs::write(work.join("tracked.txt"), "two\n").unwrap();
    json_of(
        &call(
            &tools,
            "git_commit",
            &work,
            json!({"message": "Change it", "all": true}),
        )
        .await,
    );
    let status = json_of(&call(&tools, "git_status", &work, json!({})).await);
    assert_eq!(
        (status["unstaged"].clone(), status["untracked"].clone()),
        (json!([]), json!(["other.txt"]))
    );
    assert_eq!(history(&tools, &work).await, ["Change it", "Add the docs", "Start"]);

    // Refused: nothing to commit (git's own words), an empty message, both ways of staging, a path outside.
    let nothing = call(&tools, "git_commit", &work, json!({"message": "Again"})).await;
    assert!(
        nothing.is_error && nothing.text_content().contains("nothing"),
        "{}",
        nothing.text_content()
    );
    let empty = call(&tools, "git_commit", &work, json!({"message": "  "})).await;
    assert!(empty.is_error && empty.text_content().contains("cannot be empty"));
    let both = call(
        &tools,
        "git_commit",
        &work,
        json!({"message": "x", "all": true, "paths": ["other.txt"]}),
    )
    .await;
    assert!(both.is_error && both.text_content().contains("not both"));
    let outside = call(
        &tools,
        "git_commit",
        &work,
        json!({"message": "x", "paths": ["../elsewhere"]}),
    )
    .await;
    assert!(outside.is_error, "{}", outside.text_content());
    assert_eq!(history(&tools, &work).await.len(), 3, "nothing more was committed");
}

#[tokio::test]
async fn branches_are_listed_created_and_switched_without_losing_work() {
    if !git_here() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let work = small_repository(root.path());
    let tools = Git::new().tools();

    let listed = json_of(&call(&tools, "git_branch", &work, json!({"action": "list"})).await);
    assert_eq!(listed["current"], "main");
    assert_eq!(listed["branches"].as_array().unwrap().len(), 1);

    // Created without switching, then created and switched.
    let made = call(&tools, "git_branch", &work, json!({"action": "create", "name": "kept"})).await;
    assert!(!made.is_error, "{}", made.text_content());
    let made = call(
        &tools,
        "git_branch",
        &work,
        json!({"action": "create", "name": "topic", "switch": true}),
    )
    .await;
    assert!(made.text_content().contains("switched"), "{}", made.text_content());
    let listed = json_of(&call(&tools, "git_branch", &work, json!({"action": "list"})).await);
    assert_eq!(listed["current"], "topic");
    let names: Vec<&str> = listed["branches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|branch| branch["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["kept", "main", "topic"]);

    // A change on `topic`, committed; back on `main` the file is as it was.
    std::fs::write(work.join("tracked.txt"), "topic\n").unwrap();
    json_of(&call(&tools, "git_commit", &work, json!({"message": "On topic", "all": true})).await);
    let back = call(&tools, "git_branch", &work, json!({"action": "switch", "name": "main"})).await;
    assert!(!back.is_error, "{}", back.text_content());
    assert_eq!(std::fs::read_to_string(work.join("tracked.txt")).unwrap(), "one\n");

    // A switch that would lose a change is refused by git, and the change stays.
    std::fs::write(work.join("tracked.txt"), "unsaved\n").unwrap();
    let lost = call(
        &tools,
        "git_branch",
        &work,
        json!({"action": "switch", "name": "topic"}),
    )
    .await;
    assert!(lost.is_error, "{}", lost.text_content());
    assert_eq!(std::fs::read_to_string(work.join("tracked.txt")).unwrap(), "unsaved\n");

    // Refused before git runs: a name like an option, a start like an option, no name.
    let option = call(&tools, "git_branch", &work, json!({"action": "create", "name": "-D"})).await;
    assert!(option.is_error && option.text_content().contains("cannot start with `-`"));
    let start = call(
        &tools,
        "git_branch",
        &work,
        json!({"action": "create", "name": "x", "start": "--orphan"}),
    )
    .await;
    assert!(start.is_error && start.text_content().contains("cannot start with `-`"));
    let unnamed = call(&tools, "git_branch", &work, json!({"action": "switch"})).await;
    assert!(unnamed.is_error && unnamed.text_content().contains("`name` is needed"));
}
