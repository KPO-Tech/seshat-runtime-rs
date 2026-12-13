//! The providers a person has set up, the model chosen, and the key of each.
//!
//! Records live in the settings (`providers`, `default_model`); keys live in [`Secrets`], under `provider:<id>`.

use serde::{Deserialize, Serialize};
use seshat_model_catalog::{Catalog, ModelPolicy, Protocol};

use crate::store::secrets::Secrets;
use crate::store::settings::SettingsStore;
use crate::util::{invalid, safe_component};

const PROVIDERS: &str = "providers";
const DEFAULT_MODEL: &str = "default_model";

/// How a provider is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProviderKind {
    /// An OpenAI-compatible endpoint (chat completions), hosted or local.
    OpenAi,
    /// The Anthropic messages API.
    Anthropic,
    /// The Gemini API (Google AI Studio key), through its native generate-content calls.
    Gemini,
    /// A local Ollama server.
    Ollama,
    /// A `ChatGPT` account, signed in by device code (no API key).
    #[serde(rename = "chatgpt")]
    ChatGpt,
}

/// One provider as stored. Never holds a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ProviderConfig {
    /// Its id (letters, digits, `-` and `_`).
    pub id: String,
    /// A name to show.
    pub name: String,
    /// How it is called.
    pub kind: ProviderKind,
    /// The catalogue provider it was made from, for its models and key variables.
    #[serde(default)]
    pub catalog_id: Option<String>,
    /// Where it is called.
    pub base_url: String,
    /// The name of an environment variable that holds the key.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Whether it is offered in the model picker.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl ProviderConfig {
    /// A provider record, enabled, with no catalogue link and no key variable (set the fields after).
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: ProviderKind,
        base_url: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            catalog_id: None,
            base_url: base_url.into(),
            api_key_env: None,
            enabled: true,
        }
    }

    /// The `ChatGPT` account as a provider: no key, called through its sign-in. The models listed are the catalogue's
    /// `openai` ones (an account may offer fewer; `ChatGPT` has no model list to ask).
    #[must_use]
    pub fn chatgpt() -> Self {
        let mut config = Self::new(
            "chatgpt",
            "ChatGPT",
            ProviderKind::ChatGpt,
            seshat_model_api::codex::CODEX_BASE_URL,
        );
        config.catalog_id = Some("openai".to_owned());
        config
    }

    /// Whether `base_url` is on this machine, where a key is not needed.
    #[must_use]
    pub fn is_local(&self) -> bool {
        let rest = self.base_url.split("://").nth(1).unwrap_or(&self.base_url);
        let host = rest.split(['/', '?']).next().unwrap_or(rest);
        let host = host.rsplit('@').next().unwrap_or(host);
        ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|local| host == *local || host.strip_prefix(local).is_some_and(|port| port.starts_with(':')))
    }
}

/// The provider and model a new conversation uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Selection {
    /// A provider id.
    pub provider: String,
    /// A model id of that provider.
    pub model: String,
}

impl Selection {
    /// The model `model` of provider `provider`.
    #[must_use]
    pub fn new(provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
        }
    }
}

/// The providers of a host, over its settings and its secrets.
#[derive(Clone, Copy)]
pub struct Providers<'a> {
    settings: &'a SettingsStore,
    secrets: &'a dyn Secrets,
}

impl std::fmt::Debug for Providers<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Providers").finish_non_exhaustive()
    }
}

impl<'a> Providers<'a> {
    /// Providers kept in `settings`, with their keys in `secrets`.
    #[must_use]
    pub fn new(settings: &'a SettingsStore, secrets: &'a dyn Secrets) -> Self {
        Self { settings, secrets }
    }

