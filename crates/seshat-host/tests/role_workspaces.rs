//! A role's own workspace (29.7): a clone of the project's repository for each role, with no way back but the host's hand-off.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use seshat_host::{Host, Role, RoleWorkspace, Team, TurnEvent, TurnRequest};
use seshat_model_api::{ScriptedModel, Turn};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Tester", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A project folder that is a git repository with one commit.
fn repo(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    git(folder, &["init", "--quiet"]);
    std::fs::write(folder.join("a.txt"), "first\n").unwrap();
    git(folder, &["add", "-A"]);
    git(folder, &["commit", "--quiet", "-m", "first"]);
}

/// A turn of `role` that writes `file` in its working folder.
async fn writes(host: &Host, project: &str, role: &str, file: &str) {
    let request = TurnRequest::new("go")
        .in_project(project.to_owned())
        .with_role("crew", role)
        .with_model(Arc::new(ScriptedModel::new(vec![
            Turn::tool_call(
                "c1",
                "write_file",
                json!({"path": file, "content": format!("by {role}\n")}),
            ),
            Turn::text("Done."),
        ])));
    let mut handle = host.start_turn(request).await.unwrap();
    let mut failed = None;
    while let Some(event) = tokio::time::timeout(Duration::from_secs(30), handle.events.recv())
        .await
        .expect("the turn went quiet")
    {
        if let TurnEvent::ToolResult {
            text, is_error: true, ..
        } = event
        {
            failed = Some(text);
        }
    }
    assert!(failed.is_none(), "{failed:?}");
}

fn setup(dir: &tempfile::TempDir, git_project: bool) -> (Host, String, std::path::PathBuf) {
    let host = Host::open(dir.path().join("data")).unwrap();
    let folder = dir.path().join("app");
    if git_project {
        repo(&folder);
    } else {
        std::fs::create_dir_all(&folder).unwrap();
    }
    let project = host.projects().add("App", &folder).unwrap();
    host.teams()
        .upsert(Team::new("crew", "Crew").in_project(&project.id))
        .unwrap();
    for id in ["dev", "qa"] {
        host.roles().upsert("crew", Role::new(id, id)).unwrap();
    }
    (host, project.id, folder)
}

#[tokio::test]
async fn each_role_works_in_a_clone_of_its_own_and_the_project_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project, folder) = setup(&dir, true);
    writes(&host, &project, "dev", "mine.txt").await;
    writes(&host, &project, "qa", "mine.txt").await;
    let base = dir.path().join("data-role-workspaces").join(&project).join("crew");
    // Each wrote in its own clone, which began as the project's last commit; the project's own folder has nothing of it.
    assert_eq!(
        std::fs::read_to_string(base.join("dev").join("mine.txt")).unwrap(),
        "by dev\n"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("qa").join("mine.txt")).unwrap(),
        "by qa\n"
    );
    // Git on Windows may have written the line ending its own way.
    assert_eq!(
        std::fs::read_to_string(base.join("dev").join("a.txt")).unwrap().trim(),
        "first"
    );
    assert!(!folder.join("mine.txt").exists());
    // A clone is on its own branch and has no remote to push to.
    assert_eq!(
        git(&base.join("dev"), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "role/crew/dev"
    );
    assert_eq!(git(&base.join("dev"), &["remote"]), "");
    // The next turn finds the same clone again.
    writes(&host, &project, "dev", "more.txt").await;
    assert!(base.join("dev").join("more.txt").exists() && base.join("dev").join("mine.txt").exists());
}

#[tokio::test]
async fn the_host_brings_a_roles_work_into_the_project_as_a_branch() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project, folder) = setup(&dir, true);
    assert!(host.role_handoff("crew", "dev").await.is_err(), "no workspace yet");
    writes(&host, &project, "dev", "mine.txt").await;
    let handoff = host.role_handoff("crew", "dev").await.unwrap();
    assert_eq!(
        (handoff.branch.as_str(), handoff.ahead, handoff.committed),
        ("role/crew/dev", 1, true)
    );
    // The branch is in the project's repository with the role's file; the person's checkout is untouched.
    assert_eq!(git(&folder, &["show", "role/crew/dev:mine.txt"]), "by dev");
    assert!(!folder.join("mine.txt").exists());
    // Nothing more to commit the second time, and the branch is the same.
    let again = host.role_handoff("crew", "dev").await.unwrap();
    assert_eq!((again.ahead, again.committed), (1, false));
}

#[tokio::test]
async fn a_shared_role_and_a_project_that_is_no_repository_work_in_the_projects_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project, folder) = setup(&dir, true);
    let mut shared = Role::new("ops", "ops");
    shared.workspace = RoleWorkspace::Shared;
    host.roles().upsert("crew", shared).unwrap();
    writes(&host, &project, "ops", "ops.txt").await;
    assert!(folder.join("ops.txt").exists());

    let other = tempfile::tempdir().unwrap();
    let (host, project, folder) = setup(&other, false);
    writes(&host, &project, "dev", "plain.txt").await;
    assert!(folder.join("plain.txt").exists());
}

#[tokio::test]
async fn a_refresh_gives_the_clone_the_projects_later_commits_and_undoes_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let (host, project, folder) = setup(&dir, true);
    assert!(host.role_refresh("crew", "dev").await.is_err(), "no workspace yet");
    writes(&host, &project, "dev", "mine.txt").await;
    let clone = dir
        .path()
        .join("data-role-workspaces")
        .join(&project)
        .join("crew")
        .join("dev");
    // Nothing new in the project: nothing taken.
    let none = host.role_refresh("crew", "dev").await.unwrap();
    assert_eq!((none.taken, none.conflicts.len()), (0, 0));
    // The person commits a new file: the clone takes it, and keeps the role's own work.
    std::fs::write(folder.join("later.txt"), "later\n").unwrap();
    git(&folder, &["add", "later.txt"]);
    git(&folder, &["commit", "--quiet", "-m", "later"]);
    let taken = host.role_refresh("crew", "dev").await.unwrap();
    assert_eq!((taken.taken, taken.conflicts.len()), (1, 0));
    assert_eq!(
        std::fs::read_to_string(clone.join("later.txt")).unwrap().trim(),
        "later"
    );
    assert!(clone.join("mine.txt").exists());
    // Both change the same line: the merge is undone and the file is named; the clone is as it was.
    std::fs::write(clone.join("a.txt"), "the role's line\n").unwrap();
    std::fs::write(folder.join("a.txt"), "the person's line\n").unwrap();
    git(&folder, &["commit", "--quiet", "-am", "person"]);
    let clash = host.role_refresh("crew", "dev").await.unwrap();
    assert_eq!(
        (clash.taken, clash.conflicts.as_slice()),
        (0, ["a.txt".to_owned()].as_slice())
    );
    assert_eq!(
        std::fs::read_to_string(clone.join("a.txt")).unwrap().trim(),
        "the role's line"
    );
    assert_eq!(git(&clone, &["status", "--porcelain"]), "");
}
