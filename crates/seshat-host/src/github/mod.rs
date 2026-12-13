//! GitHub (22.1a): the one place of the host that talks to GitHub. A person connects an account, through a GitHub App's
//! device flow or with a token they paste, and the host reads the repository of a project with it.
//!
//! The tokens are a secret of the host ([`Secrets`], `github:account`): nothing here gives one back or puts one in an
//! error or a `Debug` text, and a request that carries one goes to GitHub's own API address only, or to the hosted MCP
//! server of a connector the program marked as served by the account. What the agent may do with the account is a
//! setting of its own ([`GitHubAgentAccess`]): read, or nothing.
//!
//! ```no_run
//! use seshat_host::{CancellationToken, GitHubApp, Host};
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let host = Host::open("data")?.with_github_app(GitHubApp::new("Iv23liExample", "my-app"));
//! let code = host.github().start_sign_in().await?;
//! println!("Type {} at {}", code.user_code, code.verification_url);
//! let account = host.github().finish_sign_in(&code, &CancellationToken::new()).await?;
//! println!("Connected as {}", account.login);
//! # Ok(())
//! # }
//! ```

mod account;
mod agent;
mod client;
mod error;
mod history;
mod installations;
mod lines;
mod read;
mod remote;
mod repository;
mod threads;
mod track;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_model_api::CancellationToken;

pub(crate) use self::account::SECRET as ACCOUNT_SECRET;
pub use self::account::{GitHubAccount, GitHubCode, GitHubSignIn};
pub use self::agent::GitHubAgentAccess;
pub(crate) use self::agent::guarded;
pub use self::error::GitHubError;
pub use self::installations::{
    GitHubInstallation, GitHubInstallations, GitHubInstalledRepository, GitHubProjectAccess,
};
pub use self::read::{GitHubFilter, GitHubRead};
pub use self::remote::GitHubRemote;
pub use self::repository::{
    GitHubBranch, GitHubPage, GitHubRepository, GitHubRights, ProjectRepository, RepositoryProblem,
};
pub use self::track::GitHubPullCandidate;
use crate::host::Host;
use crate::store::secrets::Secrets;

/// Where people sign in.
const WEB: &str = "https://github.com";
/// Where the API answers.
const API: &str = "https://api.github.com";

/// The GitHub App a program signs people in with. Both values are public identifiers: the device flow needs no client
/// secret, and the host holds none.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GitHubApp {
    /// The app's client id.
    pub client_id: String,
    /// The app's short name, as in `github.com/apps/<slug>`.
    pub slug: String,
}

impl GitHubApp {
    /// The app with this client id and short name.
    #[must_use]
    pub fn new(client_id: impl Into<String>, slug: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            slug: slug.into(),
        }
    }
}

/// What a program chose: the app, and the addresses.
#[derive(Clone)]
struct Config {
    app: Option<GitHubApp>,
    web: String,
    api: String,
}

/// What every GitHub operation of a host shares.
#[derive(Default)]
struct Shared {
    /// The one client, made at the first request with the host's egress policy.
    http: OnceLock<EgressClient>,
    memory: Mutex<Memory>,
    /// Held while the tokens are renewed: a refresh token is used once.
    refreshing: tokio::sync::Mutex<()>,
}

/// What is remembered about the connected account while the host runs.
#[derive(Default)]
struct Memory {
    /// Grows when the account changes: what was started for the one before writes nothing.
    generation: u64,
    cache: client::Cache,
    /// No request leaves before this time (seconds since 1970): GitHub said the limit was reached.
    limited_until: u64,
}

/// The GitHub side of a host's parts.
pub(crate) struct GitHubState {
    config: Config,
    shared: Arc<Shared>,
}

impl Default for GitHubState {
    fn default() -> Self {
        Self {
            config: Config {
                app: None,
                web: WEB.to_owned(),
                api: API.to_owned(),
            },
            shared: Arc::default(),
        }
    }
}

/// What a GitHub operation works with, owned: a renewal of the tokens goes on when its caller goes away.
#[derive(Clone)]
struct Context {
    config: Config,
    secrets: Arc<dyn Secrets>,
    egress: Arc<EgressPolicy>,
    shared: Arc<Shared>,
}

impl Context {
    fn memory(&self) -> MutexGuard<'_, Memory> {
        // Each update leaves the memory whole: a poisoned lock holds consistent data.
        self.shared.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The GitHub account of a host, and what it reads with it.
#[derive(Clone, Copy)]
pub struct GitHub<'a> {
    host: &'a Host,
}

impl std::fmt::Debug for GitHub<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHub").finish_non_exhaustive()
    }
}

impl Host {
    /// The GitHub account and what is read with it.
    #[must_use]
    pub fn github(&self) -> GitHub<'_> {
        GitHub { host: self }
    }

    /// The GitHub App people sign in with (the program's choice). Without one, only a pasted token connects an account.
    #[must_use]
    pub fn with_github_app(mut self, app: GitHubApp) -> Self {
        self.github.config.app = Some(app);
        self
    }

    /// Other addresses than `github.com` and `api.github.com`: a test's own server.
    #[must_use]
    pub fn with_github_urls(mut self, web: impl Into<String>, api: impl Into<String>) -> Self {
        web.into().trim_end_matches('/').clone_into(&mut self.github.config.web);
        api.into().trim_end_matches('/').clone_into(&mut self.github.config.api);
        self
    }
}

