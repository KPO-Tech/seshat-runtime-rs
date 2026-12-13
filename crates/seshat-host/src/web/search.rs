//! Web search: the providers (which are on, in which order, their keys in the secrets, the environment as a fallback),
//! the preferences (on or off, the default domains, a daily quota) and the guard that applies them to every search of
//! the model.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use seshat_web_search::{
    Brave, Exa, Jina, KeylessSearch, LangSearch, SearXng, SearchGuard, SearchOutcome, SearchProvider, SearchQuery,
    Tavily,
};

use crate::store::secrets::Secrets;
use crate::store::settings::SettingsStore;
use crate::util::invalid;
use crate::web::search_log::SearchLedger;

const SEARCH: &str = "web_search";
const SEARXNG_DETECTION: &str = "searxng_detection";
const PREFS: &str = "web_search_prefs";

/// Looks a variable of the environment up (the process's, or a test's).
pub type EnvLookup = dyn Fn(&str) -> Option<String> + Send + Sync;

/// The kinds of search provider the host calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SearchKind {
    /// Brave Search (a key).
    Brave,
    /// Exa (a key).
    Exa,
    /// Jina search (a key).
    Jina,
    /// `LangSearch` (a free key).
    Langsearch,
    /// A `SearXNG` instance (its URL; a user name and a password when it is behind a login).
    Searxng,
    /// Tavily (a key).
    Tavily,
    /// Official keyless sources asked at once (Wikipedia, `DuckDuckGo`'s instant answers, Stack Overflow and Hacker
    /// News), 14.10j2: on unless turned off, always last, not a search of the whole web.
    Keyless,
}

impl SearchKind {
    /// Every kind, in the default order a host tries them: the order of the Go runtime, Brave after Exa.
    pub const ALL: [Self; 7] = [
        Self::Tavily,
        Self::Exa,
        Self::Brave,
        Self::Jina,
        Self::Langsearch,
        Self::Searxng,
        Self::Keyless,
    ];

    /// Its name in settings, routes and messages.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::Exa => "exa",
            Self::Jina => "jina",
            Self::Langsearch => "langsearch",
            Self::Searxng => "searxng",
            Self::Tavily => "tavily",
            Self::Keyless => "keyless",
        }
    }

    /// The kind named `word` (as [`word`](Self::word) gives it, any case).
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.word().eq_ignore_ascii_case(word.trim()))
    }

    /// Its name for a person.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Brave => "Brave Search",
            Self::Exa => "Exa",
            Self::Jina => "Jina AI",
            Self::Langsearch => "LangSearch",
            Self::Searxng => "SearXNG",
            Self::Tavily => "Tavily",
            Self::Keyless => "Seshat (no key)",
        }
    }

    /// Whether it needs a key (all but `SearXNG`, whose password is optional, and the keyless sources).
    #[must_use]
    pub fn needs_key(self) -> bool {
        !matches!(self, Self::Searxng | Self::Keyless)
    }

    /// Whether it needs an address (`SearXNG`).
    #[must_use]
    pub fn needs_url(self) -> bool {
        self == Self::Searxng
    }

    /// The address offered for it: the local instance of `scripts/searxng` (port 8888; 8080 is llama-server's).
    #[must_use]
    pub fn default_url(self) -> Option<&'static str> {
        (self == Self::Searxng).then_some("http://localhost:8888")
    }

    /// Where a person makes a key for it (14.10j2b): its sign-up or key page. `None` for `SearXNG` (an instance of
    /// one's own) and the keyless sources.
    #[must_use]
    pub fn signup_url(self) -> Option<&'static str> {
        // Read on each provider's own pages on 2026-11-20 (14.10j2b).
        match self {
            Self::Tavily => Some("https://app.tavily.com/home"),
            Self::Exa => Some("https://dashboard.exa.ai/api-keys"),
            Self::Brave => Some("https://api-dashboard.search.brave.com/register"),
            Self::Jina => Some("https://jina.ai/reader"),
            Self::Langsearch => Some("https://langsearch.com/dashboard"),
            Self::Searxng | Self::Keyless => None,
        }
    }

    /// What its free plan gives, in a short line, or `None` when it has none to make (`SearXNG`, the keyless sources).
    /// Plans change: these were read on the providers' pricing pages on 2026-11-20 and only what they state is said.
    #[must_use]
    pub fn free_tier(self) -> Option<&'static str> {
        match self {
            Self::Tavily => Some("1,000 credits a month, no card needed."),
            Self::Exa => Some("$10 of credits a month (about 2,500 searches), no payment method needed."),
            Self::Brave => Some("Free credits every month; a card may be asked to prevent abuse."),
            Self::Jina => Some("10 million free tokens with a new key."),
            Self::Langsearch => Some("A free daily allowance."),
            Self::Searxng | Self::Keyless => None,
        }
    }

    /// Its place in the default order (lower first).
    #[must_use]
    pub fn priority(self) -> usize {
        Self::ALL.iter().position(|kind| *kind == self).unwrap_or(usize::MAX)
    }

    /// The variable of the environment holding its key (`SearXNG`: its password), the names of the Go runtime.
    fn key_variable(self) -> Option<&'static str> {
        Some(match self {
            Self::Brave => "BRAVE_API_KEY",
            Self::Exa => "EXA_API_KEY",
            Self::Jina => "JINA_API_KEY",
            Self::Langsearch => "LANGSEARCH_API_KEY",
            Self::Searxng => "SEARXNG_AUTH_PASSWORD",
            Self::Tavily => "TAVILY_API_KEY",
            Self::Keyless => return None,
        })
    }
}

