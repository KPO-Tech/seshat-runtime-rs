//! What is read of a project's repository.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use seshat_model_api::CancellationToken;

use super::{Context, GitHubError, GitHubRemote, GitHubSignIn, remote};
use crate::store::platform::Projects;

/// A list read from GitHub.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct GitHubPage<T> {
    /// What was read.
    pub items: Vec<T>,
    /// Whether there is more than was read.
    pub truncated: bool,
}

impl<T> GitHubPage<T> {
    pub(super) fn new(items: Vec<T>, truncated: bool) -> Self {
        Self { items, truncated }
    }
}

/// What the connected account may do in a repository.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct GitHubRights {
    /// Administer it.
    pub admin: bool,
    /// Write to it.
    pub push: bool,
    /// Read it.
    pub pull: bool,
}

/// A repository on GitHub.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct GitHubRepository {
    /// The account or organization that owns it.
    pub owner: String,
    /// Its name.
    pub name: String,
    /// `owner/name`.
    pub full_name: String,
    /// What its owner says of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether only some people see it.
    pub private: bool,
    /// Whether it is a copy of another.
    pub fork: bool,
    /// Whether it is read-only for everyone.
    pub archived: bool,
    /// The branch it opens on.
    pub default_branch: String,
    /// Its page on GitHub.
    pub html_url: String,
    /// What the connected account may do there, when GitHub says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rights: Option<GitHubRights>,
}

/// A branch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct GitHubBranch {
    /// Its name.
    pub name: String,
    /// The commit it points at.
    pub sha: String,
    /// Whether rules protect it.
    pub protected: bool,
}

/// Why a project's repository is not shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RepositoryProblem {
    /// `not_a_git_repository`, `no_remote` (no remote on GitHub), `several_remotes` (several, none `origin`) or
    /// `not_accessible` (GitHub shows no such repository to this account).
    pub kind: &'static str,
    /// What to tell the person.
    pub message: String,
    /// Where to install the app on more repositories, when that may be why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_url: Option<String>,
}

/// The GitHub repository of a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ProjectRepository {
    /// The remote that was chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<GitHubRemote>,
    /// The project's other GitHub remotes.
    pub other_remotes: Vec<GitHubRemote>,
    /// The repository, as GitHub describes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<GitHubRepository>,
    /// Why there is no repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<RepositoryProblem>,
}

#[derive(Deserialize)]
struct ApiOwner {
    login: String,
}

#[derive(Deserialize)]
struct ApiRepository {
    owner: ApiOwner,
    name: String,
    full_name: String,
    #[serde(default)]
    description: Option<String>,
    private: bool,
    #[serde(default)]
    fork: bool,
    #[serde(default)]
    archived: bool,
    default_branch: String,
    html_url: String,
    #[serde(default)]
    permissions: Option<GitHubRights>,
}

impl From<ApiRepository> for GitHubRepository {
    fn from(api: ApiRepository) -> Self {
        Self {
            owner: api.owner.login,
            name: api.name,
            full_name: api.full_name,
            description: api.description.filter(|text| !text.is_empty()),
            private: api.private,
            fork: api.fork,
            archived: api.archived,
            default_branch: api.default_branch,
            html_url: api.html_url,
            rights: api.permissions,
        }
    }
}

#[derive(Deserialize)]
struct ApiCommit {
    sha: String,
}

#[derive(Deserialize)]
struct ApiBranch {
    name: String,
    commit: ApiCommit,
    #[serde(default)]
    protected: bool,
}

/// The remote chosen for a folder and the others, or why none is.
type Found = Result<(GitHubRemote, Vec<GitHubRemote>), (RepositoryProblem, Vec<GitHubRemote>)>;

fn unavailable(kind: &'static str, message: impl Into<String>) -> RepositoryProblem {
    RepositoryProblem {
        kind,
        message: message.into(),
        install_url: None,
    }
}

pub(super) async fn find(dir: PathBuf) -> Found {
    let remotes = remote::read(&dir)
        .await
        .map_err(|said| (unavailable("not_a_git_repository", said), Vec::new()))?;
    match remote::choose(remotes) {
        (Some(chosen), others) => Ok((chosen, others)),
        (None, others) if others.is_empty() => Err((
            unavailable("no_remote", "the project has no git remote on github.com"),
            others,
        )),
        (None, others) => Err((
            unavailable(
                "several_remotes",
                "the project has several GitHub remotes and none is named `origin`",
            ),
            others,
        )),
    }
}

pub(super) fn folder(projects: &dyn Projects, project: &str) -> Result<PathBuf, GitHubError> {
    projects
        .get(project)?
        .map(|project| project.path)
        .ok_or_else(|| GitHubError::NotFound(format!("there is no project `{project}`")))
}

impl Context {
    pub(super) async fn project_repository(
        &self,
        projects: &dyn Projects,
        project: &str,
        cancel: &CancellationToken,
    ) -> Result<ProjectRepository, GitHubError> {
        let (chosen, others) = match find(folder(projects, project)?).await {
            Ok(found) => found,
            Err((problem, others)) => {
                return Ok(ProjectRepository {
                    remote: None,
                    other_remotes: others,
                    repository: None,
                    problem: Some(problem),
                });
            }
        };
        let access = self.access(cancel).await?;
        let path = format!("/repos/{}/{}", chosen.owner, chosen.repo);
        let read = self
            .get_json::<ApiRepository>(&access.token, &path, Some(access.generation), cancel)
            .await;
        let (repository, problem) = match read {
            Ok(repository) => (Some(repository.into()), None),
            // GitHub answers "not found" for a repository an account may not see.
            Err(GitHubError::NotFound(_)) => {
                let install_url = self
                    .config
                    .app
                    .as_ref()
                    .filter(|_| access.method == GitHubSignIn::App)
                    .map(|app| self.config.install_url(app));
                let mut problem = unavailable(
                    "not_accessible",
                    format!(
                        "GitHub shows no repository `{}/{}` to this account",
                        chosen.owner, chosen.repo
                    ),
                );
                problem.install_url = install_url;
                (None, Some(problem))
            }
            Err(error) => return Err(error),
        };
        Ok(ProjectRepository {
            remote: Some(chosen),
            other_remotes: others,
            repository,
            problem,
        })
    }

    pub(super) async fn branches(
        &self,
        projects: &dyn Projects,
        project: &str,
        cancel: &CancellationToken,
    ) -> Result<GitHubPage<GitHubBranch>, GitHubError> {
        let (chosen, _) = find(folder(projects, project)?)
            .await
            .map_err(|(problem, _)| GitHubError::NoRepository(problem.message))?;
        let access = self.access(cancel).await?;
        let path = format!("/repos/{}/{}/branches?per_page=100", chosen.owner, chosen.repo);
        let page = self
            .get_pages::<ApiBranch>(&access.token, &path, access.generation, cancel)
            .await?;
        let branches = page
            .items
            .into_iter()
            .map(|branch| GitHubBranch {
                name: branch.name,
                sha: branch.commit.sha,
                protected: branch.protected,
            })
            .collect();
        Ok(GitHubPage::new(branches, page.truncated))
    }
}
