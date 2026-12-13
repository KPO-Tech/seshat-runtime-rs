//! A role's own workspace (29.7): a local clone of the project's repository, so that two roles never edit the same files, and a
//! role in an isolated place sees nothing but its own copy.
//!
//! The clone is made once, the first time the role works in the project, in a folder **beside** the host's data folder (`<data>-role-workspaces/<project>/
//! <team>/<role>`: the data folder holds the secrets and is kept apart, so a place that mounts it is refused full access), on a branch of its own, `role/<team>/<role>`, from what the project's repository has committed. It copies the
//! objects (no hard link: a box that can write to them could not corrupt the original) and has **no remote**, so the role cannot
//! push into the project's repository. Its work comes back by the host's hand: [`Host::role_handoff`] commits what the role left
//! and fetches its branch into the project's repository, where the person or the lead merges it. A project that is not a git
//! repository has no clone to make: the role works in the project's folder, as before.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::host::Host;
use crate::project::pull_request::git;
use crate::util::{invalid, safe_component};

/// Where a role's files are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RoleWorkspace {
    /// A clone of its own when the project is a git repository, else the project's folder. The default: two roles do not step on
    /// each other.
    #[default]
    Own,
    /// The project's folder, shared with whoever else works in it.
    Shared,
}

/// What came back from a role's workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Handoff {
    /// The branch of the project's repository that now holds the role's work.
    pub branch: String,
    /// How many commits it holds that the project's current branch does not.
    pub ahead: usize,
    /// Whether the host had to commit what the role left uncommitted.
    pub committed: bool,
}

/// What a refresh of a role's clone did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Refresh {
    /// How many commits of the project the role's branch took (0 when it was up to date or the merge conflicted).
    pub taken: usize,
    /// The files in conflict when the merge was undone; empty otherwise.
    pub conflicts: Vec<String>,
}

/// The branch of a role.
#[must_use]
pub fn role_branch(team: &str, role: &str) -> String {
    format!("role/{team}/{role}")
}

impl Host {
    fn role_workspace_path(&self, project: &str, team: &str, role: &str) -> seshat_core_types::Result<PathBuf> {
        // Beside the data folder, never in it: that folder holds the secrets and is a protected place (31.E8), and a box that
        // mounts something under it may not be given full access.
        let name = self
            .data_dir
            .file_name()
            .map_or_else(|| "seshat".to_owned(), |name| name.to_string_lossy().into_owned());
        let base = self
            .data_dir
            .parent()
            .unwrap_or(&self.data_dir)
            .join(format!("{name}-role-workspaces"));
        Ok(base
            .join(safe_component(project)?)
            .join(safe_component(team)?)
            .join(safe_component(role)?))
    }