    /// Every provider, in the order they were added.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn list(&self) -> seshat_core_types::Result<Vec<ProviderConfig>> {
        Ok(self.settings.get(PROVIDERS)?.unwrap_or_default())
    }

    /// The provider `id`.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn get(&self, id: &str) -> seshat_core_types::Result<Option<ProviderConfig>> {
        Ok(self.list()?.into_iter().find(|p| p.id == id))
    }

    /// Adds a provider, or replaces the one with the same id (its place in the list and its key are kept).
    ///
    /// Giving a `base_url` yourself is the confirmation that a key may be sent there.
    ///
    /// # Errors
    /// The id is not a plain id, the name is empty, the URL is not `http(s)`, or the settings cannot be written.
    pub fn upsert(&self, config: ProviderConfig) -> seshat_core_types::Result<ProviderConfig> {
        safe_component(&config.id)?;
        let name = config.name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid("a provider needs a name"));
        }
        let url = config.base_url.trim().trim_end_matches('/').to_owned();
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() < 9 {
            return Err(invalid(format!("`{}` is not an http(s) URL", config.base_url)));
        }
        let config = ProviderConfig {
            name,
            base_url: url,
            api_key_env: config
                .api_key_env
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
            ..config
        };
        let mut all = self.list()?;
        match all.iter_mut().find(|p| p.id == config.id) {
            Some(slot) => *slot = config.clone(),
            None => all.push(config.clone()),
        }
        self.settings.set(PROVIDERS, &all)?;
        Ok(config)
    }

    /// Adds the catalogue provider `catalog_id`, with the URL and the key variable the catalogue gives.
    ///
    /// # Errors
    /// The catalogue does not know it, does not vouch for it (`verified` is false: add it with [`upsert`](Self::upsert)
    /// and an explicit URL), the protocol is not one the host calls, it has no URL, or the settings cannot be written.
    pub fn add_from_catalog(&self, catalog: &Catalog, catalog_id: &str) -> seshat_core_types::Result<ProviderConfig> {
        self.upsert(Self::config_from_catalog(catalog, catalog_id)?)
    }

    /// The record for catalogue provider `catalog_id`, with the URL and the key variable the catalogue gives; nothing is
    /// stored.
    ///
    /// # Errors
    /// The catalogue does not know it, does not vouch for it (`verified` is false), or the protocol is not one the host
    /// calls.
    pub fn config_from_catalog(catalog: &Catalog, catalog_id: &str) -> seshat_core_types::Result<ProviderConfig> {
        let provider = catalog
            .provider(catalog_id)
            .ok_or_else(|| invalid(format!("the catalogue has no provider `{catalog_id}`")))?;
        if !provider.verified {
            return Err(invalid(format!(
                "`{catalog_id}` comes from a catalogue fetched at run time, not from the one shipped: add it with its URL to confirm where the key may be sent"
            )));
        }
        let (kind, fallback_url) = match &provider.protocol {
            Some(Protocol::OpenAiCompatible) => (ProviderKind::OpenAi, "https://api.openai.com/v1"),
            Some(Protocol::Other(package)) if package.contains("anthropic") => {
                (ProviderKind::Anthropic, "https://api.anthropic.com")
            }
            Some(Protocol::Other(package)) if package == "@ai-sdk/google" => {
                (ProviderKind::Gemini, "https://generativelanguage.googleapis.com/v1beta")
            }
            _ if catalog_id == "openai" => (ProviderKind::OpenAi, "https://api.openai.com/v1"),
            _ => {
                return Err(invalid(format!(
                    "`{catalog_id}` speaks a protocol the host does not call yet"
                )));
            }
        };
        let base_url = provider.base_url.clone().unwrap_or_else(|| fallback_url.to_owned());
        let mut config = ProviderConfig::new(catalog_id, provider.name.clone(), kind, base_url);
        config.catalog_id = Some(catalog_id.to_owned());
        config.api_key_env = provider.env.first().cloned();
        Ok(config)
    }

    /// Deletes a provider and its key; `false` when there was none. A default model that named it is cleared.
    ///
    /// # Errors
    /// The settings or the secrets cannot be written.
    pub fn remove(&self, id: &str) -> seshat_core_types::Result<bool> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|p| p.id != id);
        if all.len() == before {
            return Ok(false);
        }
        self.settings.set(PROVIDERS, &all)?;
        self.secrets.delete(&secret_name(id))?;
        if self.selection()?.is_some_and(|s| s.provider == id) {
            self.settings.remove(DEFAULT_MODEL)?;
        }
        Ok(true)
    }

    /// Keeps the API key of provider `id`.
    ///
    /// # Errors
    /// There is no such provider, the key is empty, or the secrets cannot be written.
    pub fn set_key(&self, id: &str, key: &str) -> seshat_core_types::Result<()> {
        if self.get(id)?.is_none() {
            return Err(invalid(format!("there is no provider `{id}`")));
        }
        let key = key.trim();
        if key.is_empty() {
            return Err(invalid("the key is empty"));
        }
        self.secrets.set(&secret_name(id), key)
    }

    /// Forgets the stored key of provider `id`; `false` when there was none.
    ///
    /// # Errors
    /// The secrets cannot be written.
    pub fn clear_key(&self, id: &str) -> seshat_core_types::Result<bool> {
        self.secrets.delete(&secret_name(id))
    }

    /// Whether a key is stored for provider `id` (the key itself is never handed out by a listing).
    ///
    /// # Errors
    /// The secrets cannot be read.
    pub fn has_stored_key(&self, id: &str) -> seshat_core_types::Result<bool> {
        Ok(self.secrets.get(&secret_name(id))?.is_some())
    }

    /// The key to call `config` with: the stored one, then the variable named in the record, then the variables the
    /// catalogue lists for its provider. `env` looks a variable up (use `|n| std::env::var(n).ok()`).
    ///
    /// # Errors
    /// The secrets cannot be read.
    pub fn api_key(
        &self,
        config: &ProviderConfig,
        catalog: Option<&Catalog>,
        env: impl Fn(&str) -> Option<String>,
    ) -> seshat_core_types::Result<Option<String>> {
        if let Some(stored) = self.secrets.get(&secret_name(&config.id))? {
            return Ok(Some(stored));
        }
        let listed = config
            .catalog_id
            .as_deref()
            .and_then(|id| catalog?.provider(id))
            .map(|p| p.env.as_slice())
            .unwrap_or_default();
        Ok(config
            .api_key_env
            .iter()
            .chain(listed)
            .filter_map(|name| env(name))
            .map(|value| value.trim().to_owned())
            .find(|value| !value.is_empty()))
    }

    /// The model new conversations use, if one was chosen.
    ///
    /// # Errors
    /// The settings cannot be read.
    pub fn selection(&self) -> seshat_core_types::Result<Option<Selection>> {
        self.settings.get(DEFAULT_MODEL)
    }

    /// Chooses the model new conversations use.
    ///
    /// # Errors
    /// There is no such provider, the model id is empty, or the settings cannot be written.
    pub fn select(&self, selection: &Selection) -> seshat_core_types::Result<()> {
        if self.get(&selection.provider)?.is_none() {
            return Err(invalid(format!("there is no provider `{}`", selection.provider)));
        }
        if selection.model.trim().is_empty() {
            return Err(invalid("the model id is empty"));
        }
        self.settings.set(DEFAULT_MODEL, selection)
    }

    /// The chosen model, or else the catalogue's default for the first enabled provider that has a key.
    ///
    /// # Errors
    /// The settings or the secrets cannot be read.
    pub fn selection_or_suggestion(
        &self,
        catalog: &Catalog,
        policy: &ModelPolicy,
        env: impl Fn(&str) -> Option<String>,
    ) -> seshat_core_types::Result<Option<Selection>> {
        if let Some(chosen) = self.selection()? {
            return Ok(Some(chosen));
        }
        for config in self.list()?.into_iter().filter(|p| p.enabled) {
            if config.kind == ProviderKind::ChatGpt {
                // Whether the account is signed in is an async question: a suggestion never picks it.
                continue;
            }
            if config.kind != ProviderKind::Ollama
                && !config.is_local()
                && self.api_key(&config, Some(catalog), &env)?.is_none()
            {
                continue;
            }
            let model = config
                .catalog_id
                .as_deref()
                .and_then(|id| catalog.default_model(id, policy));
            if let Some(model) = model {
                return Ok(Some(Selection::new(config.id, model.id.clone())));
            }
        }
        Ok(None)
    }
}

pub(crate) fn secret_name(id: &str) -> String {
    format!("provider:{id}")
}
