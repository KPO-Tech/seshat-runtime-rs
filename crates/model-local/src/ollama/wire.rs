//! The JSON Ollama sends, as far as we read it. Private: the crate exposes [`crate::LocalModel`].

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
pub(super) struct Version {
    pub(super) version: Option<String>,
}

/// The answer of `/api/tags` or `/api/ps`.
#[derive(Deserialize)]
pub(super) struct Listing {
    #[serde(default)]
    pub(super) models: Vec<Entry>,
}

/// One model of a listing (`/api/ps` adds `size_vram` and `context_length`).
#[derive(Deserialize)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) size: Option<u64>,
    pub(super) size_vram: Option<u64>,
    pub(super) context_length: Option<u64>,
    #[serde(default)]
    pub(super) details: Details,
}

#[derive(Default, Deserialize)]
pub(super) struct Details {
    pub(super) family: Option<String>,
    #[serde(default)]
    pub(super) families: Vec<String>,
    pub(super) parameter_size: Option<String>,
    pub(super) quantization_level: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Show {
    #[serde(default)]
    pub(super) details: Details,
    #[serde(default)]
    pub(super) model_info: HashMap<String, Value>,
    pub(super) capabilities: Option<Vec<String>>,
    pub(super) projector_info: Option<Value>,
}