/// One provider as stored. Never holds a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SearchProviderConfig {
    /// Which provider.
    pub kind: SearchKind,
    /// Whether it is used.
    pub enabled: bool,
    /// Its URL: required for `SearXNG`, a replacement for the default one otherwise.
    #[serde(default)]
    pub base_url: Option<String>,
    /// The user name of a `SearXNG` behind a login (its password is kept with the keys).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_username: Option<String>,
}

impl SearchProviderConfig {
    /// An enabled provider of `kind` with its default URL.
    #[must_use]
    pub fn new(kind: SearchKind) -> Self {
        Self {
            kind,
            enabled: true,
            base_url: None,
            auth_username: None,
        }
    }
}

/// What a listing shows of a provider: whether it can be used, never its key.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// Four independent facts a settings page shows side by side, not a state machine folded into flags.
#[allow(clippy::struct_excessive_bools)]
pub struct SearchStatus {
    /// The stored record, or the default one of a provider never set up.
    pub config: SearchProviderConfig,
    /// Whether it was set up (a record is stored).
    pub configured: bool,
    /// Whether a key is stored (`SearXNG`: a password).
    pub has_key: bool,
    /// Whether what it lacks in the settings comes from the environment (a key, an address), the fallback being on.
    pub from_env: bool,
    /// Whether the provider is enabled and complete, so the turn's `web_search` will use it.
    pub usable: bool,
}

/// A change to one provider, from a settings page. `None` leaves a field as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchProviderUpdate {
    /// On or off.
    pub enabled: Option<bool>,
    /// A new key (`SearXNG`: its password); empty removes the stored one.
    pub api_key: Option<String>,
    /// A new address (kept as given, the default one too: a page sends the address its field shows); empty removes it.
    pub base_url: Option<String>,
    /// A new user name (`SearXNG`); empty removes it.
    pub auth_username: Option<String>,
}

impl SearchProviderUpdate {
    /// No change yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// What a test of a provider found.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchTest {
    /// Whether it answered.
    pub ok: bool,
    /// How long it took, in milliseconds.
    pub latency_ms: u64,
    /// Why it failed (empty when it answered).
    pub error: String,
}

/// The web search preferences of the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct WebSearchPrefs {
    /// Whether the model may search the web at all (off: no `web_search`).
    pub enabled: bool,
    /// Whether a provider with no key or address in the settings takes them from the environment.
    pub allow_env_fallback: bool,
    /// Only these domains, when not empty: every search is narrowed to them.
    pub allowed_domains: Vec<String>,
    /// Never these domains, added to what the model asks.
    pub blocked_domains: Vec<String>,
    /// The most searches a day that ask a provider (an answer from the cache does not count); 0 is no limit.
    pub max_queries_per_day: u32,
    /// Whether the results are also put in order of meaning, by the embedding model the person chose (off unless asked: the
    /// question and the results' short texts go to that model, which may be a remote provider).
    pub semantic_rerank: bool,
}