    /// The folder the role works in for the project at `project_dir`: its clone (made now if it is not there yet), or `None` when
    /// the project is not a git repository with a commit.
    ///
    /// # Errors
    /// The clone could not be made.
    pub(crate) async fn role_workspace(
        &self,
        project_dir: &Path,
        project: &str,
        team: &str,
        role: &str,
    ) -> seshat_core_types::Result<Option<PathBuf>> {
        let target = self.role_workspace_path(project, team, role)?;
        if target.join(".git").exists() {
            return Ok(Some(target));
        }
        if git(project_dir, &["rev-parse", "--verify", "HEAD"]).await.is_err() {
            return Ok(None);
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| crate::util::storage(format!("`{}` could not be created", parent.display()), e))?;
        }
        let from = project_dir.to_string_lossy().into_owned();
        let to = target.to_string_lossy().into_owned();
        let parent = target.parent().unwrap_or(project_dir);
        git(parent, &["clone", "--local", "--no-hardlinks", "--quiet", &from, &to])
            .await
            .map_err(|why| invalid(format!("the workspace of `{role}` could not be cloned: {why}")))?;
        git(&target, &["checkout", "--quiet", "-b", &role_branch(team, role)])
            .await
            .map_err(|why| invalid(format!("the branch of `{role}` could not be made: {why}")))?;
        // No way back into the project's repository but the host's own fetch.
        git(&target, &["remote", "remove", "origin"])
            .await
            .map_err(|why| invalid(format!("the workspace of `{role}` could not be cut off: {why}")))?;
        Ok(Some(target))
    }

    /// Brings a role's work into the project's repository: what the role left uncommitted is committed on its branch, and the
    /// branch is fetched into the project's repository as `role/<team>/<role>`, where it is merged by hand.
    ///
    /// # Errors
    /// The team has no project, the role has no workspace yet, or git refuses.
    pub async fn role_handoff(&self, team: &str, role: &str) -> seshat_core_types::Result<Handoff> {
        let found = self
            .teams
            .get(team)?
            .ok_or_else(|| invalid(format!("there is no team `{team}`")))?;
        let project_id = found
            .project
            .ok_or_else(|| invalid(format!("the team `{team}` works in no project")))?;
        let project = self
            .projects
            .get(&project_id)?
            .ok_or_else(|| invalid(format!("there is no project `{project_id}`")))?;
        let workspace = self.role_workspace_path(&project_id, team, role)?;
        if !workspace.join(".git").exists() {
            return Err(invalid(format!("`{role}` has no workspace of its own in this project")));
        }
        let branch = role_branch(team, role);
        let committed = commit_leftovers(&workspace, role).await?;
        let from = workspace.to_string_lossy().into_owned();
        git(
            &project.path,
            &[
                "fetch",
                "--quiet",
                &from,
                &format!("+refs/heads/{branch}:refs/heads/{branch}"),
            ],
        )
        .await
        .map_err(|why| invalid(format!("the work of `{role}` could not be fetched: {why}")))?;
        let ahead = git(&project.path, &["rev-list", "--count", &format!("HEAD..{branch}")])
            .await
            .map_err(invalid)?
            .parse()
            .unwrap_or(0);
        Ok(Handoff {
            branch,
            ahead,
            committed,
        })
    }

    /// Gives a role's clone what the project has committed since: what the role left is committed, then the project's current
    /// commit is merged into the role's branch. A merge that conflicts is undone, so the clone is never left half merged, and
    /// the files in conflict are named for the person or the lead.
    ///
    /// # Errors
    /// The team has no project, the role has no workspace yet, or git refuses.
    pub async fn role_refresh(&self, team: &str, role: &str) -> seshat_core_types::Result<Refresh> {
        let found = self
            .teams
            .get(team)?
            .ok_or_else(|| invalid(format!("there is no team `{team}`")))?;
        let project_id = found
            .project
            .ok_or_else(|| invalid(format!("the team `{team}` works in no project")))?;
        let project = self
            .projects
            .get(&project_id)?
            .ok_or_else(|| invalid(format!("there is no project `{project_id}`")))?;
        let workspace = self.role_workspace_path(&project_id, team, role)?;
        if !workspace.join(".git").exists() {
            return Err(invalid(format!("`{role}` has no workspace of its own in this project")));
        }
        commit_leftovers(&workspace, role).await?;
        let from = project.path.to_string_lossy().into_owned();
        git(&workspace, &["fetch", "--quiet", &from, "HEAD"])
            .await
            .map_err(|why| invalid(format!("the project's changes could not be fetched: {why}")))?;
        let behind: usize = git(&workspace, &["rev-list", "--count", "HEAD..FETCH_HEAD"])
            .await
            .map_err(invalid)?
            .parse()
            .unwrap_or(0);
        if behind == 0 {
            return Ok(Refresh {
                taken: 0,
                conflicts: Vec::new(),
            });
        }
        let who = format!("user.name={role}");
        let merged = git(
            &workspace,
            &[
                "-c",
                &who,
                "-c",
                "user.email=role@seshat.local",
                "merge",
                "--quiet",
                "--no-edit",
                "FETCH_HEAD",
            ],
        )
        .await;
        if merged.is_ok() {
            return Ok(Refresh {
                taken: behind,
                conflicts: Vec::new(),
            });
        }
        let conflicts = git(&workspace, &["diff", "--name-only", "--diff-filter=U"])
            .await
            .map(|names| names.lines().map(str::to_owned).collect())
            .unwrap_or_default();
        git(&workspace, &["merge", "--abort"])
            .await
            .map_err(|why| invalid(format!("the merge could not be undone: {why}")))?;
        Ok(Refresh { taken: 0, conflicts })
    }
}

/// Commits what a role left in its clone; whether there was anything.
async fn commit_leftovers(workspace: &Path, role: &str) -> seshat_core_types::Result<bool> {
    let dirty = !git(workspace, &["status", "--porcelain"])
        .await
        .map_err(invalid)?
        .is_empty();
    if dirty {
        git(workspace, &["add", "-A"]).await.map_err(invalid)?;
        let who = format!("user.name={role}");
        git(
            workspace,
            &[
                "-c",
                &who,
                "-c",
                "user.email=role@seshat.local",
                "commit",
                "--quiet",
                "-m",
                &format!("work of {role} (handed off by the host)"),
            ],
        )
        .await
        .map_err(invalid)?;
    }
    Ok(dirty)
}
