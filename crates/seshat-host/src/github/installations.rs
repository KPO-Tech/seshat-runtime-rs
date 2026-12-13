//! Where the app is installed (22.1c): the accounts and repositories the connected account reaches through it, and
//! whether each project's repository is among them. Only an account connected through the app has installations; a
//! request still waiting for an organization's owner is not among them (GitHub lists those to the app's private key
//! only, which the host does not have).

use reqwest::Url;
use serde::{Deserialize, Serialize};
use seshat_model_api::CancellationToken;

use super::repository::find;
use super::{Context, GitHubApp, GitHubError, GitHubSignIn};
use crate::store::platform::Projects;

/// The most projects looked at: each one asks git for its remotes.
const PROJECTS: usize = 100;

/// A repository an installation reaches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GitHubInstalledRepository {
    /// `owner/name`.
    pub full_name: String,
    /// Whether only some people see it.
    #[serde(default)]
    pub private: bool,
}

/// The app installed on one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
// Four independent facts GitHub states about an installation, each shown as it is: no state they would make together.
#[allow(clippy::struct_excessive_bools)]
pub struct GitHubInstallation {
    /// GitHub's id of the installation.
    pub id: u64,
    /// The login of the person or organization it is installed on.
    pub account: String,
    /// Whether that account is an organization.
    pub organization: bool,
    /// The address of its picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    /// Whether it was given every repository of the account, those made later included.
    pub all_repositories: bool,
    /// Whether the account's owner suspended it: nothing is reached through it then.
    pub suspended: bool,
    /// The page of GitHub where repositories are added to it or removed.
    pub manage_url: String,
    /// The repositories the connected person reaches through it.
    pub repositories: Vec<GitHubInstalledRepository>,
    /// Whether there are more than were read.
    pub truncated: bool,
    /// Why GitHub would not list its repositories.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl GitHubInstallation {
    /// Whether the repository `full_name` of `owner` is reached through this installation.
    fn reaches(&self, owner: &str, full_name: &str) -> bool {
        !self.suspended
            && (self
                .repositories
                .iter()
                .any(|repository| repository.full_name.eq_ignore_ascii_case(full_name))
                // A list cut short, of an installation that has them all: it is there, further than was read.
                || (self.truncated && self.all_repositories && self.account.eq_ignore_ascii_case(owner)))
    }
}

/// Every installation the connected account sees.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct GitHubInstallations {
    /// The page of GitHub that installs the app on another account.
    pub install_url: String,
    /// The installations: people first, then organizations, each by name.
    pub items: Vec<GitHubInstallation>,
    /// Whether there are more than were read.
    pub truncated: bool,
}

/// Whether the repository of a project is reached through an installation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct GitHubProjectAccess {
    /// The project's id.
    pub project: String,
    /// Its name.
    pub name: String,
    /// Its repository on GitHub, `owner/name`.
    pub repository: String,
    /// Whether an installation reaches it.
    pub reachable: bool,
    /// When it is not reached: the page of GitHub where access is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_url: Option<String>,
}

#[derive(Deserialize)]
struct ApiAccount {
    #[serde(default)]
    login: Option<String>,
    /// An enterprise has a `slug` and no `login`.
    #[serde(default)]
    slug: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct ApiInstallation {
    id: u64,
    account: ApiAccount,
    #[serde(default)]
    repository_selection: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    suspended_at: Option<String>,
}

impl Context {
    pub(super) async fn installations(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Option<GitHubInstallations>, GitHubError> {
        let access = self.access(cancel).await?;
        if access.method != GitHubSignIn::App {
            return Ok(None);
        }
        let app = self.config.app.as_ref().ok_or(GitHubError::NotConfigured)?;
        let install_url = self.config.install_url(app);
        let page = self
            .get_listed::<ApiInstallation>(
                &access.token,
                "/user/installations?per_page=100",
                "installations",
                access.generation,
                cancel,
            )
            .await?;
        let mut items = Vec::new();
        for installation in page.items {
            let suspended = installation.suspended_at.is_some();
            let (mut repositories, truncated, problem) = if suspended {
                (Vec::new(), false, None)
            } else {
                let path = format!("/user/installations/{}/repositories?per_page=100", installation.id);
                let listed = self
                    .get_listed::<GitHubInstalledRepository>(
                        &access.token,
                        &path,
                        "repositories",
                        access.generation,
                        cancel,
                    )
                    .await;
                match listed {
                    Ok(page) => (page.items, page.truncated, None),
                    // One installation GitHub will not list does not hide the others.
                    Err(GitHubError::Forbidden(why) | GitHubError::NotFound(why)) => (Vec::new(), false, Some(why)),
                    Err(error) => return Err(error),
                }
            };
            repositories.sort_by_key(|repository| repository.full_name.to_lowercase());
            let account = installation.account;
            items.push(GitHubInstallation {
                id: installation.id,
                organization: account.kind.as_deref() != Some("User"),
                account: account.login.or(account.slug).unwrap_or_default(),
                avatar_url: account.avatar_url,
                all_repositories: installation.repository_selection == "all",
                suspended,
                // A page the person is sent to is GitHub's own.
                manage_url: self
                    .config
                    .own(&installation.html_url)
                    .unwrap_or_else(|| install_url.clone()),
                repositories,
                truncated,
                problem,
            });
        }
        items.sort_by_key(|installation| (installation.organization, installation.account.to_lowercase()));
        Ok(Some(GitHubInstallations {
            install_url,
            items,
            truncated: page.truncated,
        }))
    }

    pub(super) async fn project_access(
        &self,
        projects: &dyn Projects,
        installations: &GitHubInstallations,
    ) -> Result<Vec<GitHubProjectAccess>, GitHubError> {
        let mut found = Vec::new();
        for project in projects
            .list()?
            .into_iter()
            .filter(|project| !project.archived)
            .take(PROJECTS)
        {
            // A project with no repository on GitHub has nothing to be given access to.
            let Ok((remote, _)) = find(project.path).await else {
                continue;
            };
            let repository = format!("{}/{}", remote.owner, remote.repo);
            let reachable = installations
                .items
                .iter()
                .any(|installation| installation.reaches(&remote.owner, &repository));
            let grant_url = (!reachable).then(|| {
                installations
                    .items
                    .iter()
                    .find(|installation| installation.account.eq_ignore_ascii_case(&remote.owner))
                    .map_or_else(
                        || installations.install_url.clone(),
                        |installation| installation.manage_url.clone(),
                    )
            });
            found.push(GitHubProjectAccess {
                project: project.id,
                name: project.name,
                repository,
                reachable,
                grant_url,
            });
        }
        Ok(found)
    }
}

/// The two addresses GitHub's pages are made from.
impl super::Config {
    /// The page that installs `app`.
    pub(super) fn install_url(&self, app: &GitHubApp) -> String {
        format!("{}/apps/{}/installations/new", self.web, app.slug)
    }

    /// `address`, when it is a page of GitHub itself.
    fn own(&self, address: &str) -> Option<String> {
        let origin = |text: &str| Url::parse(text).ok().map(|url| url.origin());
        let given = origin(address)?;
        (Some(given) == origin(&self.web)).then(|| address.to_owned())
    }
}