impl Default for WebSearchPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_env_fallback: true,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_queries_per_day: 0,
            semantic_rerank: false,
        }
    }
}

impl WebSearchPrefs {
    /// The default preferences: on, the environment as a fallback, no domain rule, no limit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// One category of the domain catalogue a page offers to pick allowed domains from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DomainCategory {
    /// Its id (`tech_ai`).
    pub id: String,
    /// Its name for a person.
    pub label: String,
    /// The name of its icon.
    pub icon: String,
    /// Its domains.
    pub domains: Vec<String>,
}

/// The domain catalogue: 14 categories of sources, from the Go runtime's `DomainCatalog` (2026-11-17).
///
/// # Errors
/// Never in practice: the catalogue is part of the binary and a test reads it.
pub fn domain_catalog() -> seshat_core_types::Result<Vec<DomainCategory>> {
    serde_json::from_str(include_str!("search_domains.json")).map_err(|e| {
        seshat_core_types::Error::new(
            seshat_core_types::ErrorKind::Storage,
            format!("the domain catalogue is broken: {e}"),
        )
    })
}

/// `domain` as a rule holds it: lower case, no scheme, no `www.`, no path or port, no dots at the ends. `None` when
/// nothing is left.
#[must_use]
pub fn normalize_domain(domain: &str) -> Option<String> {
    let mut d = domain.trim().to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if let Some(rest) = d.strip_prefix(scheme) {
            d = rest.to_owned();
        }
    }
    let d = d.split(['/', '?', '#']).next().unwrap_or_default();
    let d = d.split(':').next().unwrap_or_default();
    let d = d.trim_start_matches("*.").trim_matches('.');
    let d = d.strip_prefix("www.").unwrap_or(d);
    (!d.is_empty()).then(|| d.to_owned())
}

fn normalize_all(domains: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for domain in domains.iter().filter_map(|d| normalize_domain(d)) {
        if !out.contains(&domain) {
            out.push(domain);
        }
    }
    out
}

/// Whether `domain` is `parent` or under it.
fn within(domain: &str, parent: &str) -> bool {
    domain == parent || domain.ends_with(&format!(".{parent}"))
}

/// The domains a search may use, from what the model asks and what the settings allow and block.
///
/// Allowed: the model's when the settings allow all, the settings' when the model names none, else those of the
/// model's within an allowed domain and those allowed within one of the model's (`docs.rust-lang.org` asked under
/// `rust-lang.org` allowed stays, and the other way round; the Go backend only kept exact matches). Blocked: both
/// lists; an allowed domain within a blocked one goes. A search whose allowed domains all go is refused rather than
/// run on the whole web.
///
/// # Errors
/// The reason, for the model, when no domain asked is allowed.
pub fn apply_domain_policy(
    asked_allowed: &[String],
    asked_blocked: &[String],
    prefs: &WebSearchPrefs,
) -> Result<(Vec<String>, Vec<String>), String> {
    let asked = normalize_all(asked_allowed);
    let policy = normalize_all(&prefs.allowed_domains);
    let mut blocked = normalize_all(&prefs.blocked_domains);
    for domain in normalize_all(asked_blocked) {
        if !blocked.contains(&domain) {
            blocked.push(domain);
        }
    }
    let mut allowed = if policy.is_empty() {
        asked.clone()
    } else if asked.is_empty() {
        policy.clone()
    } else {
        let mut both: Vec<String> = asked
            .iter()
            .filter(|a| policy.iter().any(|p| within(a, p)))
            .cloned()
            .collect();
        for p in &policy {
            if asked.iter().any(|a| within(p, a)) && !both.iter().any(|b| within(p, b)) {
                both.push(p.clone());
            }
        }
        if both.is_empty() {
            return Err(format!(
                "the domains asked ({}) are outside the domains allowed in the settings",
                asked.join(", ")
            ));
        }
        both
    };
    let had = !allowed.is_empty();
    allowed.retain(|a| !blocked.iter().any(|b| within(a, b)));
    if had && allowed.is_empty() {
        return Err("every domain this search may use is blocked in the settings".to_owned());
    }
    Ok((allowed, blocked))
}

