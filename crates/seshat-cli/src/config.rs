//! The configuration file: what a flag or a variable does not say. Unknown keys are errors, and every error says where.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use seshat_agent_loop::danger::{Guard, Protection};
use seshat_agent_loop::permissions::{Mode, Policy};
use seshat_core_egress::EgressPolicy;

/// The whole file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Config {
    /// `openai`, `anthropic`, `chatgpt`, `ollama` or `scripted`.
    pub provider: Option<String>,
    /// The model id.
    pub model: Option<String>,
    /// The API root.
    pub base_url: Option<String>,
    /// The variable that holds the API key; the key itself never goes in the file.
    pub api_key_env: Option<String>,
    /// The context window an `ollama` model is loaded with.
    pub num_ctx: Option<u32>,
    /// The most model calls per answer.
    pub max_turns: Option<u32>,
    /// The context budget of a chat.
    pub context: Option<u64>,
    /// The permission policy.
    pub permissions: Option<Permissions>,
    /// MCP servers.
    #[serde(default)]
    pub mcp: Vec<McpServerConfig>,
    /// Skill folders.
    pub skills: Option<Skills>,
    /// The sandbox commands run in.
    pub sandbox: Option<Sandbox>,
    /// Where requests may go.
    pub egress: Option<Egress>,
    /// The web tools.
    pub web: Option<Web>,
    /// Long-term memory.
    pub memory: Option<Memory>,
}

/// `[memory]`: what conversations teach is kept and recalled into later ones. Off unless `enabled`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Memory {
    /// Turns memory on. Default: false.
    #[serde(default)]
    pub enabled: bool,
    /// Whose memory it is. Default: `default`.
    pub user: Option<String>,
    /// The most characters recalled into a conversation. Default: 6,000.
    pub max_chars: Option<usize>,
}

/// A search service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SearchKind {
    /// Tavily, with a key.
    Tavily,
    /// Brave Search, with a key.
    Brave,
    /// A `SearXNG` instance, at a URL.
    Searxng,
}

/// One `[[web.search]]` provider, tried in the order written.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SearchProviderConfig {
    /// Which service.
    pub kind: SearchKind,
    /// The variable holding its key (Tavily, Brave).
    pub key_env: Option<String>,
    /// Its address (`SearXNG`).
    pub url: Option<String>,
}

/// `[web]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Web {
    /// The search providers, in order.
    #[serde(default)]
    pub search: Vec<SearchProviderConfig>,
}

/// What a call no rule matches gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum PermissionMode {
    /// Changes are asked.
    #[default]
    Ask,
    /// Changes are denied.
    ReadOnly,
    /// Runs without asking all the time; dangers and protected places are still asked about each time (27.2).
    Auto,
    /// Full access: nothing is asked but the removal of a home, a drive or a system folder.
    Full,
}

/// `[permissions]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Permissions {
    /// The mode.
    #[serde(default)]
    pub mode: PermissionMode,
    /// Rules that let calls run (`"bash(git status*)"`).
    #[serde(default)]
    pub allow: Vec<String>,
    /// Rules that ask.
    #[serde(default)]
    pub ask: Vec<String>,
    /// Rules that deny; they win over the others.
    #[serde(default)]
    pub deny: Vec<String>,
}

impl Permissions {
    /// The policy these say.
    #[must_use]
    pub fn policy(&self) -> Policy {
        let mode = match self.mode {
            PermissionMode::Ask => Mode::AskForWrites,
            PermissionMode::ReadOnly => Mode::ReadOnly,
            PermissionMode::Auto | PermissionMode::Full => Mode::Auto,
        };
        // Autonomous and full access, as in the host: the dangers are asked about each time (27.2). Run as administrator or
        // root they are not given: changes are asked, as in the default mode.
        let base = match self.mode {
            PermissionMode::ReadOnly => Policy::new(mode),
            PermissionMode::Auto | PermissionMode::Full if seshat_host::running_elevated() => {
                Policy::new(Mode::AskForWrites).guarded(Guard::new(Protection::default()))
            }
            PermissionMode::Full => Policy::new(mode).guarded(Guard::new(Protection::default()).removal_only()),
            PermissionMode::Ask | PermissionMode::Auto => Policy::new(mode).guarded(Guard::new(Protection::default())),
        };
        let policy = self.allow.iter().fold(base, |policy, rule| policy.allow(rule));
        let policy = self.ask.iter().fold(policy, |policy, rule| policy.ask(rule));
        self.deny.iter().fold(policy, |policy, rule| policy.deny(rule))
    }
}

