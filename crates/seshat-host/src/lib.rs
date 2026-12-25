//! The local host of the Seshat apps (ADR 0008): what the Go `seshat-backend` did for one user, as a library.
//!
//! This first part (step 14.7a) holds what everything else stands on: [`Sessions`] with the product's fields,
//! [`SettingsStore`], the attached [`FileStore`], and the platform traits ([`Identity`], [`Workspace`], [`Projects`])
//! with their local implementations, all opened together by [`Host::open`] on one data folder.
//!
//! ```no_run
//! use seshat_host::{Host, NewSession};
//!
//! # async fn demo() -> seshat_core_types::Result<()> {
//! let host = Host::open("data")?;
//! let session = host.sessions().create(NewSession::default()).await?;
//! host.sessions().rename(&session.id, "First chat").await?;
//! let folder = host.workspace().session_dir(&session.id)?;
//! # let _ = folder;
//! # Ok(())
//! # }
//! ```

mod permissions;
pub use permissions::always_places::AlwaysPlace;
mod analytics;
mod automation;
mod extensions;
mod github;
mod host;
mod memory;
mod models;
mod project;
mod sandbox;
mod store;
mod teams;
mod turn;
mod util;
mod web;

pub use automation::{
    AUTOMATION_TOOLS, Automation, Job, JobMode, JobPatch, JobRole, JobRun, JobStatus, Missed, NewJob, RunStatus,
    Trigger,
};
pub use extensions::connectors::{CONNECTOR_PREFIX, ConnectorEntry, ConnectorState, ConnectorTool, Connectors};
pub use extensions::mcp::{MCP_KEPT_VALUE, Mcp, McpServerConfig, McpStatus, McpTool, McpTransport};
pub use extensions::playwright::{
    NodeInfo, PLAYWRIGHT_SERVER, PlaywrightInstall, PlaywrightSettings, PlaywrightStatus,
};
pub use extensions::skill_env::{CommandNeed, NodePlan, PythonPlan, SkillInstallPlan};
pub use extensions::skill_repos::{CatalogItem, INSTALL_FILE, InstalledRepo, SkillRepoEntry, SkillRepos};
pub use extensions::skills::{CLAUDE_CODE, CODEX, ScannedSkill, SkillInfo, SkillSources, Skills};
pub use github::{
    GitHub, GitHubAccount, GitHubAgentAccess, GitHubApp, GitHubBranch, GitHubCode, GitHubError, GitHubFilter,
    GitHubInstallation, GitHubInstallations, GitHubInstalledRepository, GitHubPage, GitHubProjectAccess,
    GitHubPullCandidate, GitHubRead, GitHubRemote, GitHubRepository, GitHubRights, GitHubSignIn, ProjectRepository,
    RepositoryProblem,
};
pub use host::{Host, ProjectRemoval, SweepReport};
pub use memory::conversation_search::{SESSION_READ_TOOL, SESSION_SEARCH_TOOL};
pub use memory::memory_tools::MEMORY_TOOLS;
pub use memory::{ConflictMode, MemoryChange, MemoryRequests, MemorySettings};
pub use models::account::ChatGptAccount;
pub use models::downloads::{DownloadInfo, DownloadState, ImportInfo, Machine, VariantFit};
pub use models::gpu::Gpu;
pub use models::installer::{InstallOption, InstallPlan, InstallStatus};
pub use models::llama_server::{LlamaServerStatus, ModelFile};
pub use models::local::EngineStatus;
pub use models::local_models::LocalModelEntry;
pub use models::ollama_models::PullInfo;
pub use models::providers::{ProviderConfig, ProviderKind, Providers, Selection};
pub use models::semantic::EmbedderCheck;
pub use models::title_model::{TITLE_MODELS, TitleModel, TitleModelStatus, TitlesStatus};
pub use models::{ModelEntry, ModelSource, build_chatgpt_model, build_model, live_models, merge_models};
pub use project::board::{
    Boards, Brief, Card, CardChange, CardMove, Column, LocalBoards, Milestone, MilestoneChange, Mover, NewCard,
    NewMilestone,
};
pub use project::board_tools::METHOD;
pub use project::changes::{ChangeKind, FileChanges, FolderChanges, LineMark, MarkKind, PathChange, RepositoryState};
pub use project::checks::{ChecksRun, ProjectChecks};
pub use project::command_changes::{CallChanges, CallFile};
pub use project::follow::{Following, NotFollowed};
pub use project::language::language_server_specs;
pub use project::pull_request::{ForgeFuture, GitHubCli, NewPullRequest, PullRequest, PullRequestState, PullRequests};
pub use project::review::{REVIEWER, ReviewRecord};
pub use project::workflow::{
    Edge, RunDecision, RunEvent, RunGit, RunHandle, RunRequest, RunState, Step, StepKind, StepRecord, StepState,
    Workflow, WorkflowRun, workflows,
};
pub use sandbox::sandbox_folder::{FolderRepair, FolderState, SandboxFolder};
pub use sandbox::{SandboxSettings, SandboxStatus, default_deny_read, sandbox_supported};
pub use seshat_agent_mailbox::{Kind as MailKind, Message as MailMessage, To as MailTo};
pub use seshat_agent_meetings::{Contribution, Meeting, NewMeeting, State as MeetingState};
/// What memory holds: records with their scope, origin and status (for [`Host::memories`] and [`Host::keep_memory`]).
pub use seshat_agent_memory::{
    Category as MemoryCategory, Memory, MemoryId, NewMemory, Origin as MemoryOrigin, Scope as MemoryScope,
    Status as MemoryStatus,
};
pub use seshat_agent_playbooks::{Playbook, Step as PlaybookStep, StepKind as PlaybookStepKind};
/// The rich answer families a turn teaches, and the words each adds (shown next to its switch in Settings), 14.16b.
pub use seshat_agent_prompt::{RichFamilies, rich_family_words};
/// What a child of the `agent` tool does, in [`TurnEvent::SubAgent`].
pub use seshat_agent_team::ChildEvent;
pub use seshat_agent_wakeup::State as WakeState;
/// The token the host's long operations take to be cancelled (`Host::mcp_reload`...), so an app needs no other crate for it.
pub use seshat_model_api::CancellationToken;
pub use seshat_model_local::huggingface::Fit;
/// Tells the PDF page renderer of a folder where its pdfium library may be (the app's resource folder).
pub use seshat_tools_documents::add_pdfium_folder;
/// The presets of a conversation's browser network, for [`BrowserSettings::set_network`].
pub use seshat_web_browser::NetworkPreset;
/// The conversations' browsers, and what a person sees of one and does in it (14.10b3), for [`Host::browsers`].
pub use seshat_web_browser::{
    BrowserSessions, BrowserView, BrowserWatch, PersonInput, PersonReply, PointerPhase, ViewFrame, ViewPage, WatchEvent,
};
pub use store::files::{FileRecord, FileStore, file_markdown};
pub use store::platform::{
    Identity, LocalIdentity, LocalProjects, LocalWorkspace, PROJECT_COLORS, Project, ProjectChange, Projects, User,
    Workspace,
};
pub use store::secrets::{FileSecrets, SEALING_KEY_FILE, Secrets};
pub use store::sessions::{
    ChildOutcome, ChildSession, KeptChild, NewSession, SUBAGENT_SOURCE, SessionInfo, SessionMeta, Sessions,
    TokenActivity, TokenDay, WORKFLOW_SOURCE,
};
pub use store::settings::SettingsStore;
pub use store::tasks::{RUNNING, TaskInfo, TaskJob, TaskReporter, TaskStatus, Tasks};
pub use teams::playbooks::{PlaybookAnswer, PlaybookRun, PlaybookRunState, Waiting as PlaybookWaiting};
pub use teams::role_sessions::RoleSession;
pub use teams::roles::{LocalRoles, Role, RoleMode, RolePlace, RoleTemplate, Roles, templates as role_templates};
pub use teams::team_asks::{TeamAsk, TeamAskState};
pub use teams::wake::WakeTemplate;
pub use teams::workspaces::{Handoff, Refresh, RoleWorkspace, role_branch};
pub use teams::{LocalTeams, Team, Teams};
pub use turn::agents::{AgentPreset, Agents};
pub use turn::config_tool::CONFIG_TOOL;
pub use turn::gauge::CONTEXT_TOOL;
pub use turn::goals::{GOAL_TOOLS, Goal, GoalStatus, Goals, MAX_OBJECTIVE_CHARS};
pub use turn::hooks::{HookEvent, Hooks, PreToolHook};
pub use turn::standard::{standard_factory, standard_tools};
pub use turn::{
    AgentTools, DEFAULT_CONTEXT_WINDOW, PermissionMode, ToolEnv, ToolFactory, TurnEvent, TurnHandle, TurnRequest,
    running_elevated, stop_word, tool_result_text,
};
pub use web::browser::{
    AGENT_AUTO, AGENT_CHOICES, AGENT_PLAYWRIGHT, AGENT_SESHAT, BrowserPrefs, BrowserSettings, INTERNAL_BROWSER,
    SEARCH_ENGINES, agent_browser,
};
pub use web::libraries::{LIBRARY_HOSTS, LibraryFile, rewrite_library_urls};
pub use web::search::{
    DomainCategory, EnvLookup, SearchKind, SearchProviderConfig, SearchProviderUpdate, SearchStatus, SearchTest,
    WebSearchPrefs, WebSearchSettings, apply_domain_policy, domain_catalog, normalize_domain,
};
pub use web::search_log::{SearchLogEntry, SearchLogStatus};
