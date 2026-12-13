//! Which model a provider uses when nobody has chosen one.
//!
//! The choice is by **family** of the catalogue (`claude-sonnet`, `gpt`), never by model id, so a new version of a family is
//! picked up by the next catalogue with no change here. The application, not the library, owns its choices: a host passes a
//! [`ModelPolicy`] with what it wants first, and the runtime's own table (below) comes after it, so a host only writes what
//! it changes, and an entry of the host that names a model or family the catalogue no longer has falls through to ours.

use std::collections::BTreeMap;

use crate::model::{Model, Status};
use crate::provider::Provider;

/// The runtime's own choice by provider id: families (or exact ids) for the large model, then for the small one.
const RUNTIME: &[(&str, &[&str], &[&str])] = &[
    ("anthropic", &["claude-sonnet"], &["claude-haiku"]),
    ("openai", &["gpt-sol", "gpt"], &["gpt-luna", "gpt-mini"]),
    (
        "google",
        &["gemini", "gemini-pro"],
        &["gemini-flash-lite", "gemini-flash"],
    ),
    ("mistral", &["mistral-large"], &["mistral-small"]),
    ("openrouter", &["claude-sonnet"], &["claude-haiku"]),
    ("opencode", &["claude-sonnet"], &["claude-haiku"]),
    ("deepseek", &["deepseek-flash"], &["deepseek-flash"]),
    ("zai", &["glm"], &["glm-flash"]),
    ("moonshotai", &["kimi-k3", "kimi-k2"], &["kimi-k2"]),
];

/// What a provider uses when nobody has chosen: the large model, and the small one (for titles and summaries). Each
/// entry is a family of the catalogue or an exact model id. Entries are tried in order and the first that the provider
/// has wins; for a family, the newest stable model is taken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelDefaults {
    /// For the large model.
    pub large: Vec<String>,
    /// For the small model.
    pub small: Vec<String>,
}

impl ModelDefaults {
    /// Entries for the large and the small model.
    #[must_use]
    pub fn new<L, S>(large: L, small: S) -> Self
    where
        L: IntoIterator,
        L::Item: Into<String>,
        S: IntoIterator,
        S::Item: Into<String>,
    {
        Self {
            large: large.into_iter().map(Into::into).collect(),
            small: small.into_iter().map(Into::into).collect(),
        }
    }
}

/// A set of [`ModelDefaults`] by provider id, as a host writes them. It is a plain value passed to the functions: the
/// crate keeps no state of it, so two hosts (or two clients) in one process can use different policies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelPolicy {
    by_provider: BTreeMap<String, ModelDefaults>,
}

impl ModelPolicy {
    /// An empty policy: the runtime's own table alone applies.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The runtime's own table as a policy, for a host to read, complete or change before passing it back.
    #[must_use]
    pub fn runtime() -> Self {
        let mut policy = Self::new();
        for (provider, large, small) in RUNTIME {
            policy.by_provider.insert(
                (*provider).to_owned(),
                ModelDefaults::new(large.iter().copied(), small.iter().copied()),
            );
        }
        policy
    }

    /// Sets what a provider uses, replacing the host's earlier entry for it (the runtime's table still comes after).
    #[must_use]
    pub fn prefer(mut self, provider: impl Into<String>, defaults: ModelDefaults) -> Self {
        self.by_provider.insert(provider.into(), defaults);
        self
    }

    /// The host's entry for a provider.
    #[must_use]
    pub fn get(&self, provider: &str) -> Option<&ModelDefaults> {
        self.by_provider.get(provider)
    }

    /// What applies to a provider: the host's entries first, the runtime's after them.
    fn effective(&self, provider: &str) -> ModelDefaults {
        let mut large = Vec::new();
        let mut small = Vec::new();
        if let Some(host) = self.by_provider.get(provider) {
            large.extend(host.large.iter().cloned());
            small.extend(host.small.iter().cloned());
        }
        if let Some((_, runtime_large, runtime_small)) = RUNTIME.iter().find(|(id, _, _)| *id == provider) {
            large.extend(runtime_large.iter().map(|&entry| entry.to_owned()));
            small.extend(runtime_small.iter().map(|&entry| entry.to_owned()));
        }
        ModelDefaults { large, small }
    }
}

/// The models a default may be chosen among: not retired, with a known window, newest first.
fn eligible(provider: &Provider) -> Vec<&Model> {
    provider
        .sorted_models()
        .into_iter()
        .filter(|model| !model.is_deprecated() && model.context_window > 0)
        .collect()
}

/// The first model the entries settle: an exact id first, then the newest stable model of a family.
fn find<'a>(entries: &[String], models: &[&'a Model]) -> Option<&'a Model> {
    for entry in entries {
        if let Some(model) = models.iter().find(|m| &m.id == entry) {
            return Some(model);
        }
        if let Some(model) = models
            .iter()
            .find(|m| m.status == Status::Stable && m.family.as_deref() == Some(entry.as_str()))
        {
            return Some(model);
        }
    }
    None
}

/// The large model: what the entries settle, else the newest stable model.
pub(crate) fn default_model<'a>(provider: &'a Provider, policy: &ModelPolicy) -> Option<&'a Model> {
    let models = eligible(provider);
    find(&policy.effective(&provider.id).large, &models)
        .or_else(|| models.iter().find(|m| m.status == Status::Stable).copied())
}

/// The small model: what the entries settle, else the cheapest priced stable model other than the large one.
pub(crate) fn small_model<'a>(provider: &'a Provider, policy: &ModelPolicy) -> Option<&'a Model> {
    let models = eligible(provider);
    if let Some(model) = find(&policy.effective(&provider.id).small, &models) {
        return Some(model);
    }
    let large = default_model(provider, policy).map(|m| m.id.as_str());
    models
        .iter()
        .filter(|m| m.status == Status::Stable && m.cost.input + m.cost.output > 0.0 && Some(m.id.as_str()) != large)
        .min_by(|a, b| {
            (a.cost.input + a.cost.output)
                .total_cmp(&(b.cost.input + b.cost.output))
                .then_with(|| a.id.cmp(&b.id))
        })
        .copied()
}
