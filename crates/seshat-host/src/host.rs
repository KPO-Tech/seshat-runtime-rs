//! The host: everything of one local user under one data folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use seshat_agent_loop::session::{SessionId, SessionStore};
use seshat_agent_memory::Memories;
use seshat_agent_store::SqliteStore;
use seshat_core_egress::EgressPolicy;
use seshat_model_api::Model;
use seshat_model_catalog::Catalog;

use crate::extensions::mcp::{Mcp, McpHub, McpStatus};
use crate::extensions::skills::Skills;
use crate::models::account::ChatGptAccount;
use crate::models::providers::{ProviderKind, Providers, Selection};
use crate::models::{build_chatgpt_model, build_model};
use crate::project::board::{Boards, LocalBoards};
use crate::sandbox::Shells;
use crate::store::files::FileStore;
use crate::store::platform::{Identity, LocalIdentity, LocalProjects, LocalWorkspace, Projects, Workspace};
use crate::store::secrets::{FileSecrets, SEALING_KEY_FILE, Secrets};
use crate::store::sessions::Sessions;
use crate::store::settings::SettingsStore;
use crate::teams::roles::{LocalRoles, Roles};
use crate::teams::{LocalTeams, Teams};
use crate::turn::agents::Agents;
use crate::turn::broker::{Brokers, Running};
use crate::turn::hooks::Hooks;
use crate::turn::standard::standard_factory;
use crate::turn::state::States;
use crate::turn::text_only::TextOnly;
use crate::turn::{AgentTools, ToolFactory};
use crate::util::now;
use crate::web::search::WebSearchSettings;

/// What [`Host::remove_project`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectRemoval {
    /// The project is forgotten.
    Removed,
    /// There was no such project.
    NotFound,
    /// Kept: these many sessions are in it.
    InUse {
        /// How many.
        sessions: usize,
    },
}

/// What a [`Host::sweep`] removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SweepReport {
    /// Sessions with no message, untouched for the given time.
    pub sessions: usize,
    /// Session folders that belong to no session, untouched for the given time.
    pub workspaces: usize,
}

