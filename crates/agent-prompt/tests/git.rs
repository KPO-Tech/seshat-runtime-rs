//! The git block, against real repositories in temporary folders. They need the `git` program; without it each test
//! returns at once (the block is `None` then, which is its own rule, tested by the first test).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Stdio};

use seshat_agent_prompt::git_context;

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

/// A repository on `main` with one commit.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(dir.path().join("tracked.txt"), "one").unwrap();
    git(dir.path(), &["add", "tracked.txt"]);
    git(dir.path(), &["commit", "-q", "-m", "first"]);
    dir
}

#[test]
fn a_folder_that_is_not_a_repository_has_no_git_block() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(git_context(dir.path()), None);
    assert_eq!(git_context(Path::new("")), None);
    assert_eq!(git_context(&dir.path().join("does-not-exist")), None);
}

#[test]
fn a_clean_repository_says_so() {
    if !git_available() {
        return;
    }
    let dir = repo();
    assert_eq!(
        git_context(dir.path()).unwrap(),
        "# Git\n\nbranch: main\nworking tree: clean"
    );
}

#[test]
fn changes_are_counted_and_no_file_is_named() {
    if !git_available() {
        return;
    }
    let dir = repo();
    std::fs::write(dir.path().join("tracked.txt"), "two").unwrap();
    std::fs::write(dir.path().join("secret-plan.txt"), "x").unwrap();
    std::fs::write(dir.path().join("other-secret.txt"), "x").unwrap();
    let block = git_context(dir.path()).unwrap();
    assert!(
        block.contains("working tree: 1 modified or staged, 2 untracked"),
        "{block}"
    );
    assert!(
        !block.contains("secret") && !block.contains("tracked.txt"),
        "a file name is repository content: {block}"
    );
}

#[test]
fn a_branch_name_that_is_not_plainly_a_name_never_reaches_the_prompt() {
    if !git_available() {
        return;
    }
    let dir = repo();
    git(dir.path(), &["checkout", "-q", "-b", "x$(echo-pwned)"]);
    let block = git_context(dir.path()).unwrap();
    assert!(block.contains("branch: (unnamed)"), "{block}");
    assert!(!block.contains("pwned"));
    git(dir.path(), &["checkout", "-q", "-b", "feature/ok-1.2_x"]);
    assert!(git_context(dir.path()).unwrap().contains("branch: feature/ok-1.2_x"));
    let long = "b".repeat(81);
    git(dir.path(), &["checkout", "-q", "-b", &long]);
    assert!(
        git_context(dir.path()).unwrap().contains("branch: (unnamed)"),
        "more than 80 characters"
    );
}

#[test]
fn a_detached_head_is_said_so() {
    if !git_available() {
        return;
    }
    let dir = repo();
    git(dir.path(), &["checkout", "-q", "--detach"]);
    assert!(git_context(dir.path()).unwrap().contains("branch: (detached HEAD)"));
}

#[test]
fn a_repository_with_no_commit_yet_still_has_a_branch() {
    if !git_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "trunk"]);
    let block = git_context(dir.path()).unwrap();
    assert!(
        block.contains("branch: trunk") && block.contains("working tree: clean"),
        "{block}"
    );
}
