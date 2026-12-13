//! `enter_worktree` and `exit_worktree` on a repository made in a temporary folder. Needs `git` on the `PATH`; without it the test says
//! so and passes.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolOutput, WorkDir};
use seshat_tools_code::worktree::Worktrees;

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A call as the run makes it: in the directory the cell says now.
async fn call(tools: &[Arc<dyn Tool>], cell: &WorkDir, name: &str, input: Value) -> ToolOutput {
    let tool = tools.iter().find(|tool| tool.spec().name == name).unwrap();
    let ctx = ToolContext::new(cell.get(), CancellationToken::new()).with_extension(cell.clone());
    tool.call(input, &ctx).await
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, told in order: entering, working, refusing and leaving
async fn a_worktree_is_entered_worked_in_and_left_with_or_without_its_copy() {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
    {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "First"]);
    let repo = std::fs::canonicalize(&repo).unwrap();

    let changes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&changes);
    let worktrees =
        Worktrees::default().on_change(move |active| seen.lock().unwrap().push(active.map(|a| a.branch.clone())));
    let tools = worktrees.tools();
    let cell = WorkDir::new(&repo);

    // Leaving when not in one is said.
    let nothing = call(&tools, &cell, "exit_worktree", json!({})).await;
    assert!(
        nothing.is_error && nothing.text_content().contains("not in a worktree"),
        "{}",
        nothing.text_content()
    );

    // Entering: the cell moves into the copy, on a new branch, and the main checkout stays as it is.
    let entered = call(&tools, &cell, "enter_worktree", json!({"name": "try-it"})).await;
    assert!(!entered.is_error, "{}", entered.text_content());
    let copy = cell.get();
    assert!(
        copy.ends_with(".seshat/worktrees/try-it") || copy.ends_with(r".seshat\worktrees\try-it"),
        "{copy:?}"
    );
    assert!(copy.join("a.txt").exists());
    assert_eq!(git(&copy, &["branch", "--show-current"]).trim(), "seshat/try-it");
    let again = call(&tools, &cell, "enter_worktree", json!({})).await;
    assert!(
        again.is_error && again.text_content().contains("already in the worktree"),
        "{}",
        again.text_content()
    );
    // The folder of copies is not in the repository's status.
    assert_eq!(
        git(&repo, &["status", "--porcelain"]).trim(),
        "",
        "the main checkout shows nothing new"
    );

    // A change in the copy, committed there, is not in the main checkout.
    std::fs::write(copy.join("b.txt"), "two\n").unwrap();
    git(&copy, &["add", "b.txt"]);
    git(&copy, &["commit", "-q", "-m", "Work in the copy"]);
    assert!(!repo.join("b.txt").exists());

    // Removing a copy that has a commit nothing else has is refused; nothing moved.
    let refused = call(&tools, &cell, "exit_worktree", json!({"remove": true})).await;
    assert!(
        refused.is_error && refused.text_content().contains("no other branch has"),
        "{}",
        refused.text_content()
    );
    assert_eq!(cell.get(), copy, "a refused exit leaves the run where it was");

    // Keeping it: back in the checkout, the copy and the branch stay.
    let kept = call(&tools, &cell, "exit_worktree", json!({})).await;
    assert!(!kept.is_error, "{}", kept.text_content());
    assert_eq!(cell.get(), repo);
    assert!(copy.join("b.txt").exists());
    assert!(git(&repo, &["branch", "--list", "seshat/try-it"]).contains("seshat/try-it"));

    // Another one, with an uncommitted change: removing is refused until `discard`, then both go.
    call(
        &tools,
        &cell,
        "enter_worktree",
        json!({"name": "second", "branch": "scratch"}),
    )
    .await;
    let second = cell.get();
    std::fs::write(second.join("loose.txt"), "?\n").unwrap();
    let dirty = call(&tools, &cell, "exit_worktree", json!({"remove": true})).await;
    assert!(
        dirty.is_error && dirty.text_content().contains("not committed"),
        "{}",
        dirty.text_content()
    );
    let gone = call(&tools, &cell, "exit_worktree", json!({"remove": true, "discard": true})).await;
    assert!(!gone.is_error, "{}", gone.text_content());
    assert_eq!(cell.get(), repo);
    assert!(!second.exists());
    assert!(!git(&repo, &["branch", "--list", "scratch"]).contains("scratch"));

    // A host that cannot move the directory (no cell in the context) is told so, and a name that is not one is refused.
    let tool = tools.iter().find(|tool| tool.spec().name == "enter_worktree").unwrap();
    let bare = tool
        .call(json!({}), &ToolContext::new(&repo, CancellationToken::new()))
        .await;
    assert!(
        bare.is_error && bare.text_content().contains("cannot move"),
        "{}",
        bare.text_content()
    );
    let bad = call(&tools, &cell, "enter_worktree", json!({"name": "../escape"})).await;
    assert!(
        bad.is_error && bad.text_content().contains("letters, digits"),
        "{}",
        bad.text_content()
    );

    let log = changes.lock().unwrap().clone();
    assert_eq!(
        log,
        vec![Some("seshat/try-it".to_owned()), None, Some("scratch".to_owned()), None],
        "the host is told of every entry and exit"
    );
}
