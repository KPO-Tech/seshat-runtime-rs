//! Agent presets: a named persona with its own prompt, model, tools and limit, chosen for a turn or called by a parent
//! as a sub-agent type.

use serde::{Deserialize, Serialize};

use crate::store::settings::SettingsStore;
use crate::util::invalid;

const AGENTS: &str = "agents";
const MAX_PROMPT_CHARS: usize = 64_000;

/// A preset. Stored in the settings; never holds a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentPreset {
    /// Its id: lower case letters, digits, `-` and `_`.
    pub slug: String,
    /// A name to show.
    pub name: String,
    /// When a parent should hand work to it (shown in the sub-agent tool).
    #[serde(default)]
    pub when_to_use: String,
    /// Added to the system prompt (it extends the engine's, it does not replace it).
    #[serde(default)]
    pub system_prompt: String,
    /// A model id of the provider in use, replacing the chosen one.
    #[serde(default)]
    pub model: Option<String>,
    /// The tools it may use: exact names, or a prefix ending in `*`; `None` means all.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// Tools it may not use, in the same form; they win over `tools`.
    #[serde(default)]
    pub disallowed_tools: Vec<String>,
    /// The most model calls a turn may make.
    #[serde(default)]
    pub max_turns: Option<u32>,
    /// `read_only` makes the preset's turns read only whatever the request asks (14.20c); the other modes are stored,
    /// not applied: the request's mode wins.
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// When not empty, only the tools of these MCP servers (by name) are kept among the MCP tools.
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    /// The skills it may start, by name, and no others; `None` means every skill the host offers.
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    /// An icon name for the UI.
    #[serde(default)]
    pub icon: Option<String>,
    /// Whether it is offered.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// The slug of the built-in analyst preset (33.2): what a session begun as an analysis runs as.
pub(crate) const ANALYST_SLUG: &str = "analyst";

impl AgentPreset {
    /// The analyst: no text of its own (its prompt is the analyst profile of the prompt crate), the analysis engine as the only MCP
    /// server, every other tool of the host as the person has them. A preset stored under the same slug replaces it.
    #[must_use]
    pub fn analyst() -> Self {
        let mut preset = Self::new(ANALYST_SLUG, "Analyst");
        preset.mcp_servers = vec!["analytics".to_owned()];
        preset
    }

    /// Whether this is the analyst, by its slug (a stored override keeps it).
    #[must_use]
    pub fn is_analyst(&self) -> bool {
        self.slug == ANALYST_SLUG
    }

    /// An enabled preset with a slug and a name and nothing else (set the fields after).
    #[must_use]
    pub fn new(slug: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            slug: slug.into(),
            name: name.into(),
            when_to_use: String::new(),
            system_prompt: String::new(),
            model: None,
            tools: None,
            disallowed_tools: Vec::new(),
            max_turns: None,
            permission_mode: None,
            mcp_servers: Vec::new(),
            skills: None,
            icon: None,
            enabled: true,
        }
    }

    /// Whether the preset lets the tool `name` through (the MCP server filter is the turn's).
    #[must_use]
    pub fn allows(&self, name: &str) -> bool {
        let listed = |patterns: &[String]| patterns.iter().any(|p| matches_pattern(p, name));
        if listed(&self.disallowed_tools) {
            return false;
        }
        self.tools.as_deref().is_none_or(listed)
    }

    /// The skills of `set` this preset may start.
    #[must_use]
    pub fn skills_of(&self, set: seshat_agent_skills::SkillSet) -> seshat_agent_skills::SkillSet {
        match &self.skills {
            Some(names) => set.only(names),
            None => set,
        }
    }

    /// Whether its turns are read only, whatever the request asks.
    #[must_use]
    pub fn read_only(&self) -> bool {
        matches!(
            self.permission_mode.as_deref().map(str::trim),
            Some("read_only" | "readOnly")
        )
    }
}

/// An exact name, `*` for all, or a prefix ending in `*`.
pub(crate) fn matches_pattern(pattern: &str, name: &str) -> bool {
    let pattern = pattern.trim();
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => pattern == name,
    }
}

/// The presets of a host, over its settings.
#[derive(Clone, Copy)]
pub struct Agents<'a> {
    settings: &'a SettingsStore,
}

impl std::fmt::Debug for Agents<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agents").finish_non_exhaustive()
    }
}

impl<'a> Agents<'a> {
    pub(crate) fn new(settings: &'a SettingsStore) -> Self {
        Self { settings }
    }

    /// Every preset, in the order they were added.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn list(&self) -> seshat_core_types::Result<Vec<AgentPreset>> {
        Ok(self.settings.get(AGENTS)?.unwrap_or_default())
    }

    /// The preset `slug`: a stored one, else a built-in one (the `reviewer`, 14.20c), which a stored preset with its
    /// slug replaces.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn get(&self, slug: &str) -> seshat_core_types::Result<Option<AgentPreset>> {
        let stored = self.list()?.into_iter().find(|a| a.slug == slug);
        Ok(stored.or_else(|| (slug == crate::project::review::REVIEWER).then(crate::project::review::reviewer)))
    }

    /// Adds a preset, or replaces the one with the same slug (its place in the list is kept).
    ///
    /// # Errors
    /// The slug is not lower case letters, digits, `-` and `_`, the name is empty, the prompt is longer than 64 000
    /// characters, a limit is zero, or the settings cannot be written.
    pub fn upsert(&self, preset: AgentPreset) -> seshat_core_types::Result<AgentPreset> {
        let ok = !preset.slug.is_empty()
            && preset.slug.len() <= 64
            && preset
                .slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !ok {
            return Err(invalid(format!(
                "`{}` is not a valid agent slug (lower case letters, digits, `-` and `_`)",
                preset.slug
            )));
        }
        if preset.name.trim().is_empty() {
            return Err(invalid("an agent needs a name"));
        }
        if preset.system_prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(invalid("the system prompt is longer than 64 000 characters"));
        }
        if preset.max_turns == Some(0) {
            return Err(invalid("`max_turns` must be at least 1"));
        }
        let preset = AgentPreset {
            name: preset.name.trim().to_owned(),
            model: preset.model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()),
            ..preset
        };
        let mut all = self.list()?;
        match all.iter_mut().find(|a| a.slug == preset.slug) {
            Some(slot) => *slot = preset.clone(),
            None => all.push(preset.clone()),
        }
        self.settings.set(AGENTS, &all)?;
        Ok(preset)
    }

    /// Deletes a preset; `false` when there was none.
    ///
    /// # Errors
    /// The settings cannot be read or written.
    pub fn remove(&self, slug: &str) -> seshat_core_types::Result<bool> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|a| a.slug != slug);
        if all.len() == before {
            return Ok(false);
        }
        self.settings.set(AGENTS, &all)?;
        Ok(true)
    }
}