/// What a provider runs with once the settings and the environment are read.
struct Resolved {
    key: Option<String>,
    url: Option<String>,
    user: Option<String>,
    from_env: bool,
}

/// The search providers and preferences of a host.
#[derive(Clone, Copy)]
pub struct WebSearchSettings<'a> {
    settings: &'a SettingsStore,
    secrets: &'a dyn Secrets,
    env: &'a EnvLookup,
    /// The host's table of resting engines (14.10j3): given to every keyless provider built, so a source that refused
    /// stays out across the turns of every conversation instead of being asked again at the next one.
    health: Option<&'a seshat_web_search::SearchHealth>,
}

impl std::fmt::Debug for WebSearchSettings<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSearchSettings").finish_non_exhaustive()
    }
}

impl<'a> WebSearchSettings<'a> {
    pub(crate) fn new(settings: &'a SettingsStore, secrets: &'a dyn Secrets, env: &'a EnvLookup) -> Self {
        Self {
            settings,
            secrets,
            env,
            health: None,
        }
    }

    /// Uses `health` for the engines that refuse or are slow, instead of a table of its own.
    #[must_use]
    pub(crate) fn with_health(mut self, health: &'a seshat_web_search::SearchHealth) -> Self {
        self.health = Some(health);
        self
    }

    /// The preferences (the defaults until they are saved).
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn prefs(&self) -> seshat_core_types::Result<WebSearchPrefs> {
        Ok(self.settings.get(PREFS)?.unwrap_or_default())
    }

    /// Saves the preferences, their domains cleaned (lower case, no scheme, no `www.`, once each).
    ///
    /// # Errors
    /// The settings cannot be written.
    pub fn set_prefs(&self, prefs: &WebSearchPrefs) -> seshat_core_types::Result<WebSearchPrefs> {
        let prefs = WebSearchPrefs {
            allowed_domains: normalize_all(&prefs.allowed_domains),
            blocked_domains: normalize_all(&prefs.blocked_domains),
            enabled: prefs.enabled,
            allow_env_fallback: prefs.allow_env_fallback,
            max_queries_per_day: prefs.max_queries_per_day,
            semantic_rerank: prefs.semantic_rerank,
        };
        self.settings.set(PREFS, &prefs)?;
        Ok(prefs)
    }

    /// Every provider the host knows, in the order a search tries them (the set-up ones in their order, then the others
    /// in the default order), with whether each can be used.
    ///
    /// # Errors
    /// The settings or the secrets cannot be read.
    pub fn list(&self) -> seshat_core_types::Result<Vec<SearchStatus>> {
        let prefs = self.prefs()?;
        let records = self.records()?;
        let mut out = Vec::new();
        for (config, configured) in Self::all(records) {
            let has_key = self.secrets.get(&secret_name(config.kind))?.is_some();
            let resolved = self.resolve(&config, configured, &prefs)?;
            let enabled = config.enabled || (!configured && resolved.from_env);
            let usable = prefs.enabled && enabled && complete(config.kind, &resolved);
            out.push(SearchStatus {
                config: SearchProviderConfig { enabled, ..config },
                configured,
                has_key,
                from_env: resolved.from_env,
                usable,
            });
        }
        Ok(out)
    }

    /// The status of one provider.
    ///
    /// # Errors
    /// The settings or the secrets cannot be read.
    pub fn status(&self, kind: SearchKind) -> seshat_core_types::Result<SearchStatus> {
        self.list()?
            .into_iter()
            .find(|status| status.config.kind == kind)
            .ok_or_else(|| invalid(format!("unknown search provider `{}`", kind.word())))
    }

