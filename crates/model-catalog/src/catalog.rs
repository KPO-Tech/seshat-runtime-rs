//! A set of providers, and the rule for putting a fetched catalogue over a trusted one.

use std::collections::BTreeMap;

use crate::Model;
use crate::policy::{self, ModelPolicy};
use crate::provider::Provider;

/// A set of providers and their models.
///
/// The catalogue is data about models, not an authority over where a key is sent: the base URL, the key variables and the
/// protocol of a provider come from the snapshot embedded in this crate (reviewed when it was built). A catalogue fetched
/// later can update models and add providers, but a provider it adds is not [`verified`](Provider::verified). See
/// [`Catalog::merge`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub(crate) providers: BTreeMap<String, Provider>,
    pub(crate) source: String,
}

impl Catalog {
    /// An empty catalogue, said to come from `source` (`embedded`, `cache`, or the URL it was fetched from).
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            providers: BTreeMap::new(),
            source: source.into(),
        }
    }

    /// Where the data came from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Adds a provider, replacing one with the same id.
    pub fn insert(&mut self, provider: Provider) {
        self.providers.insert(provider.id.clone(), provider);
    }

    /// The provider with that id.
    #[must_use]
    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.get(id)
    }

    /// A model of a provider.
    #[must_use]
    pub fn model(&self, provider: &str, model: &str) -> Option<&Model> {
        self.provider(provider)?.models.get(model)
    }

    /// Every provider, by id.
    pub fn providers(&self) -> impl Iterator<Item = &Provider> {
        self.providers.values()
    }

    /// The providers the generic OpenAI-compatible client can call, by name.
    #[must_use]
    pub fn openai_compatible_providers(&self) -> Vec<&Provider> {
        let mut found: Vec<&Provider> = self.providers.values().filter(|p| p.is_openai_compatible()).collect();
        found.sort_by_key(|p| p.name.to_lowercase());
        found
    }

    /// The context window of a model, when the catalogue knows the model and gives a window.
    #[must_use]
    pub fn context_window(&self, provider: &str, model: &str) -> Option<u32> {
        self.model(provider, model)
            .map(|m| m.context_window)
            .filter(|&window| window > 0)
    }

    /// The most tokens a model may answer with, when the catalogue knows a real limit (see [`Model::output_limit`]).
    #[must_use]
    pub fn output_limit(&self, provider: &str, model: &str) -> Option<u32> {
        self.model(provider, model).and_then(Model::output_limit)
    }

    /// The default (large) model of a provider under `policy`.
    #[must_use]
    pub fn default_model(&self, provider: &str, policy: &ModelPolicy) -> Option<&Model> {
        policy::default_model(self.provider(provider)?, policy)
    }

    /// The small model of a provider under `policy`, for titles and summaries; `None` when nothing settles it.
    #[must_use]
    pub fn small_model(&self, provider: &str, policy: &ModelPolicy) -> Option<&Model> {
        policy::small_model(self.provider(provider)?, policy)
    }

    /// Puts a catalogue fetched at run time over the trusted one (the embedded snapshot) and returns the result:
    ///
    /// - A provider in `trusted` keeps its base URL, key variables and protocol from `trusted`. The fetched catalogue may
    ///   only update its name and its models; one that moves a provider to another URL changes nothing here.
    /// - A provider only in `fetched` is added with `verified` false.
    /// - A model only in `trusted` is kept (a provider that drops a model from its list does not make a conversation that
    ///   uses it fail); a model in both takes the fetched data.
    #[must_use]
    pub fn merge(trusted: &Self, fetched: &Self) -> Self {
        let mut out = Self {
            providers: BTreeMap::new(),
            source: fetched.source.clone(),
        };
        for (id, trusted_provider) in &trusted.providers {
            let mut merged = trusted_provider.clone();
            if let Some(fetched_provider) = fetched.providers.get(id) {
                if !fetched_provider.name.is_empty() {
                    merged.name.clone_from(&fetched_provider.name);
                }
                for (model_id, model) in &fetched_provider.models {
                    merged.models.insert(model_id.clone(), model.clone());
                }
            }
            out.providers.insert(id.clone(), merged);
        }
        for (id, provider) in &fetched.providers {
            if !trusted.providers.contains_key(id) {
                let mut added = provider.clone();
                added.verified = false;
                out.providers.insert(id.clone(), added);
            }
        }
        out
    }

    /// The same catalogue with every provider marked unverified: what reading from outside the crate gives.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn unverified(mut self) -> Self {
        for provider in self.providers.values_mut() {
            provider.verified = false;
        }
        self
    }
}
