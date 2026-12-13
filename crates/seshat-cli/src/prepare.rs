//! What a run or a chat uses, built from the options and the configuration file: tools, instructions, the approver,
//! the egress policy.

use std::sync::Arc;
use std::time::Duration;

use seshat_agent_loop::approval::Approver;
use seshat_agent_mcp::http::HttpConfig;
use seshat_agent_mcp::stdio::StdioCommand;
use seshat_agent_mcp::{McpOptions, McpServer};
use seshat_agent_memory::{Memories, Scope};
use seshat_agent_sandbox::{Level, Profile, Sandbox, SandboxConfig};
use seshat_agent_skills::{SkillSession, SkillSet};
use seshat_agent_store::SqliteStore;
use seshat_agent_tools::ToolRegistry;
use seshat_core_egress::EgressPolicy;
use seshat_model_api::CancellationToken;
use seshat_tools_files::fs::FileStates;
use seshat_tools_process::jobs::{ExecutorStart, JobLimits, Jobs};
use seshat_tools_process::process::Executor;
use seshat_web_fetch::WebFetch;
use seshat_web_search::{Brave, SearXng, SearchProvider, Tavily, WebSearch};

use crate::config::{SandboxLevel, SandboxProfile};
use crate::{INSTRUCTIONS, Options, Sink, lock, tools_with};

/// The tools, instructions and skills of a run, and the MCP servers they keep alive.
pub struct Prepared {
    /// The tools.
    pub tools: ToolRegistry,
    /// The instructions: the base ones, then the skills' catalog.
    pub instructions: String,
    skills: Option<SkillSession>,
    /// Long-term memory, when the file turns it on.
    pub memory: Option<Memory>,
    // Dropping a server ends its process: they live as long as the run.
    _servers: Vec<Arc<McpServer>>,
}

/// Long-term memory as a run uses it: the store, whose memory, how much to recall.
#[derive(Clone)]
pub struct Memory {
    /// Where memories are kept: the sessions file.
    pub store: Arc<dyn Memories>,
    /// Whose memory it is.
    pub user: String,
    /// The most characters recalled.
    pub max_chars: usize,
}

impl Memory {
    /// The scope of the memories: the user's own.
    #[must_use]
    pub fn scope(&self) -> Scope {
        Scope::User(self.user.clone())
    }
}

impl std::fmt::Debug for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Memory")
            .field("user", &self.user)
            .field("max_chars", &self.max_chars)
            .finish_non_exhaustive()
    }
}

impl Prepared {
    /// Adds what memory recalls for a conversation that starts with `query` to the instructions. A store that
    /// fails is reported on `err` and the run goes on without memory.
    pub async fn recall(&mut self, query: &str, err: &Sink) {
        let Some(memory) = &self.memory else { return };
        let scope = [memory.scope()];
        // A run recalls once, so nothing was given before.
        match seshat_agent_memory::recall(memory.store.as_ref(), &scope, query, memory.max_chars, &[]).await {
            Ok(recalled) if !recalled.block.is_empty() => {
                self.instructions.push_str("\n\n");
                self.instructions.push_str(&recalled.block);
            }
            Ok(_) => {}
            Err(error) => {
                let _ = writeln!(lock(err), "[memory: {}]", error.message());
            }
        }
    }
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("tools", &self.tools)
            .field("skills", &self.skills.is_some())
            .finish_non_exhaustive()
    }
}

impl Prepared {
    /// `tools` and the base instructions, nothing else.
    #[must_use]
    pub fn new(tools: ToolRegistry) -> Self {
        Self {
            tools,
            instructions: INSTRUCTIONS.to_owned(),
            skills: None,
            memory: None,
            _servers: Vec::new(),
        }
    }

    /// The approver of the run: the skills' in front of `fallback` when there are skills.
    pub(crate) fn approver(&self, fallback: Option<Arc<dyn Approver>>) -> Option<Arc<dyn Approver>> {
        match &self.skills {
            Some(skills) => Some(Arc::new(skills.approver(fallback))),
            None => fallback,
        }
    }
}

/// The egress policy of `options`: the file's `[egress]`, or anywhere.
#[must_use]
pub fn egress(options: &Options) -> Arc<EgressPolicy> {
    Arc::new(
        options
            .config
            .egress
            .as_ref()
            .map(crate::config::Egress::policy)
            .unwrap_or_default(),
    )
}