    /// Adds a provider, or replaces the one of the same kind (its place in the order is kept).
    ///
    /// # Errors
    /// The URL is not `http(s)`, or the settings cannot be written.
    pub fn upsert(&self, config: SearchProviderConfig) -> seshat_core_types::Result<()> {
        let base_url = clean_url(config.base_url.as_deref())?;
        let auth_username = config
            .auth_username
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        let config = SearchProviderConfig {
            base_url,
            auth_username,
            ..config
        };
        let mut all = self.records()?;
        match all.iter_mut().find(|c| c.kind == config.kind) {
            Some(slot) => *slot = config,
            None => all.push(config),
        }
        self.settings.set(SEARCH, &all)
    }

    /// Changes one provider as a settings page asks: on or off, its key, address and user name. A provider not set up
    /// yet is set up (off unless `enabled` says on). Returns its new status.
    ///
    /// # Errors
    /// The URL is not `http(s)`, or the settings or the secrets cannot be written.
    pub fn update(&self, kind: SearchKind, update: SearchProviderUpdate) -> seshat_core_types::Result<SearchStatus> {
        let current = self.records()?.into_iter().find(|c| c.kind == kind);
        let mut config = current.unwrap_or(SearchProviderConfig {
            enabled: false,
            ..SearchProviderConfig::new(kind)
        });
        // A key that is saved is a key to use: with no word on the switch, saving one turns the provider on.
        let new_key = update.api_key.as_deref().is_some_and(|k| !k.trim().is_empty());
        if let Some(enabled) = update.enabled {
            config.enabled = enabled;
        } else if new_key {
            config.enabled = true;
        }
        if let Some(url) = update.base_url {
            config.base_url = Some(url).filter(|u| !u.trim().is_empty());
        }
        if let Some(user) = update.auth_username {
            config.auth_username = Some(user);
        }
        self.upsert(config)?;
        match update.api_key.as_deref().map(str::trim) {
            Some("") => {
                self.secrets.delete(&secret_name(kind))?;
            }
            Some(key) => self.secrets.set(&secret_name(kind), key)?,
            None => {}
        }
        self.status(kind)
    }

    /// Puts the providers in this order (kinds not named keep their relative order after the named ones).
    ///
    /// # Errors
    /// The settings cannot be read or written.
    pub fn reorder(&self, order: &[SearchKind]) -> seshat_core_types::Result<()> {
        let mut all = self.records()?;
        all.sort_by_key(|c| order.iter().position(|k| *k == c.kind).unwrap_or(usize::MAX));
        self.settings.set(SEARCH, &all)
    }

    /// Deletes a provider and its key; `false` when there was none.
    ///
    /// # Errors
    /// The settings or the secrets cannot be written.
    pub fn remove(&self, kind: SearchKind) -> seshat_core_types::Result<bool> {
        let mut all = self.records()?;
        let before = all.len();
        all.retain(|c| c.kind != kind);
        if all.len() == before {
            return Ok(false);
        }
        self.settings.set(SEARCH, &all)?;
        self.secrets.delete(&secret_name(kind))?;
        Ok(true)
    }

    /// Keeps the key of a provider.
    ///
    /// # Errors
    /// The provider is not set up, the key is empty, or the secrets cannot be written.
    pub fn set_key(&self, kind: SearchKind, key: &str) -> seshat_core_types::Result<()> {
        if !self.records()?.iter().any(|c| c.kind == kind) {
            return Err(invalid(format!("the `{}` provider is not set up", kind.word())));
        }
        let key = key.trim();
        if key.is_empty() {
            return Err(invalid("the key is empty"));
        }
        self.secrets.set(&secret_name(kind), key)
    }