/// The local host of one user.
///
/// Layout of the data folder: `sessions.db`, `settings.json`, `secrets.json`, `secrets.key`, `projects.json`,
/// `web_search_log.json`, `files/`, `workspaces/`.
pub struct Host {
    pub(crate) data_dir: PathBuf,
    pub(crate) sessions: Sessions,
    pub(crate) files: FileStore,
    pub(crate) settings: SettingsStore,
    /// The places the person allowed for good (27.3).
    pub(crate) always_places: Arc<crate::permissions::always_places::AlwaysPlaces>,
    pub(crate) secrets: Arc<dyn Secrets>,
    pub(crate) chatgpt_issuer: Option<String>,
    pub(crate) identity: Arc<dyn Identity>,
    pub(crate) workspace: Arc<dyn Workspace>,
    pub(crate) projects: Arc<dyn Projects>,
    /// The projects' boards (26.1).
    pub(crate) boards: Arc<dyn Boards>,
    /// The files the teams share (31.E7).
    pub(crate) artifacts: Arc<seshat_env_manager::ArtifactStore>,
    /// What the roles of a team say to each other (29.3).
    pub(crate) mailbox: Arc<seshat_agent_mailbox::Mailbox>,
    /// What woken roles were refused until the person allows it (29.4).
    pub(crate) team_asks: Arc<crate::teams::team_asks::TeamAsks>,
    /// What wakes a role when a message waits for it (29.3c).
    pub(crate) wakes: Arc<crate::teams::wake::WakeHub>,
    /// What the roles of a team remember, each alone and together (29.3b).
    pub(crate) team_memory: Arc<seshat_agent_team_memory::TeamMemory>,
    /// The meetings of the teams (29.5).
    pub(crate) meetings: Arc<seshat_agent_meetings::Meetings>,
    /// The playbooks of the teams (29.6a), and the runs being driven.
    pub(crate) playbooks: Arc<seshat_agent_playbooks::Playbooks>,
    pub(crate) playbook_active: crate::teams::playbooks::ActivePlaybooks,
    /// The teams (29.1), each linked to one project.
    pub(crate) teams: Arc<dyn Teams>,
    /// The roles of the teams (29.1).
    pub(crate) roles: Arc<dyn Roles>,
    pub(crate) tools: ToolFactory,
    pub(crate) egress: Arc<EgressPolicy>,
    pub(crate) catalog: Option<Arc<Catalog>>,
    pub(crate) running: Arc<Running>,
    pub(crate) brokers: Arc<Brokers>,
    pub(crate) states: Arc<States>,
    /// The folders whose changes are too many to follow a command in (25.6), not read again while the app runs.
    pub(crate) too_long_lists: crate::project::command_changes::TooLong,
    pub(crate) agent_tools: AgentTools,
    pub(crate) mcp_hub: McpHub,
    pub(crate) skills_dir: PathBuf,
    pub(crate) memory_store: Option<Arc<dyn Memories>>,
    pub(crate) shells: Mutex<Shells>,
    /// Which place each session's commands run in (31.E3): the host's own, or the confined one while the sandbox runs.
    pub(crate) envs: Arc<seshat_env_manager::EnvManager>,
    /// The profiles isolated places are made from (31.E4), and the files of `env-profiles/` that were left out, with why.
    pub(crate) env_profiles: (seshat_env_api::ProfileSet, Vec<String>),
    /// A circuit breaker for each provider that failed (17.11), kept across turns: each turn builds its client afresh.
    pub(crate) breakers: Mutex<std::collections::HashMap<String, seshat_model_api::CircuitBreaker>>,
    /// The language servers the standard tools use (14.10g3b): those found on the `PATH` at `open`, unless given.
    pub(crate) language_specs: Arc<Vec<seshat_tools_code::lsp::ServerSpec>>,
    /// The outlines of the projects' files the repo maps are made from (14.10h2), shared by every session.
    pub(crate) repo_maps: seshat_tools_code::repomap::RepoMaps,
    /// How long a turn waits for its repo map being made.
    pub(crate) repo_map_wait: Duration,
    /// pnpm's lock folder, which the Windows sandbox prepares when the program asked for pnpm (24.15).
    pub(crate) pnpm_locks: Option<PathBuf>,
    /// Held while a sandbox starts (its folders protected, then the sidecar started): a turn waits for it.
    pub(crate) sandbox_gate: Arc<tokio::sync::Mutex<()>>,
    /// The folders prepared, or being prepared, for the sandbox (23.2).
    pub(crate) preparations: Arc<crate::sandbox::sandbox_prepare::Preparations>,
    /// The workflow runs going on in this process (14.20d), to stop them; a run on disk not here is not running.
    pub(crate) active_runs: crate::project::workflow::ActiveRuns,
    /// The forge a workflow's pull request goes to (14.20d2): the GitHub CLI unless the app gives another.
    pub(crate) pull_requests: Arc<dyn crate::project::pull_request::PullRequests>,
    /// The long jobs the person started (14.10d1), kept in `tasks.json`.
    tasks: crate::store::tasks::Tasks,
    /// The scheduled jobs (18.9), kept in `automation.json`.
    pub(crate) automation: crate::automation::Automation,
    /// The goals of the sessions (18.11), kept in `goals.json`.
    pub(crate) goals: crate::turn::goals::Goals,
    /// The skill repositories the app offers (14.10d2).
    pub(crate) skill_catalog: Vec<crate::extensions::skill_repos::SkillRepoEntry>,
    /// The connectors the app offers (14.10e2).
    pub(crate) connectors: Vec<crate::extensions::connectors::ConnectorEntry>,
    /// The GitHub App and what is remembered of the connected account (22.1a).
    pub(crate) github: crate::github::GitHubState,
    /// Where the installed skill repositories are.
    skill_repos_dir: PathBuf,
    pub(crate) downloads: Arc<crate::models::downloads::Downloads>,
    pub(crate) llama: crate::models::llama_server::LlamaState,
    pub(crate) titles: Arc<crate::models::title_model::TitlesState>,
    pub(crate) installs: Arc<crate::models::installer::Installs>,
    pub(crate) playwright: Arc<crate::extensions::playwright::Engine>,
    /// The address of the browser the app that runs the host holds (`SESHAT_BROWSER_CDP`, the address of its
    /// `DevTools`): a secret of the app's run (23.8f). Without one, the Playwright server starts a browser of its own.
    pub(crate) app_browser: Option<String>,
    /// The address of the engine's endpoint on the app's relay (`SESHAT_BROWSER_ENGINE`, 14.10d): the `browser_*` tools then
    /// drive the app's own browser, in a context of their own per conversation, instead of one the host starts, and the
    /// Playwright server's tools are not offered. Without one, the host's own browser (or Playwright) as before.
    pub(crate) app_engine: Option<String>,
    pub(crate) hub_url: String,
    /// The environment the search providers fall back on (the process's unless a test gives one).
    pub(crate) env: Arc<crate::web::search::EnvLookup>,
    /// The results of recent web searches, shared by every turn.
    pub(crate) search_cache: seshat_web_search::SearchCache,
    /// Which keyless engines refused or were slow lately, shared by every turn (14.10j3): the providers are built
    /// again at each turn, so a table kept inside one would be forgotten and a source that just served a challenge
    /// would be asked again straight away.
    pub(crate) search_health: seshat_web_search::SearchHealth,
    /// The pages `web_fetch` read lately, shared by every turn (15 minutes).
    pub(crate) fetch_cache: seshat_web_fetch::FetchCache,
    /// The headless browser `web_fetch` opens pages that need JavaScript in; none unless given.
    pub(crate) browser: Option<seshat_web_browser::Browser>,
    /// The conversations' browsers for the `browser_*` tools, and the choice they were made for (see `browser.rs`).
    pub(crate) browser_sessions: std::sync::Mutex<Option<(String, seshat_web_browser::BrowserSessions)>>,
    /// Today's count of web searches and the last ones.
    pub(crate) search_ledger: Arc<crate::web::search_log::SearchLedger>,
    /// The libraries of previewed pages.
    pub(crate) libraries: crate::web::libraries::Libraries,
    /// Where the CDNs' files are downloaded from instead of the CDNs: for tests.
    pub(crate) library_origin: Option<String>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl Host {
    /// Opens the host on `data_dir` over the session store `store` (the command line keeps its conversations in its own
    /// file, or in memory for a single run). There is no memory store: add one with `with_memory_store`.
    ///
    /// # Errors
    /// The folder cannot be created.
    pub fn open_with(data_dir: impl Into<PathBuf>, store: Arc<dyn SessionStore>) -> seshat_core_types::Result<Self> {
        let data_dir = data_dir.into();
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| crate::util::storage(format!("`{}` could not be created", data_dir.display()), e))?;
        Ok(Self::with_parts(
            data_dir.clone(),
            store,
            Arc::new(LocalIdentity::from_environment()),
            Arc::new(LocalWorkspace::new(data_dir.join("workspaces"))),
            Arc::new(LocalProjects::new(data_dir.join("projects.json"))),
        ))
    }