/// Builds what `options` asks for. An MCP server that does not start is reported on `err` and left out; a sandbox that
/// does not start is an error, since commands must not run unconfined when one was asked for.
///
/// # Errors
///
/// The sandbox could not start, or a tool could not be registered.
pub async fn prepare(options: &Options, err: &Sink, cancel: &CancellationToken) -> Result<Prepared, String> {
    let config = &options.config;
    let (executor, jobs) = shells_executor(options, err).await?;
    // The folders the sandbox keeps unreadable stay out of reach of the file tools too, which run in the host.
    let files = FileStates::default().denying(config.sandbox.iter().flat_map(|sandbox| sandbox.deny_read.clone()));
    let mut tools = tools_with(executor.as_ref(), &jobs, &files).map_err(|error| error.message().to_owned())?;
    web_tools(options, &mut tools).map_err(|error| error.message().to_owned())?;
    let mut instructions = INSTRUCTIONS.to_owned();

    let mut servers = Vec::new();
    for server in &config.mcp {
        let mut wanted = McpOptions::default();
        if let Some(secs) = server.timeout_secs {
            wanted = wanted.with_timeout(Duration::from_secs(secs));
        }
        let started = if let Some(url) = &server.url {
            let http = server
                .headers
                .iter()
                .fold(HttpConfig::new(url), |http, (name, value)| http.header(name, value))
                .with_egress(egress(options));
            McpServer::http(&server.name, http, wanted)
        } else {
            let command = server.args.iter().fold(
                StdioCommand::new(server.command.clone().unwrap_or_default()),
                StdioCommand::arg,
            );
            let command = server
                .env
                .iter()
                .fold(command, |command, (name, value)| command.env(name, value));
            McpServer::stdio(&server.name, command, wanted)
        };
        match started.tools(cancel).await {
            Ok(found) => {
                for tool in found {
                    if let Err(error) = tools.register(tool) {
                        let _ = writeln!(lock(err), "[mcp `{}`: {}]", server.name, error.message());
                    }
                }
                servers.push(started);
            }
            Err(error) => {
                let _ = writeln!(lock(err), "[mcp `{}` left out: {}]", server.name, error.message());
            }
        }
    }

    let skills = match &config.skills {
        Some(skills) if !skills.folders.is_empty() => {
            let (set, problems) = SkillSet::discover(&skills.folders);
            for problem in &problems {
                let _ = writeln!(lock(err), "[skill left out: {problem}]");
            }
            let session = SkillSession::new(Arc::new(set));
            let catalog = session.skills().catalog();
            if !catalog.is_empty() {
                instructions.push_str("\n\n");
                instructions.push_str(&catalog);
                tools
                    .register(session.tool())
                    .map_err(|error| error.message().to_owned())?;
            }
            Some(session)
        }
        _ => None,
    };
    Ok(Prepared {
        tools,
        instructions,
        skills,
        memory: memory(options)?,
        _servers: servers,
    })
}

/// The memory of `options`: the sessions file, when `[memory]` turns it on.
fn memory(options: &Options) -> Result<Option<Memory>, String> {
    let Some(config) = options.config.memory.as_ref().filter(|memory| memory.enabled) else {
        return Ok(None);
    };
    if let Some(parent) = options.sessions_file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("the memory: {error}"))?;
    }
    let store =
        SqliteStore::open(&options.sessions_file).map_err(|error| format!("the memory: {}", error.message()))?;
    Ok(Some(Memory {
        store: Arc::new(store),
        user: config.user.clone().unwrap_or_else(|| "default".to_owned()),
        max_chars: config.max_chars.unwrap_or(0),
    }))
}

/// `web_fetch`, always; `web_search` when a provider is set.
fn web_tools(options: &Options, tools: &mut ToolRegistry) -> seshat_core_types::Result<()> {
    use crate::config::SearchKind;
    let mut fetch = WebFetch::new(egress(options))?;
    if let Some(browser) = seshat_web_browser::Browser::detect() {
        // With a sandbox, the browser listens on no port, which its commands could drive (23.8h).
        browser.set_pipe_launcher(options.config.sandbox.as_ref().map(|sandbox| sandbox.program.clone()));
        fetch = fetch.with_renderer(std::sync::Arc::new(browser));
    }
    tools.register_typed(fetch)?;
    let providers: Vec<Arc<dyn SearchProvider>> = options
        .search
        .iter()
        .map(|setting| -> Arc<dyn SearchProvider> {
            match setting.kind {
                SearchKind::Brave => Arc::new(Brave::new(&setting.value)),
                SearchKind::Searxng => Arc::new(SearXng::new(&setting.value)),
                _ => Arc::new(Tavily::new(&setting.value)),
            }
        })
        .collect();
    if !providers.is_empty() {
        tools.register_typed(WebSearch::new(egress(options), providers)?)?;
    }
    Ok(())
}

/// Where the shells run: the host, or the sandbox of the file (a first one for the commands, a new one for each
/// background job, since a sandbox runs one command at a time).
async fn shells_executor(options: &Options, err: &Sink) -> Result<(Option<Arc<dyn Executor>>, Jobs), String> {
    let wanted = options.config.sandbox.as_ref().map(|sandbox| {
        let mut wanted = SandboxConfig::new(&sandbox.program)
            .require(match sandbox.require {
                SandboxLevel::Full => Level::Full,
                _ => Level::Degraded,
            })
            .allow_network(sandbox.allow_network);
        if sandbox.profile == SandboxProfile::Project {
            wanted = wanted.profile(Profile::Project {
                capability_sid: sandbox.capability_sid.clone().unwrap_or_default(),
                deny_read: sandbox.deny_read.clone(),
            });
        }
        wanted
    });
    Ok(match wanted {
        None => (None, Jobs::on_host(JobLimits::default())),
        Some(wanted) => {
            let started = Sandbox::start(wanted.clone())
                .await
                .map_err(|error| format!("the sandbox: {}", error.message()))?;
            let _ = writeln!(lock(err), "[sandbox: {:?}]", started.level());
            // A sandbox runs one command at a time: each background job gets its own.
            let start: ExecutorStart = Arc::new(move || {
                let wanted = wanted.clone();
                Box::pin(async move {
                    let sandbox: Arc<dyn Executor> = Arc::new(Sandbox::start(wanted).await?);
                    Ok(sandbox)
                })
            });
            (Some(Arc::new(started)), Jobs::new(start, JobLimits::default()))
        }
    })
}
