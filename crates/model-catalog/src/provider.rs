//! One provider of the catalogue.

use std::collections::BTreeMap;

use crate::model::Model;

/// The package name the catalogue gives to providers that speak the `OpenAI` chat completions protocol.
const OPENAI_COMPATIBLE: &str = "@ai-sdk/openai-compatible";

/// The protocol a provider speaks, as the catalogue names it (the SDK package it uses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// The `OpenAI` chat completions protocol, which the generic client calls.
    OpenAiCompatible,
    /// Another protocol, by the catalogue's package name (`@ai-sdk/anthropic`, ...).
    Other(String),
}

impl Protocol {
    /// Reads the catalogue's package name.
    #[must_use]
    pub fn from_package(package: &str) -> Self {
        if package == OPENAI_COMPATIBLE {
            Self::OpenAiCompatible
        } else {
            Self::Other(package.to_owned())
        }
    }

    /// The catalogue's package name.
    #[must_use]
    pub fn package(&self) -> &str {
        match self {
            Self::OpenAiCompatible => OPENAI_COMPATIBLE,
            Self::Other(package) => package,
        }
    }
}

/// One provider: where it is called, which variable holds its key, and its models.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Provider {
    /// Its id in the catalogue (`anthropic`, `openai`, `groq`).
    pub id: String,
    /// A name to show.
    pub name: String,
    /// The API base URL; `None` for providers with no fixed one (Anthropic, `OpenAI`, Gemini, AWS...).
    pub base_url: Option<String>,
    /// The environment variables that may hold the API key, the first one first.
    pub env: Vec<String>,
    /// The protocol it speaks.
    pub protocol: Option<Protocol>,
    /// Its models by id.
    pub models: BTreeMap<String, Model>,
    /// `false` for a provider that is not in the embedded snapshot: its URL came from a catalogue fetched at run time
    /// and must be shown to the person and confirmed before an API key is sent to it.
    pub verified: bool,
}

impl Provider {
    /// A verified provider with a name and no models.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            base_url: None,
            env: Vec::new(),
            protocol: None,
            models: BTreeMap::new(),
            verified: true,
        }
    }

    /// Whether the generic OpenAI-compatible client can call it: it speaks that protocol and has a base URL.
    #[must_use]
    pub fn is_openai_compatible(&self) -> bool {
        self.protocol == Some(Protocol::OpenAiCompatible)
            && self.base_url.as_deref().is_some_and(|url| !url.trim().is_empty())
    }

    /// The models, retired ones last, then newest first, then by id.
    #[must_use]
    pub fn sorted_models(&self) -> Vec<&Model> {
        let mut models: Vec<&Model> = self.models.values().collect();
        models.sort_by(|a, b| {
            a.is_deprecated()
                .cmp(&b.is_deprecated())
                .then_with(|| b.release_date.cmp(&a.release_date))
                .then_with(|| a.id.cmp(&b.id))
        });
        models
    }
}