    /// Opens the host on `data_dir`, creating what is missing: the local user, the folders and the `SQLite` sessions.
    ///
    /// # Errors
    /// The folder or the database cannot be created or opened.
    pub fn open(data_dir: impl Into<PathBuf>) -> seshat_core_types::Result<Self> {
        // Whether Seshat runs elevated is read in the background now, so that the first turn does not wait for a program.
        std::thread::spawn(crate::turn::running_elevated);
        let data_dir = data_dir.into();
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| crate::util::storage(format!("`{}` could not be created", data_dir.display()), e))?;
        let sqlite = Arc::new(SqliteStore::open(data_dir.join("sessions.db"))?);
        let store: Arc<dyn SessionStore> = Arc::clone(&sqlite) as _;
        let mut host = Self::with_parts(
            data_dir.clone(),
            store,
            Arc::new(LocalIdentity::from_environment()),
            Arc::new(LocalWorkspace::new(data_dir.join("workspaces"))),
            Arc::new(LocalProjects::new(data_dir.join("projects.json"))),
        );
        // The same database keeps the memory (a table of its own).
        host.memory_store = Some(sqlite as Arc<dyn Memories>);
        Ok(host)
    }

    /// A host over the given session store and platform: for tests, and for the day `SeshatOS` provides them.
    #[must_use]
    #[allow(clippy::too_many_lines)] // one flat list of the parts a host holds, easier to read in one place
    pub fn with_parts(
        data_dir: PathBuf,
        store: Arc<dyn SessionStore>,
        identity: Arc<dyn Identity>,
        workspace: Arc<dyn Workspace>,
        projects: Arc<dyn Projects>,
    ) -> Self {
        Self {
            sessions: Sessions::new(store),
            files: FileStore::new(data_dir.join("files")),
            settings: SettingsStore::new(data_dir.join("settings.json")),
            always_places: Arc::new(crate::permissions::always_places::AlwaysPlaces::open(
                data_dir.join("places-always.json"),
            )),
            secrets: Arc::new(FileSecrets::new(data_dir.join("secrets.json"))),
            chatgpt_issuer: None,
            tools: standard_factory(),
            egress: Arc::new(EgressPolicy::allow_all()),
            catalog: None,
            running: Arc::default(),
            brokers: Arc::default(),
            states: Arc::default(),
            boards: Arc::new(LocalBoards::new(data_dir.join("boards"))),
            playbooks: Arc::new(seshat_agent_playbooks::Playbooks::new(data_dir.join("playbooks"))),
            playbook_active: std::sync::Mutex::default(),
            meetings: Arc::new(seshat_agent_meetings::Meetings::new(
                data_dir.join("meetings"),
                seshat_agent_meetings::Limits::default(),
            )),
            team_memory: Arc::new(seshat_agent_team_memory::TeamMemory::new(
                data_dir.join("team-memory"),
                seshat_agent_team_memory::Limits::default(),
            )),
            team_asks: Arc::new(crate::teams::team_asks::TeamAsks::open(data_dir.join("team-asks.json"))),
            wakes: Arc::new(crate::teams::wake::WakeHub {
                queue: seshat_agent_wakeup::Wakeups::open_or_reset(
                    data_dir.join("wakeups.json"),
                    seshat_agent_wakeup::Config::default(),
                ),
                notify: tokio::sync::Notify::new(),
            }),
            mailbox: Arc::new(seshat_agent_mailbox::Mailbox::new(
                data_dir.join("mailbox"),
                seshat_agent_mailbox::Limits::default(),
            )),
            artifacts: Arc::new(seshat_env_manager::ArtifactStore::new(
                data_dir.join("artifacts"),
                seshat_env_manager::ArtifactLimits::default(),
            )),
            teams: Arc::new(LocalTeams::new(data_dir.join("teams.json"))),
            roles: Arc::new(LocalRoles::new(data_dir.join("roles"))),
            too_long_lists: Arc::default(),
            agent_tools: AgentTools::default(),
            mcp_hub: McpHub::default(),
            skills_dir: data_dir.join("skills"),
            memory_store: None,
            shells: Mutex::new(Shells::on_host()),
            env_profiles: seshat_env_api::ProfileSet::load(
                &data_dir.join("env-profiles"),
                &seshat_env_api::ProfilePolicy::default(),
                &seshat_env_api::ProtectedPlaces::new().with_place(&data_dir.to_string_lossy()),
            ),
            envs: {
                let envs = seshat_env_manager::EnvManager::new(Arc::new(seshat_env_confined::HostBackend::new()));
                // Places of their own cost memory and processes: a few at once, and stopped after half an hour idle (31.E9).
                envs.set_max_boxed(Some(8));
                envs.set_default_ttl(Some(std::time::Duration::from_mins(30)));
                Arc::new(envs)
            },
            breakers: Mutex::default(),
            language_specs: Arc::new(crate::project::language::language_server_specs()),
            repo_maps: seshat_tools_code::repomap::RepoMaps::new(),
            repo_map_wait: crate::turn::REPO_MAP_WAIT,
            pnpm_locks: None,
            sandbox_gate: Arc::default(),
            preparations: Arc::new(crate::sandbox::sandbox_prepare::Preparations::new(
                data_dir.join("sandbox-prepared.json"),
            )),
            active_runs: crate::project::workflow::ActiveRuns::default(),
            pull_requests: Arc::new(crate::project::pull_request::GitHubCli),
            tasks: crate::store::tasks::Tasks::open(data_dir.join("tasks.json")),
            automation: crate::automation::Automation::open(data_dir.join("automation.json")),
            goals: crate::turn::goals::Goals::open(data_dir.join("goals.json")),
            skill_catalog: Vec::new(),
            connectors: Vec::new(),
            github: crate::github::GitHubState::default(),
            skill_repos_dir: data_dir.join("skill-repos"),
            downloads: Arc::default(),
            llama: crate::models::llama_server::LlamaState::default(),
            titles: Arc::default(),
            installs: Arc::default(),
            playwright: Arc::default(),
            app_browser: std::env::var("SESHAT_BROWSER_CDP")
                .ok()
                .filter(|address| !address.trim().is_empty()),
            app_engine: std::env::var("SESHAT_BROWSER_ENGINE")
                .ok()
                .filter(|address| !address.trim().is_empty()),
            hub_url: seshat_model_local::huggingface::HUB_URL.to_owned(),
            env: Arc::new(|name: &str| std::env::var(name).ok()),
            search_cache: seshat_web_search::SearchCache::new(),
            search_health: seshat_web_search::SearchHealth::new(),
            fetch_cache: seshat_web_fetch::FetchCache::new(),
            browser: None,
            browser_sessions: std::sync::Mutex::new(None),
            search_ledger: Arc::new(crate::web::search_log::SearchLedger::open(
                data_dir.join("web_search_log.json"),
            )),
            libraries: crate::web::libraries::Libraries::new(data_dir.join("cache").join("artifact-libs")),
            library_origin: None,
            data_dir,
            identity,
            workspace,
            projects,
        }
    }

    /// Whether the person turned full access on in the settings (27.4): a turn in that mode is refused until they do.
    #[must_use]
    pub fn full_access_enabled(&self) -> bool {
        self.settings
            .get::<serde_json::Map<String, serde_json::Value>>("preferences")
            .ok()
            .flatten()
            .and_then(|stored| stored.get("full_access_enabled").and_then(serde_json::Value::as_bool))
            .unwrap_or(false)
    }

    /// The places the person allowed for good ("Always for this folder", 27.3), in the order they were allowed.
    #[must_use]
    pub fn always_places(&self) -> Vec<crate::permissions::always_places::AlwaysPlace> {
        self.always_places.list()
    }

    /// Takes back a place allowed for good: conversations that already hold it keep it until they end. Whether there was
    /// one at `path`.
    ///
    /// # Errors
    ///
    /// The list cannot be written.
    pub fn forget_always_place(&self, path: &str) -> seshat_core_types::Result<bool> {
        // The path as the person is shown it (without the verbatim prefix a canonical path starts with on Windows), or as it is kept.
        let held = self.always_places.list().into_iter().find(|place| {
            crate::permissions::access::shown(&place.path) == path || place.path == std::path::Path::new(path)
        });
        held.map_or(Ok(false), |place| self.always_places.forget(&place.path))
    }

    /// The data folder.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The files of the data folder that hold secrets, or the key they are sealed with, and the folder of the analytics
    /// engine, which holds the cells of the person's data (phase 32): neither commands nor the file tools read them,
    /// whatever the person's list of protected folders says.
    pub(crate) fn secret_files(&self) -> [PathBuf; 4] {
        [
            "secrets.json",
            SEALING_KEY_FILE,
            "chatgpt.json",
            crate::analytics::ANALYTICS_DIR,
        ]
        .map(|name| {
            let file = self.data_dir.join(name);
            // Absolute: a relative one would be taken from each session's working directory.
            std::path::absolute(&file).unwrap_or(file)
        })
    }

    /// What the permission guard keeps apart in every mode but full access (27.2): the secret files, the sealing key, the
    /// sessions' database and the settings.
    pub(crate) fn kept_apart(&self) -> Vec<PathBuf> {
        let mut places = self.secret_files().to_vec();
        for name in [
            "sessions.db",
            "sessions.db-wal",
            "sessions.db-shm",
            "settings.json",
            "places-always.json",
        ] {
            let file = self.data_dir.join(name);
            places.push(std::path::absolute(&file).unwrap_or(file));
        }
        places
    }

    /// The names of every secret the host may keep ([`Secrets`](crate::Secrets)), whether or not one is kept: for a
    /// place that has to go over them all, such as one that starts sealing what it holds.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn secret_names(&self) -> seshat_core_types::Result<Vec<String>> {
        let mut names: Vec<String> = [
            crate::models::account::TOKENS_SECRET,
            crate::models::downloads::HUB_TOKEN,
            crate::github::ACCOUNT_SECRET,
        ]
        .map(str::to_owned)
        .into();
        names.extend(
            crate::web::search::SearchKind::ALL
                .into_iter()
                .map(crate::web::search::secret_name),
        );
        for provider in self.providers().list()? {
            names.push(crate::models::providers::secret_name(&provider.id));
        }
        for server in self.mcp().list()? {
            names.push(crate::extensions::mcp::secret_name(&server.id));
        }
        Ok(names)
    }

    /// The long jobs the person started: their progress, their cancel, kept across a restart.
    #[must_use]
    pub fn background_tasks(&self) -> &crate::store::tasks::Tasks {
        &self.tasks
    }

    /// The sessions.
    #[must_use]
    pub fn sessions(&self) -> &Sessions {
        &self.sessions
    }

    /// The attached files.
    #[must_use]
    pub fn files(&self) -> &FileStore {
        &self.files
    }

    /// The settings.
    #[must_use]
    pub fn settings(&self) -> &SettingsStore {
        &self.settings
    }

    /// The providers, with their keys.
    #[must_use]
    pub fn providers(&self) -> Providers<'_> {
        Providers::new(&self.settings, &*self.secrets)
    }

    /// The `ChatGPT` account (its tokens are a secret of the host; an older `chatgpt.json` is moved in).
    #[must_use]
    pub fn chatgpt(&self) -> ChatGptAccount {
        ChatGptAccount::new(
            Arc::clone(&self.secrets),
            self.data_dir.join("chatgpt.json"),
            self.chatgpt_issuer.clone(),
        )
    }

    /// Signs in against another service than `OpenAI`'s (tests, a proxy).
    #[must_use]
    pub fn with_chatgpt_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.chatgpt_issuer = Some(issuer.into());
        self
    }

    /// The model client for `selection`: the provider's record, its key (or its account) and the egress policy
    /// together. `catalog` gives the key variables of a catalogue provider.
    ///
    /// # Errors
    /// There is no such provider, a hosted one has no key (`Auth`, naming the variable), `ChatGPT` is not signed in, or
    /// the client cannot be built.
    pub async fn model(
        &self,
        selection: &Selection,
        egress: Arc<EgressPolicy>,
        catalog: Option<&Catalog>,
    ) -> seshat_core_types::Result<Arc<dyn Model>> {
        let providers = self.providers();
        let config = providers.get(&selection.provider)?.ok_or_else(|| {
            seshat_core_types::Error::new(
                seshat_core_types::ErrorKind::InvalidInput,
                format!("there is no provider `{}`", selection.provider),
            )
        })?;
        // A model the catalogue knows to read no image is given none; one it does not know is given what there is.
        let catalog_id = config.catalog_id.as_deref().unwrap_or(&selection.provider);
        let blind = catalog
            .and_then(|catalog| catalog.model(catalog_id, &selection.model))
            .is_some_and(|model| !model.vision());
        let given =
            move |model: Arc<dyn Model>| -> Arc<dyn Model> { if blind { Arc::new(TextOnly(model)) } else { model } };
        if config.kind == ProviderKind::ChatGpt {
            let account = self.chatgpt();
            if !account.is_signed_in().await? {
                return Err(seshat_core_types::Error::new(
                    seshat_core_types::ErrorKind::Auth,
                    "not signed in to ChatGPT: sign in first",
                ));
            }
            return build_chatgpt_model(
                &config,
                &selection.model,
                account.token_source(Arc::clone(&egress))?,
                egress,
            )
            .map(given);
        }
        let key = providers.api_key(&config, catalog, |name| std::env::var(name).ok())?;
        build_model(&config, &selection.model, key.as_deref(), egress)
            .map(|model| given(self.breaker(&breaker_key(selection)).guard(model)))
    }

    /// The circuit breaker of a model of a provider (see [`breaker_key`]): after three failures in a row, calls to it are refused for 30 seconds (so a turn goes
    /// to its fallback model at once instead of waiting out retries), then one is let through.
    fn breaker(&self, provider: &str) -> seshat_model_api::CircuitBreaker {
        self.breakers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(provider.to_owned())
            .or_insert_with(|| seshat_model_api::CircuitBreaker::new(3, Duration::from_secs(30)))
            .clone()
    }

    /// The base tools of a turn (the default is [`standard_tools`](crate::standard_tools)); the host adds `ask_user_question` and its own. See [`ToolFactory`].
    #[must_use]
    pub fn with_tools(mut self, tools: ToolFactory) -> Self {
        self.tools = tools;
        self
    }

    /// The language servers whose diagnostics the file tools add and `diagnostics` reads, in place of those found on
    /// the `PATH` ([`language_server_specs`](crate::language_server_specs)); none, neither.
    #[must_use]
    pub fn with_language_servers(mut self, specs: Vec<seshat_tools_code::lsp::ServerSpec>) -> Self {
        self.language_specs = Arc::new(specs);
        self
    }

    /// Which of the host's own tools a turn gets (tasks, plan mode, sub-agents) and which tools are deferred.
    #[must_use]
    pub fn with_agent_tools(mut self, agent_tools: AgentTools) -> Self {
        self.agent_tools = agent_tools;
        self
    }

    /// Where outbound requests may go (model calls, the live model list, sign-in). Everything is allowed by default.
    #[must_use]
    pub fn with_egress(mut self, egress: Arc<EgressPolicy>) -> Self {
        self.egress = egress;
        self.browse();
        self
    }

    /// Forgets the conversations' browsers, so the next ones are made with the current browser and egress policy.
    fn browse(&mut self) {
        *self.browser_slot() = None;
    }

    /// The engine's endpoint on the app's relay, as `SESHAT_BROWSER_ENGINE` gives it: the `browser_*` tools then drive the
    /// app's own browser (14.10d4). `None` goes back to the host's own browser.
    #[must_use]
    pub fn with_app_engine(mut self, address: Option<String>) -> Self {
        self.app_engine = address.filter(|address| !address.trim().is_empty());
        self.browse();
        self
    }

    /// Uses `browser`, a headless Chrome or Edge started on first use, for the pages `web_fetch` reads that need
    /// JavaScript and for the `browser_*` tools (one private context per conversation, deferred behind `tool_search`).
    /// None by default: `web_fetch` then reads over HTTP only, and there are no `browser_*` tools.
    #[must_use]
    pub fn with_browser(mut self, browser: seshat_web_browser::Browser) -> Self {
        self.browser = Some(browser);
        self.browse();
        self
    }

    /// [`Host::with_browser`] with the browser found on the machine (`SESHAT_BROWSER`, else Chrome, Edge or Chromium
    /// where they install themselves); unchanged when there is none.
    #[must_use]
    pub fn with_detected_browser(self) -> Self {
        match seshat_web_browser::Browser::detect() {
            Some(browser) => self.with_browser(browser),
            None => self,
        }
    }

    /// How long a turn waits for the repo map of its prompt being made (1 s unless given): past that it goes without,
    /// and the map joins the prompt at a later turn of the session.
    #[must_use]
    pub fn with_repo_map_wait(mut self, wait: Duration) -> Self {
        self.repo_map_wait = wait;
        self
    }

    /// The models catalogue: context windows for compaction, and the suggested model.
    #[must_use]
    pub fn with_catalog(mut self, catalog: Arc<Catalog>) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// The skills: folders, which are on, what a turn is offered.
    #[must_use]
    pub fn skills(&self) -> Skills<'_> {
        Skills::new(&self.settings, &self.skills_dir, &*self.env, &self.skill_repos_dir)
    }

    /// The local hooks that can stop a tool call.
    #[must_use]
    pub fn hooks(&self) -> Hooks<'_> {
        Hooks::new(&self.settings)
    }

    /// The models catalogue, when the host has one.
    #[must_use]
    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_deref()
    }

    /// Where outbound requests may go.
    #[must_use]
    pub fn egress(&self) -> Arc<EgressPolicy> {
        Arc::clone(&self.egress)
    }

    /// The agent presets.
    #[must_use]
    pub fn agents(&self) -> Agents<'_> {
        Agents::new(&self.settings)
    }

    /// The MCP server records, with their secret values.
    #[must_use]
    pub fn mcp(&self) -> Mcp<'_> {
        Mcp::new(&self.settings, &*self.secrets, &self.data_dir).with_app_browser(self.app_browser.as_deref())
    }

    /// The web search providers, with their keys, and the preferences.
    #[must_use]
    pub fn web_search(&self) -> WebSearchSettings<'_> {
        WebSearchSettings::new(&self.settings, &*self.secrets, &*self.env).with_health(&self.search_health)
    }

    /// The environment the search providers fall back on, in place of the process's: for tests.
    #[must_use]
    pub fn with_env(mut self, env: Arc<crate::web::search::EnvLookup>) -> Self {
        self.env = env;
        self
    }

    /// Stops the MCP servers that ran and starts every enabled one; each gets a status, and a server that does not start
    /// is reported and left out while the others carry on. Their tools join the turns that start afterwards.
    ///
    /// # Errors
    /// The settings or the secrets cannot be read.
    pub async fn mcp_reload(
        &self,
        cancel: &seshat_model_api::CancellationToken,
    ) -> seshat_core_types::Result<Vec<McpStatus>> {
        self.mcp_hub
            .reload(&self.mcp(), &self.egress, self.github_plans(), cancel)
            .await
    }

    /// Ends the MCP servers the host started and waits, for a program that stops: a server over stdio is told to end by
    /// its input closing and given a few seconds to write down what it holds (a browser's sign-in) before it is killed.
    /// Their tools leave the turns that start afterwards.
    pub async fn close_mcp_servers(&self) {
        self.mcp_hub.close().await;
    }

    /// The status of the last [`mcp_reload`](Self::mcp_reload).
    #[must_use]
    pub fn mcp_status(&self) -> Vec<McpStatus> {
        self.mcp_hub.status()
    }

    /// The tools of the servers the last [`mcp_reload`](Self::mcp_reload) started, in their servers' order.
    #[must_use]
    pub fn mcp_tools(&self) -> Vec<crate::McpTool> {
        self.mcp_hub
            .tools()
            .into_iter()
            .map(|(server, tool)| {
                let spec = tool.spec();
                let prefix = format!("mcp__{server}__");
                let name = spec.name.strip_prefix(&prefix).unwrap_or(&spec.name).to_owned();
                crate::McpTool {
                    server,
                    name,
                    description: spec.description.clone(),
                }
            })
            .collect()
    }

    /// Keeps the teams somewhere else than in the app's data.
    #[must_use]
    pub fn with_teams(mut self, teams: Arc<dyn Teams>) -> Self {
        self.teams = teams;
        self
    }

    /// Keeps the teams' roles somewhere else than in the app's data.
    #[must_use]
    pub fn with_roles(mut self, roles: Arc<dyn Roles>) -> Self {
        self.roles = roles;
        self
    }

    /// Keeps the projects' boards somewhere else than in the app's data.
    #[must_use]
    pub fn with_boards(mut self, boards: Arc<dyn Boards>) -> Self {
        self.boards = boards;
        self
    }

    /// Gives the pull requests of workflow runs to another forge than the GitHub CLI (or a fake, in a test).
    #[must_use]
    pub fn with_pull_requests(mut self, forge: Arc<dyn crate::project::pull_request::PullRequests>) -> Self {
        self.pull_requests = forge;
        self
    }

    /// Keeps secrets somewhere else than the default private file (a keychain).
    #[must_use]
    pub fn with_secrets(mut self, secrets: Arc<dyn Secrets>) -> Self {
        self.secrets = secrets;
        self
    }

    /// The user.
    #[must_use]
    pub fn identity(&self) -> &dyn Identity {
        &*self.identity
    }

    /// The session folders.
    #[must_use]
    pub fn workspace(&self) -> &dyn Workspace {
        &*self.workspace
    }

    /// The projects.
    #[must_use]
    pub fn projects(&self) -> &dyn Projects {
        &*self.projects
    }

    /// The projects' boards.
    #[must_use]
    pub fn boards(&self) -> &dyn Boards {
        &*self.boards
    }

    /// The teams.
    #[must_use]
    pub fn teams(&self) -> &dyn Teams {
        &*self.teams
    }

    /// The profiles isolated places are made from (31.E4): the two that come with the host and those of `env-profiles/` in the
    /// data folder. The two bundled ones carry public images pinned by digest (`docker.io`); a profile of the person's names its own,
    /// and is left out when its registry is not allowed.
    #[must_use]
    pub fn env_profiles(&self) -> &seshat_env_api::ProfileSet {
        &self.env_profiles.0
    }

    /// Whether the place a role asks for can exist: an isolated place must name a profile this host has. (That the place can
    /// be started is another matter: the turn is refused, with why, when no place of the profile's can be had.)
    ///
    /// # Errors
    /// The role names a profile that does not exist.
    pub fn check_role_place(&self, role: &crate::teams::roles::Role) -> seshat_core_types::Result<()> {
        if let crate::teams::roles::RolePlace::Isolated(profile) = &role.place
            && self.env_profiles().get(profile.trim()).is_none()
        {
            return Err(crate::util::invalid(format!(
                "the role `{}` names the profile `{profile}`, which this host does not have",
                role.id
            )));
        }
        Ok(())
    }

    /// The profile files that were left out, each with why.
    #[must_use]
    pub fn env_profile_problems(&self) -> &[String] {
        &self.env_profiles.1
    }

    /// The places no environment may mount: the built-in ones and the host's own data folder. The same list refuses a mount
    /// and a full access (31.E8).
    #[must_use]
    pub fn protected_places(&self) -> seshat_env_api::ProtectedPlaces {
        seshat_env_api::ProtectedPlaces::new().with_place(&self.data_dir.to_string_lossy())
    }

    /// The environments of this host (31.E3): which place each session's commands run in. A place can be added or replaced,
    /// and the default changed, by whoever builds the host; the sandbox sets the confined one itself.
    #[must_use]
    pub fn environments(&self) -> &Arc<seshat_env_manager::EnvManager> {
        &self.envs
    }

    /// Adds the container place (31.E5) to the environments: it reaches the Docker daemon, says what it can do here, and
    /// removes the containers a previous run of this host left behind. It does not become the default place: a role names
    /// it. Returns what the place can do, which says why when there is no daemon.
    ///
    /// # Errors
    /// The address of the daemon cannot be used, or the cleaning could not reach it.
    #[cfg(feature = "docker")]
    pub async fn docker_connect(&self) -> Result<seshat_env_api::Capabilities, String> {
        use seshat_env_docker::{BollardDaemon, Daemon, DockerBackend, DockerOptions};
        let daemon: Arc<dyn Daemon> = Arc::new(BollardDaemon::connect().map_err(|error| error.to_string())?);
        // A name that stays the same for this data folder, so that a restart finds what the last run left.
        let instance = format!("{:016x}", fnv1a(self.data_dir.to_string_lossy().as_bytes()));
        let backend = DockerBackend::probe(daemon, DockerOptions::new(instance), self.protected_places()).await;
        let capabilities = seshat_env_api::EnvBackend::capabilities(&backend);
        if capabilities.available.is_ok() {
            backend.clean_leftovers().await.map_err(|error| error.to_string())?;
        }
        self.envs.set_backend(Arc::new(backend));
        Ok(capabilities)
    }

    /// Adds the micro-VM place (31.E10) to the environments: it looks for the `msb` program, says what it can do here, and
    /// removes the machines a previous run of this host left behind. Like the container place it does not become the
    /// default: a role names it. Returns what the place can do, which says why when there is no program.
    ///
    /// # Errors
    /// The cleaning could not reach the program.
    #[cfg(feature = "microvm")]
    pub async fn microvm_connect(&self) -> Result<seshat_env_api::Capabilities, String> {
        use seshat_env_microvm::{MicroVmBackend, MicroVmOptions, MsbCli, Vmm};
        let mut options = MicroVmOptions::new(format!("{:016x}", fnv1a(self.data_dir.to_string_lossy().as_bytes())));
        // The program this host installed itself, when it did; else the one on the `PATH`.
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        if let Some(program) = seshat_env_microvm::install::installed(&self.microvm_tools_dir(), os, arch) {
            options.program = program.into_os_string();
        }
        let vmm: Arc<dyn Vmm> = Arc::new(MsbCli::new(options.program.clone()));
        let backend = MicroVmBackend::probe(vmm, options, self.protected_places()).await;
        let capabilities = seshat_env_api::EnvBackend::capabilities(&backend);
        if capabilities.available.is_ok() {
            backend.clean_leftovers().await.map_err(|error| error.to_string())?;
        }
        self.envs.set_backend(Arc::new(backend));
        Ok(capabilities)
    }

    /// Where this host keeps the micro-VM program it installed.
    #[cfg(feature = "microvm")]
    #[must_use]
    pub fn microvm_tools_dir(&self) -> std::path::PathBuf {
        self.data_dir.join("tools").join("msb")
    }

    /// Downloads the pinned release of the micro-VM program into the host's own folder (31.E10), checking each file against
    /// its checksum, through `downloader` (so the host's network policy applies). Done only when asked: nothing is fetched
    /// by itself. Returns the program; [`microvm_connect`](Self::microvm_connect) then finds it.
    ///
    /// # Errors
    /// The platform was not tried, a download failed, or a file did not match its checksum.
    #[cfg(feature = "microvm")]
    pub async fn microvm_install(
        &self,
        downloader: &seshat_model_download::Downloader,
    ) -> Result<std::path::PathBuf, String> {
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        seshat_env_microvm::install::install(&self.microvm_tools_dir(), downloader, os, arch)
            .await
            .map_err(|error| error.to_string())
    }

    /// The roles of the teams, kept under the team's id.
    #[must_use]
    pub fn roles(&self) -> &dyn Roles {
        &*self.roles
    }

    /// Removes the team `id` with its roles; `false` when there was none.
    ///
    /// # Errors
    /// The teams or the roles cannot be written.
    pub fn remove_team(&self, id: &str) -> seshat_core_types::Result<bool> {
        if !self.teams.remove(id)? {
            return Ok(false);
        }
        self.roles.forget(id)?;
        Ok(true)
    }

    /// Deletes a session with its attached files, its folder and its sub-agents; `false` when there was no such session.
    ///
    /// # Errors
    /// The store, the files or the folder fail; the session is deleted first, so a failure leaves leftovers that
    /// [`sweep`](Self::sweep) removes, never a session with its files gone.
    pub async fn delete_session(&self, id: &SessionId) -> seshat_core_types::Result<bool> {
        // A turn running in it is stopped first, and given a moment to end (14.21c): deleted under a running turn, its
        // folder and state went while the agent still wrote into them.
        if self.interrupt(id) {
            for _ in 0..100 {
                if self.running_turn(id).is_none() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        // Its sub-agents go with it (14.15): they are kept only for it.
        let children = self.sessions.children(id).await?;
        if !self.sessions.delete(id).await? {
            return Ok(false);
        }
        for child in children {
            self.sessions.delete(&child.id).await?;
        }
        self.files.delete_session(id)?;
        self.workspace.remove(id)?;
        self.states.forget(id);
        // Its environment ends with it (31.E3).
        self.envs.release(id.as_str()).await;
        // What it alone was granted is not marked any longer.
        self.preparations.release_unused(&self.states.writable());
        if let Some(browsers) = self.current_browser_sessions() {
            browsers.close(id.as_str()).await;
        }
        let _ = std::fs::remove_file(self.data_dir.join("tasks").join(format!("{}.json", id.as_str())));
        let _ = std::fs::remove_file(self.data_dir.join("tasks").join(format!("{}.plan.json", id.as_str())));
        let _ = std::fs::remove_file(self.data_dir.join("tasks").join(format!("{}.checks.json", id.as_str())));
        self.forget_runs(id);
        let _ = std::fs::remove_file(
            self.data_dir
                .join("tasks")
                .join(format!("{}.changes.json", id.as_str())),
        );
        let _ = std::fs::remove_file(
            self.data_dir
                .join("tasks")
                .join(format!("{}.reviews.json", id.as_str())),
        );
        Ok(true)
    }

    /// Forgets the project `id` (its folder is left alone), unless a session is in it: a project with conversations is
    /// archived, not removed, so none of them loses its folder (14.9h).
    ///
    /// # Errors
    /// The sessions or the record of projects cannot be read or written.
    pub async fn remove_project(&self, id: &str) -> seshat_core_types::Result<ProjectRemoval> {
        if self.projects.get(id)?.is_none() {
            return Ok(ProjectRemoval::NotFound);
        }
        let sessions = self.sessions.list(Some(id)).await?.len();
        if sessions > 0 {
            return Ok(ProjectRemoval::InUse { sessions });
        }
        Ok(if self.projects.remove(id)? {
            // Its board goes with it (26.1): nothing would show it any more.
            self.boards.forget(id)?;
            // So do its teams, with their roles: a team works in one project.
            for team in self.teams.forget_project(id)? {
                self.roles.forget(&team)?;
            }
            // Its memories go with it (14.21c): kept, nothing showed them any more, not even "delete all".
            self.forget_project_memories(id).await?;
            ProjectRemoval::Removed
        } else {
            ProjectRemoval::NotFound
        })
    }

    /// Removes what nobody uses any more: sessions with no message, and session folders that belong to no session,
    /// both untouched for `older_than` (so what a person is about to use is left alone).
    ///
    /// # Errors
    /// The store or the folders fail.
    pub async fn sweep(&self, older_than: Duration) -> seshat_core_types::Result<SweepReport> {
        let mut report = SweepReport::default();
        let limit = now().saturating_sub(older_than.as_secs());
        for info in self.sessions.list(None).await? {
            if info.message_count == 0 && info.meta.updated_at <= limit && self.delete_session(&info.id).await? {
                report.sessions += 1;
            }
        }
        let known: HashSet<String> = self
            .sessions
            .list(None)
            .await?
            .into_iter()
            .map(|info| info.id.as_str().to_owned())
            .collect();
        let cutoff = SystemTime::now().checked_sub(older_than);
        for (name, modified) in self.workspace.list()? {
            let old = cutoff.is_some_and(|c| modified < c);
            if old && !known.contains(&name) && self.workspace.remove(&SessionId::new(name))? {
                report.workspaces += 1;
            }
        }
        Ok(report)
    }
}

/// What a circuit breaker is kept for: one model of one provider. A limit of one model (Z.AI's light models answer 429 under a
/// burst while its other models are fine) must not pause the others, nor the fallback model of the same provider.
fn breaker_key(selection: &Selection) -> String {
    format!("{}::{}", selection.provider, selection.model)
}

/// A hash that does not change between runs or versions, for names kept on disk or in a daemon.
#[cfg(any(feature = "docker", feature = "microvm"))]
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod breaker_key_tests {
    use super::{Selection, breaker_key};

    #[test]
    fn a_breaker_belongs_to_a_model_not_to_the_whole_provider() {
        let flash = breaker_key(&Selection::new("zai", "glm-4.5-flash"));
        let air = breaker_key(&Selection::new("zai", "glm-4.5-air"));
        assert_ne!(
            flash, air,
            "a fallback on the same provider is not held by the primary's pause"
        );
        assert_eq!(flash, breaker_key(&Selection::new("zai", "glm-4.5-flash")));
        assert_ne!(flash, breaker_key(&Selection::new("other", "glm-4.5-flash")));
    }
}
