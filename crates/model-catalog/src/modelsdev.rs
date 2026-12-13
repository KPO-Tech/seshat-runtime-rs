//! Reading the public models.dev catalogue (`https://models.dev/api.json`).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::catalog::Catalog;
use crate::error::{Error, Result};
use crate::model::{Cost, Interleaved, Model, Status};
use crate::provider::{Protocol, Provider};

/// The fewest providers a fetched catalogue may hold. Below it the body is an error page or a truncated file.
pub const MIN_PROVIDERS: usize = 100;

/// The full models.dev format, of which only what Seshat reads is declared.
#[derive(Deserialize)]
struct FullProvider {
    #[serde(default)]
    name: String,
    #[serde(default)]
    npm: String,
    #[serde(default)]
    api: String,
    #[serde(default)]
    env: Vec<String>,
    #[serde(default)]
    models: BTreeMap<String, FullModel>,
}

#[derive(Deserialize, Default)]
struct Limit {
    #[serde(default)]
    context: Option<u32>,
    #[serde(default)]
    input: Option<u32>,
    #[serde(default)]
    output: Option<u32>,
}

#[derive(Deserialize, Default)]
struct Modalities {
    #[serde(default)]
    input: Vec<String>,
    #[serde(default)]
    output: Vec<String>,
}

#[derive(Deserialize, Default)]
struct FullCost {
    #[serde(default)]
    input: f64,
    #[serde(default)]
    output: f64,
    #[serde(default)]
    cache_read: f64,
    #[serde(default)]
    cache_write: f64,
    #[serde(default)]
    reasoning: f64,
    #[serde(default)]
    input_audio: f64,
    #[serde(default)]
    output_audio: f64,
}

// Mirrors the models.dev format, which has one boolean per capability.
#[allow(clippy::struct_excessive_bools)]
#[derive(Deserialize, Default)]
struct FullModel {
    #[serde(default)]
    name: String,
    /// Marks a specialised model (`decision`: a classifier that answers typed questions, not a chat model).
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    reasoning: bool,
    #[serde(default)]
    tool_call: bool,
    #[serde(default)]
    attachment: bool,
    #[serde(default)]
    structured_output: bool,
    /// Absent means the catalogue does not say.
    #[serde(default)]
    temperature: Option<bool>,
    /// `true`, `false`, or an object `{"field": "reasoning_content"}`.
    #[serde(default)]
    interleaved: Value,
    #[serde(default)]
    open_weights: bool,
    #[serde(default)]
    family: String,
    #[serde(default)]
    knowledge: String,
    #[serde(default)]
    last_updated: String,
    #[serde(default)]
    limit: Limit,
    #[serde(default)]
    modalities: Modalities,
    #[serde(default)]
    cost: Option<FullCost>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    release_date: String,
}

impl Catalog {
    /// Reads a catalogue in the models.dev format. Every provider of the result is unverified: it came from outside this
    /// crate. Models that do not produce text or cannot call tools are left out, as an agent cannot use them, and so
    /// are specialised models (`type` set).
    ///
    /// # Errors
    ///
    /// [`Error::Parse`] if the JSON is not a catalogue, [`Error::TooSmall`] if it has fewer than [`MIN_PROVIDERS`]
    /// providers.
    pub fn from_models_dev(raw: &[u8], source: &str) -> Result<Self> {
        let full: BTreeMap<String, FullProvider> = serde_json::from_slice(raw).map_err(Error::Parse)?;
        if full.len() < MIN_PROVIDERS {
            return Err(Error::TooSmall(full.len()));
        }
        let mut catalog = Self::new(source);
        for (id, full_provider) in full {
            let mut provider = Provider::new(id, full_provider.name);
            provider.base_url = Some(full_provider.api.trim().to_owned()).filter(|url| !url.is_empty());
            provider.env = full_provider.env;
            provider.protocol = Some(full_provider.npm)
                .filter(|p| !p.is_empty())
                .map(|p| Protocol::from_package(&p));
            provider.verified = false;
            for (model_id, full_model) in full_provider.models {
                if !full_model.kind.is_empty() || !full_model.tool_call || !produces_text(&full_model.modalities.output)
                {
                    continue;
                }
                provider.models.insert(model_id.clone(), model_of(model_id, full_model));
            }
            if !provider.models.is_empty() {
                catalog.insert(provider);
            }
        }
        Ok(catalog)
    }
}

fn model_of(id: String, full: FullModel) -> Model {
    let mut model = Model::new(id, full.name);
    model.context_window = full.limit.context.unwrap_or(0);
    model.max_input = full.limit.input.filter(|&limit| limit > 0);
    model.max_output = full.limit.output.filter(|&limit| limit > 0);
    model.input_modalities = full.modalities.input.into_iter().filter(|m| m != "text").collect();
    model.reasoning = full.reasoning;
    model.attachment = full.attachment;
    model.structured_output = full.structured_output;
    model.no_temperature = full.temperature == Some(false);
    model.interleaved = interleaved(&full.interleaved);
    model.open_weights = full.open_weights;
    model.family = Some(full.family).filter(|f| !f.is_empty());
    model.knowledge = Some(full.knowledge).filter(|k| !k.is_empty());
    model.last_updated = Some(full.last_updated).filter(|d| !d.is_empty());
    model.status = Status::parse(&full.status);
    model.release_date = full.release_date;
    if let Some(cost) = full.cost {
        model.cost = Cost {
            input: cost.input,
            output: cost.output,
            cache_read: cost.cache_read,
            cache_write: cost.cache_write,
            reasoning: cost.reasoning,
            input_audio: cost.input_audio,
            output_audio: cost.output_audio,
        };
    }
    model
}

/// Reads the `interleaved` value: `true` without a field, the field's name for an object, nothing otherwise.
fn interleaved(value: &Value) -> Option<Interleaved> {
    match value {
        Value::Bool(true) => Some(Interleaved::Yes),
        Value::Object(object) => object
            .get("field")
            .and_then(Value::as_str)
            .filter(|field| !field.is_empty())
            .map(|field| Interleaved::Field(field.to_owned())),
        _ => None,
    }
}

fn produces_text(outputs: &[String]) -> bool {
    outputs.is_empty() || outputs.iter().any(|o| o == "text")
}