    /// The providers a turn's `web_search` calls, in order: the usable ones. None when search is off.
    ///
    /// # Errors
    /// The settings or the secrets cannot be read.
    pub fn providers(&self) -> seshat_core_types::Result<Vec<Arc<dyn SearchProvider>>> {
        let prefs = self.prefs()?;
        if !prefs.enabled {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (config, configured) in Self::all(self.records()?) {
            let resolved = self.resolve(&config, configured, &prefs)?;
            let enabled = config.enabled || (!configured && resolved.from_env);
            if enabled && complete(config.kind, &resolved) {
                out.push(build(config.kind, resolved, self.health));
            }
        }
        Ok(out)
    }

    /// The provider `kind` as it would run with `typed` in place of what is saved (a test before saving), or why it
    /// cannot run.
    pub(crate) fn provider_with(
        &self,
        kind: SearchKind,
        typed: &SearchProviderUpdate,
    ) -> seshat_core_types::Result<Result<Arc<dyn SearchProvider>, String>> {
        let prefs = self.prefs()?;
        let records = self.records()?;
        let configured = records.iter().any(|c| c.kind == kind);
        let config = records
            .into_iter()
            .find(|c| c.kind == kind)
            .unwrap_or_else(|| SearchProviderConfig::new(kind));
        let mut resolved = self.resolve(&config, configured, &prefs)?;
        if let Some(key) = typed.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            resolved.key = Some(key.to_owned());
        }
        if let Some(url) = typed.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            resolved.url = clean_url(Some(url))?;
        }
        if let Some(user) = &typed.auth_username {
            resolved.user = Some(user.trim().to_owned()).filter(|u| !u.is_empty());
        }
        if kind.needs_url() && resolved.url.is_none() {
            resolved.url = kind.default_url().map(str::to_owned);
        }
        if !complete(kind, &resolved) {
            return Ok(Err(if kind.needs_url() {
                format!("{} needs its address", kind.label())
            } else {
                format!("{} needs its API key", kind.label())
            }));
        }
        Ok(Ok(build(kind, resolved, self.health)))
    }

    /// The set-up providers in their order, then the others in the default order; `true` for the set-up ones. A
    /// provider not set up is off, but for the keyless sources, on until turned off; they always come last, after any
    /// provider with a key, which they never replace.
    fn all(records: Vec<SearchProviderConfig>) -> Vec<(SearchProviderConfig, bool)> {
        let mut out: Vec<(SearchProviderConfig, bool)> = records.into_iter().map(|c| (c, true)).collect();
        for kind in SearchKind::ALL {
            if !out.iter().any(|(c, _)| c.kind == kind) {
                out.push((
                    SearchProviderConfig {
                        enabled: kind == SearchKind::Keyless,
                        ..SearchProviderConfig::new(kind)
                    },
                    false,
                ));
            }
        }
        out.sort_by_key(|(config, _)| config.kind == SearchKind::Keyless);
        out
    }

    /// The key, address and user name of a provider: the settings first, the environment for what they lack when the
    /// fallback is on. A provider not set up takes nothing from the settings but may run on the environment alone.
    fn resolve(
        &self,
        config: &SearchProviderConfig,
        configured: bool,
        prefs: &WebSearchPrefs,
    ) -> seshat_core_types::Result<Resolved> {
        let kind = config.kind;
        let saved_key = if configured {
            self.secrets.get(&secret_name(kind))?
        } else {
            None
        };
        let env = |name: &str| {
            prefs
                .allow_env_fallback
                .then(|| (self.env)(name))
                .flatten()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let mut from_env = false;
        let key = saved_key.or_else(|| {
            let found = kind.key_variable().and_then(env);
            from_env |= found.is_some() && kind.needs_key();
            found
        });
        let url = config.base_url.clone().or_else(|| {
            if !kind.needs_url() {
                return None;
            }
            let found = env("SEARXNG_BASE_URL").or_else(|| env("SEARXNG_URL"));
            from_env |= found.is_some();
            found.and_then(|u| clean_url(Some(&u)).ok().flatten())
        });
        let user = config.auth_username.clone().or_else(|| {
            (kind == SearchKind::Searxng)
                .then(|| env("SEARXNG_AUTH_USERNAME"))
                .flatten()
        });
        Ok(Resolved {
            key,
            url,
            user,
            from_env,
        })
    }

    /// Whether the person set `kind` up (it has a record, on or off).
    fn is_set_up(&self, kind: SearchKind) -> bool {
        self.records()
            .map_or(true, |records| records.iter().any(|c| c.kind == kind))
    }

    fn records(&self) -> seshat_core_types::Result<Vec<SearchProviderConfig>> {
        Ok(self.settings.get(SEARCH)?.unwrap_or_default())
    }
}