impl GitHub<'_> {
    fn context(self) -> Context {
        Context {
            config: self.host.github.config.clone(),
            secrets: Arc::clone(&self.host.secrets),
            egress: self.host.egress(),
            shared: Arc::clone(&self.host.github.shared),
        }
    }

    /// The GitHub App people sign in with, when the program gave one.
    #[must_use]
    pub fn app(self) -> Option<GitHubApp> {
        self.host.github.config.app.clone()
    }

    /// Asks GitHub for a code: show [`GitHubCode::user_code`] to the person, open [`GitHubCode::verification_url`],
    /// then wait with [`finish_sign_in`](Self::finish_sign_in).
    ///
    /// # Errors
    /// No app is configured, or GitHub cannot be reached or refuses.
    pub async fn start_sign_in(self) -> Result<GitHubCode, GitHubError> {
        self.context().start_sign_in().await
    }

    /// Waits until the person authorized the app with `code`, then keeps the tokens.
    ///
    /// # Errors
    /// Cancelled (also when the account changed meanwhile), the code expired or was refused, GitHub cannot be reached,
    /// or the tokens cannot be kept.
    pub async fn finish_sign_in(
        self,
        code: &GitHubCode,
        cancel: &CancellationToken,
    ) -> Result<GitHubAccount, GitHubError> {
        let account = self.context().finish_sign_in(code, cancel).await?;
        // The connection is made: a connector that does not start says so in its own status.
        let _ = self.host.github_changed().await;
        Ok(account)
    }

    /// Connects with a token the person made themselves: GitHub is asked who it is, then it is kept.
    ///
    /// # Errors
    /// The token is empty or refused, GitHub cannot be reached, or it cannot be kept.
    pub async fn sign_in_with_token(self, token: &str) -> Result<GitHubAccount, GitHubError> {
        let account = self.context().sign_in_with_token(token).await?;
        let _ = self.host.github_changed().await;
        Ok(account)
    }

    /// What the agent may do with the connected account: read it, unless the person chose otherwise.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn agent_access(self) -> Result<GitHubAgentAccess, GitHubError> {
        self.host.github_access_setting()
    }

    /// Sets what the agent may do, and starts or stops what serves it; the account stays connected.
    ///
    /// # Errors
    /// The settings cannot be written, or the connector's records cannot be read.
    pub async fn set_agent_access(self, access: GitHubAgentAccess) -> Result<(), GitHubError> {
        self.host.set_github_access_setting(access)?;
        self.host.github_changed().await
    }

    /// The connected account, without asking GitHub; never its tokens.
    ///
    /// # Errors
    /// What is kept cannot be read.
    pub fn account(self) -> Result<Option<GitHubAccount>, GitHubError> {
        self.context().account()
    }

    /// Forgets the account, its tokens and what was read with them, and stops what it served the agent; `false` when
    /// none was connected. The authorization given on GitHub stays there until the person revokes it.
    ///
    /// # Errors
    /// The secret cannot be removed.
    pub async fn sign_out(self) -> Result<bool, GitHubError> {
        let existed = self.context().sign_out()?;
        let _ = self.host.github_changed().await;
        Ok(existed)
    }

    /// The GitHub repository of the project `project`, found from its git remote and read from GitHub; or why there is
    /// none.
    ///
    /// # Errors
    /// There is no such project; or, once a GitHub remote is found: no account, GitHub cannot be reached, its limit is
    /// reached, or it refuses.
    pub async fn project_repository(
        self,
        project: &str,
        cancel: &CancellationToken,
    ) -> Result<ProjectRepository, GitHubError> {
        self.context()
            .project_repository(&*self.host.projects, project, cancel)
            .await
    }

    /// The accounts the app is installed on and the repositories reached through each; `None` for an account
    /// connected with a pasted token, which has no installation. Asked again, an unchanged list costs no rate limit.
    ///
    /// # Errors
    /// No account, no app, GitHub cannot be reached, its limit is reached, or it refuses.
    pub async fn installations(self, cancel: &CancellationToken) -> Result<Option<GitHubInstallations>, GitHubError> {
        self.context().installations(cancel).await
    }

    /// Whether the repository of each project that has one on GitHub is reached through `installations`.
    ///
    /// # Errors
    /// The projects cannot be read.
    pub async fn project_access(
        self,
        installations: &GitHubInstallations,
    ) -> Result<Vec<GitHubProjectAccess>, GitHubError> {
        self.context().project_access(&*self.host.projects, installations).await
    }

    /// Answers a question about the GitHub repository of the project `project`: what the panel shows, built from the
    /// fields it shows. What it holds was written by others.
    ///
    /// # Errors
    /// As [`project_repository`](Self::project_repository); [`GitHubError::NoRepository`] when the project has no
    /// GitHub remote; [`GitHubError::Invalid`] for a path, a ref or a search that cannot be asked.
    pub async fn read(
        self,
        project: &str,
        what: &GitHubRead,
        cancel: &CancellationToken,
    ) -> Result<serde_json::Value, GitHubError> {
        self.context().read(&*self.host.projects, project, what, cancel).await
    }

    /// The pull requests among `candidates` that their call opened, each with its state and its checks; none, and said,
    /// when no account is connected.
    ///
    /// # Errors
    /// GitHub cannot be reached, its limit is reached, or the token is refused.
    pub async fn track_pulls(
        self,
        candidates: &[GitHubPullCandidate],
        cancel: &CancellationToken,
    ) -> Result<serde_json::Value, GitHubError> {
        self.context().track_pulls(candidates, cancel).await
    }

    /// The branches of the GitHub repository of the project `project`.
    ///
    /// # Errors
    /// As [`project_repository`](Self::project_repository), and [`GitHubError::NoRepository`] when the project has no
    /// GitHub remote.
    pub async fn branches(
        self,
        project: &str,
        cancel: &CancellationToken,
    ) -> Result<GitHubPage<GitHubBranch>, GitHubError> {
        self.context().branches(&*self.host.projects, project, cancel).await
    }
}