/// One `[[mcp]]` server: a command it is started with, or a URL it is reached at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct McpServerConfig {
    /// Its name; its tools are `mcp__<name>__<tool>`.
    pub name: String,
    /// The program, for a server started as a child process.
    pub command: Option<String>,
    /// Its arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Variables set for it.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The endpoint, for a server reached over HTTP.
    pub url: Option<String>,
    /// Headers sent to it.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// The longest one request may take.
    pub timeout_secs: Option<u64>,
}

/// `[skills]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Skills {
    /// Folders holding skills, first wins on a name found twice.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
}

/// The sandbox profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SandboxProfile {
    /// Only the working directory, no network.
    #[default]
    Strict,
    /// Real project work; `deny_read` folders unreadable.
    Project,
}

/// The lowest level accepted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SandboxLevel {
    /// A part of the confinement, with what is missing named.
    #[default]
    Degraded,
    /// All of it.
    Full,
}

/// `[sandbox]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Sandbox {
    /// The `seshat-sandboxd` binary.
    pub program: PathBuf,
    /// The profile.
    #[serde(default)]
    pub profile: SandboxProfile,
    /// The capability SID of the `project` profile.
    pub capability_sid: Option<String>,
    /// Folders the `project` profile must not read.
    #[serde(default)]
    pub deny_read: Vec<PathBuf>,
    /// The lowest level accepted.
    #[serde(default)]
    pub require: SandboxLevel,
    /// Whether commands may use the network.
    #[serde(default)]
    pub allow_network: bool,
}

/// What a destination no rule matches gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum EgressDefault {
    /// Allowed.
    #[default]
    Allow,
    /// Denied.
    Deny,
}

/// `[egress]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Egress {
    /// The default.
    #[serde(default)]
    pub default: EgressDefault,
    /// Destinations allowed (`host`, `*.domain`, `host:port`).
    #[serde(default)]
    pub allow: Vec<String>,
    /// Destinations denied; they win.
    #[serde(default)]
    pub deny: Vec<String>,
}

impl Egress {
    /// The policy these say.
    #[must_use]
    pub fn policy(&self) -> EgressPolicy {
        let start = match self.default {
            EgressDefault::Allow => EgressPolicy::allow_all(),
            EgressDefault::Deny => EgressPolicy::deny_all(),
        };
        let policy = self.allow.iter().fold(start, |policy, rule| policy.allow(rule));
        self.deny.iter().fold(policy, |policy, rule| policy.deny(rule))
    }
}

impl Config {
    /// Reads `path`. A missing file is `None` when `required` is false (the default file), an error otherwise.
    ///
    /// # Errors
    ///
    /// The file cannot be read, is not valid TOML, has an unknown key or a wrong value (the message gives the line
    /// and column), or holds a server with both a command and a URL, or neither, or two servers of one name.
    pub fn load(path: &Path, required: bool) -> Result<Option<Self>, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !required => return Ok(None),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        Self::parse(&text)
            .map(Some)
            .map_err(|problem| format!("{}: {problem}", path.display()))
    }

    /// Reads a configuration from `text`.
    ///
    /// # Errors
    ///
    /// As [`Config::load`], without the file name.
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|error| {
            let at = error.span().map(|span| {
                let before = &text[..span.start.min(text.len())];
                let line = before.matches('\n').count() + 1;
                let column = before
                    .rfind('\n')
                    .map_or(before.chars().count(), |at| before[at + 1..].chars().count())
                    + 1;
                format!("line {line}, column {column}: ")
            });
            format!("{}{}", at.unwrap_or_default(), error.message())
        })?;
        let mut names = Vec::new();
        for server in &config.mcp {
            if server.name.trim().is_empty() {
                return Err("an [[mcp]] server has no name".to_owned());
            }
            if names.contains(&server.name.as_str()) {
                return Err(format!("[[mcp]] `{}` is defined twice", server.name));
            }
            names.push(&server.name);
            if server.command.is_some() == server.url.is_some() {
                return Err(format!(
                    "[[mcp]] `{}`: give `command` or `url`, one of them",
                    server.name
                ));
            }
        }
        for provider in config.web.iter().flat_map(|web| &web.search) {
            let ok = match provider.kind {
                SearchKind::Searxng => provider.url.is_some(),
                _ => provider.key_env.is_some(),
            };
            if !ok {
                return Err(format!(
                    "[[web.search]] `{:?}`: Tavily and Brave need `key_env`, SearXNG needs `url`",
                    provider.kind
                )
                .to_lowercase());
            }
        }
        if config
            .sandbox
            .as_ref()
            .is_some_and(|sandbox| sandbox.profile == SandboxProfile::Project && sandbox.capability_sid.is_none())
        {
            return Err("[sandbox]: the `project` profile needs a `capability_sid`".to_owned());
        }
        Ok(config)
    }
}