fn clean_url(url: Option<&str>) -> seshat_core_types::Result<Option<String>> {
    let url = url
        .map(|u| u.trim().trim_end_matches('/').to_owned())
        .filter(|u| !u.is_empty());
    if let Some(url) = &url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(invalid(format!("`{url}` is not an http(s) URL")));
    }
    Ok(url)
}

/// A key for the providers that need one, an address for `SearXNG`, nothing for the keyless sources.
fn complete(kind: SearchKind, resolved: &Resolved) -> bool {
    if kind == SearchKind::Keyless {
        return true;
    }
    if kind.needs_url() {
        resolved.url.is_some()
    } else {
        resolved.key.is_some()
    }
}

fn build(
    kind: SearchKind,
    resolved: Resolved,
    health: Option<&seshat_web_search::SearchHealth>,
) -> Arc<dyn SearchProvider> {
    let key = resolved.key.unwrap_or_default();
    let url = resolved.url;
    match kind {
        SearchKind::Brave => Arc::new(url.map_or_else(|| Brave::new(&key), |u| Brave::new(&key).with_url(u))),
        SearchKind::Exa => Arc::new(url.map_or_else(|| Exa::new(&key), |u| Exa::new(&key).with_url(u))),
        SearchKind::Jina => Arc::new(url.map_or_else(|| Jina::new(&key), |u| Jina::new(&key).with_url(u))),
        SearchKind::Langsearch => {
            Arc::new(url.map_or_else(|| LangSearch::new(&key), |u| LangSearch::new(&key).with_url(u)))
        }
        SearchKind::Tavily => Arc::new(url.map_or_else(|| Tavily::new(&key), |u| Tavily::new(&key).with_url(u))),
        SearchKind::Keyless => Arc::new(match health {
            Some(health) => KeylessSearch::new().with_health(health.clone()),
            None => KeylessSearch::new(),
        }),
        SearchKind::Searxng => {
            let searx = SearXng::new(url.unwrap_or_default());
            Arc::new(match resolved.user {
                Some(user) => searx.with_login(user, key),
                None => searx,
            })
        }
    }
}

pub(crate) fn secret_name(kind: SearchKind) -> String {
    format!("search:{}", kind.word())
}

/// The guard of a turn's `web_search`: the preferences read when the turn starts, the host's ledger for the quota and
/// the log.
pub(crate) struct HostSearchGuard {
    pub(crate) prefs: WebSearchPrefs,
    pub(crate) ledger: Arc<SearchLedger>,
}

impl SearchGuard for HostSearchGuard {
    fn narrow(&self, mut query: SearchQuery) -> Result<SearchQuery, String> {
        let (allowed, blocked) = apply_domain_policy(&query.allowed_domains, &query.blocked_domains, &self.prefs)?;
        query.allowed_domains = allowed;
        query.blocked_domains = blocked;
        Ok(query)
    }

    fn before_providers(&self) -> Result<(), String> {
        let limit = self.prefs.max_queries_per_day;
        if limit > 0 && self.ledger.used_today() >= limit {
            return Err(format!(
                "the daily limit of {limit} web searches set in the settings is reached; answer with what you know or \
                 ask the person"
            ));
        }
        Ok(())
    }

    fn record(&self, outcome: &SearchOutcome) {
        self.ledger.record(outcome);
    }
}

impl crate::Host {
    /// The last `limit` web searches of the model, the latest first.
    #[must_use]
    pub fn search_log(&self, limit: usize) -> Vec<crate::web::search_log::SearchLogEntry> {
        self.search_ledger.entries(limit)
    }

    /// The web searches that asked a provider today (UTC), what the daily limit counts.
    #[must_use]
    pub fn searches_today(&self) -> u32 {
        self.search_ledger.used_today()
    }

    /// Tries a provider with `typed` in place of what is saved (a key, an address, a user name typed in a page and not
    /// saved yet): one search, its time, and the error when it fails. Nothing is stored and the daily limit is not
    /// touched.
    ///
    /// # Errors
    /// The settings or the secrets cannot be read, or the typed address is not `http(s)`.
    pub async fn test_search_provider(
        &self,
        kind: SearchKind,
        typed: &SearchProviderUpdate,
    ) -> seshat_core_types::Result<SearchTest> {
        let provider = match self.web_search().provider_with(kind, typed)? {
            Ok(provider) => provider,
            Err(reason) => {
                return Ok(SearchTest {
                    ok: false,
                    latency_ms: 0,
                    error: reason,
                });
            }
        };
        let http = seshat_core_egress::EgressClient::new(self.egress(), std::time::Duration::from_secs(10))?;
        let query = test_query();
        let started = std::time::Instant::now();
        let answer = provider.search(&http, &query).await;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(match answer {
            Ok(_) => SearchTest {
                ok: true,
                latency_ms,
                error: String::new(),
            },
            Err(error) => SearchTest {
                ok: false,
                latency_ms,
                error: error.message().to_owned(),
            },
        })
    }

    /// Turns the looking for a local `SearXNG` on unless the person already chose either way: what a program that serves real people
    /// calls once at its start.
    ///
    /// # Errors
    /// The setting cannot be read or written.
    pub fn searxng_detection_by_default(&self) -> seshat_core_types::Result<()> {
        if self.settings.get::<bool>(SEARXNG_DETECTION)?.is_none() {
            self.settings.set(SEARXNG_DETECTION, &true)?;
        }
        Ok(())
    }

    /// Looks for a `SearXNG` at the address `scripts/searxng` serves on (`localhost:8888`), and when one answers a search, sets it up
    /// and turns it on, so that web search uses it with nothing to configure. Only when the person never set `SearXNG` up: a
    /// provider they turned off, changed or removed is never switched back on. `true` when it was set up now.
    pub async fn detect_searxng(&self) -> bool {
        // Off in the library (a test, or a host on a machine that runs a `SearXNG` of its own, must not find it): a program for real
        // people turns it on with `searxng_detection_by_default`.
        if !self
            .settings
            .get::<bool>(SEARXNG_DETECTION)
            .ok()
            .flatten()
            .unwrap_or(false)
        {
            return false;
        }
        let kind = SearchKind::Searxng;
        let Some(url) = kind.default_url() else {
            return false;
        };
        if self.web_search().is_set_up(kind) {
            return false;
        }
        // A closed port answers at once on the loopback: no search is tried unless something listens.
        let Some(host_port) = url.strip_prefix("http://") else {
            return false;
        };
        // By number: `localhost` may try `::1` first, where nothing listens, and wait for it.
        let connect = tokio::net::TcpStream::connect(host_port.trim_end_matches('/').replace("localhost", "127.0.0.1"));
        if !matches!(
            tokio::time::timeout(std::time::Duration::from_millis(400), connect).await,
            Ok(Ok(_))
        ) {
            return false;
        }
        let mut typed = SearchProviderUpdate::new();
        typed.base_url = Some(url.to_owned());
        match self.test_search_provider(kind, &typed).await {
            Ok(test) if test.ok => {}
            _ => return false,
        }
        let mut set = SearchProviderUpdate::new();
        set.enabled = Some(true);
        set.base_url = Some(url.to_owned());
        if self.web_search().update(kind, set).is_err() {
            return false;
        }
        self.clear_search_cache();
        true
    }

    /// Forgets the results of recent searches and the engines' rest (after a change of providers, so the next search
    /// asks the new ones instead of being held to what the old ones did).
    pub fn clear_search_cache(&self) {
        self.search_cache.clear();
        self.search_health.clear();
    }

    /// The guard of a turn's `web_search`, with the preferences as they are now.
    pub(crate) fn search_guard(&self) -> seshat_core_types::Result<Arc<dyn SearchGuard>> {
        Ok(Arc::new(HostSearchGuard {
            prefs: self.web_search().prefs()?,
            ledger: Arc::clone(&self.search_ledger),
        }))
    }
}

/// The search a provider test runs: one result is enough to know it answers.
fn test_query() -> SearchQuery {
    let mut query = SearchQuery::new("test");
    query.max_results = 1;
    query
}
