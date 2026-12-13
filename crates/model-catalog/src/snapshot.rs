//! The compact gzip form of a catalogue: the snapshot embedded in this crate, and what the cache keeps.
//!
//! It is the form the Go runtime's `internal/catalog` writes (version 3, read as versions 1 to 3), so the snapshot is
//! shared between the two. Keys are short on purpose: the file holds about 8 000 models.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::OnceLock;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::catalog::Catalog;
use crate::error::{Error, Result};
use crate::model::{Cost, Interleaved, Model, Status};
use crate::overrides;
use crate::provider::{Protocol, Provider};

/// The most that is read from a catalogue file once decompressed.
pub(crate) const MAX_CATALOG_BYTES: u64 = 64 << 20;

/// The snapshot built into this crate (models.dev, see `docs/provenance.md`).
const SNAPSHOT: &[u8] = include_bytes!("../data/snapshot.json.gz");

/// The version of the compact form this crate writes.
const VERSION: u32 = 3;

#[derive(Serialize, Deserialize)]
struct Doc {
    #[serde(rename = "v")]
    version: u32,
    providers: BTreeMap<String, SnapProvider>,
}

#[derive(Serialize, Deserialize)]
struct SnapProvider {
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "a", default, skip_serializing_if = "String::is_empty")]
    api: String,
    #[serde(rename = "e", default, skip_serializing_if = "Vec::is_empty")]
    env: Vec<String>,
    #[serde(rename = "k", default, skip_serializing_if = "String::is_empty")]
    protocol: String,
    #[serde(rename = "m", default)]
    models: BTreeMap<String, SnapModel>,
}

#[derive(Serialize, Deserialize, Default)]
struct SnapModel {
    #[serde(rename = "n", default)]
    name: String,
    #[serde(rename = "c", default, skip_serializing_if = "is_zero")]
    context: u32,
    #[serde(rename = "o", default, skip_serializing_if = "is_zero")]
    output: u32,
    #[serde(rename = "i", default, skip_serializing_if = "String::is_empty")]
    input: String,
    #[serde(rename = "r", default, skip_serializing_if = "is_zero")]
    reason: u8,
    /// Input, output, cache read, cache write, reasoning, input audio, output audio; the last five may be missing.
    #[serde(rename = "p", default, skip_serializing_if = "Vec::is_empty")]
    price: Vec<f64>,
    #[serde(rename = "s", default, skip_serializing_if = "String::is_empty")]
    status: String,
    #[serde(rename = "d", default, skip_serializing_if = "String::is_empty")]
    date: String,
    // Added in version 2.
    #[serde(rename = "li", default, skip_serializing_if = "is_zero")]
    max_input: u32,
    #[serde(rename = "at", default, skip_serializing_if = "is_zero")]
    attachment: u8,
    #[serde(rename = "so", default, skip_serializing_if = "is_zero")]
    structured: u8,
    #[serde(rename = "nt", default, skip_serializing_if = "is_zero")]
    no_temperature: u8,
    #[serde(rename = "il", default, skip_serializing_if = "String::is_empty")]
    interleaved: String,
    #[serde(rename = "ow", default, skip_serializing_if = "is_zero")]
    open_weights: u8,
    #[serde(rename = "kn", default, skip_serializing_if = "String::is_empty")]
    knowledge: String,
    #[serde(rename = "lu", default, skip_serializing_if = "String::is_empty")]
    updated: String,
    // Added in version 3.
    #[serde(rename = "fa", default, skip_serializing_if = "String::is_empty")]
    family: String,
}

fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn non_zero(value: u32) -> Option<u32> {
    (value > 0).then_some(value)
}

fn flag(value: bool) -> u8 {
    u8::from(value)
}

impl Catalog {
    /// The catalogue built into this crate. It is read once. Every provider in it is verified, and the reviewed endpoint
    /// overrides are applied.
    ///
    /// # Errors
    ///
    /// [`Error::Embedded`] if the snapshot in the crate cannot be read: a defect of the build, caught by this crate's tests.
    pub fn embedded() -> Result<&'static Self> {
        static EMBEDDED: OnceLock<std::result::Result<Catalog, String>> = OnceLock::new();
        EMBEDDED
            .get_or_init(|| {
                decode(SNAPSHOT, "embedded", true)
                    .map(|mut catalog| {
                        overrides::apply(&mut catalog);
                        catalog
                    })
                    .map_err(|error| error.to_string())
            })
            .as_ref()
            .map_err(|message| Error::Embedded(message.clone()))
    }

    /// Reads a catalogue in the compact gzip form (a cache file). Every provider of the result is unverified: it came
    /// from outside this crate.
    ///
    /// # Errors
    ///
    /// [`Error::Read`], [`Error::Parse`] or [`Error::UnsupportedVersion`] for a file that is not one.
    pub fn from_snapshot(data: &[u8], source: &str) -> Result<Self> {
        decode(data, source, false)
    }

    /// Writes the catalogue in the compact gzip form [`Catalog::from_snapshot`] reads.
    ///
    /// # Errors
    ///
    /// [`Error::Read`] or [`Error::Parse`] if the data cannot be serialised or compressed (not expected).
    pub fn encode(&self) -> Result<Vec<u8>> {
        let doc = Doc {
            version: VERSION,
            providers: self
                .providers
                .values()
                .map(|p| (p.id.clone(), encode_provider(p)))
                .collect(),
        };
        let json = serde_json::to_vec(&doc).map_err(Error::Parse)?;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(&json).map_err(Error::Read)?;
        encoder.finish().map_err(Error::Read)
    }
}

/// The embedded snapshot as it is, before the endpoint overrides (for the test that they are still needed).
#[cfg(test)]
pub(crate) fn embedded_raw() -> Result<Catalog> {
    decode(SNAPSHOT, "embedded", true)
}

fn decode(data: &[u8], source: &str, verified: bool) -> Result<Catalog> {
    let mut json = Vec::new();
    GzDecoder::new(data)
        .take(MAX_CATALOG_BYTES)
        .read_to_end(&mut json)
        .map_err(Error::Read)?;
    let doc: Doc = serde_json::from_slice(&json).map_err(Error::Parse)?;
    if doc.version < 1 || doc.version > VERSION {
        return Err(Error::UnsupportedVersion(doc.version));
    }
    let mut catalog = Catalog::new(source);
    for (id, provider) in doc.providers {
        catalog.insert(decode_provider(id, provider, verified));
    }
    Ok(catalog)
}

fn decode_provider(id: String, snap: SnapProvider, verified: bool) -> Provider {
    let mut provider = Provider::new(id, snap.name);
    provider.base_url = non_empty(snap.api);
    provider.env = snap.env;
    provider.protocol = non_empty(snap.protocol).map(|package| Protocol::from_package(&package));
    provider.verified = verified;
    for (model_id, model) in snap.models {
        provider.models.insert(model_id.clone(), decode_model(model_id, model));
    }
    provider
}

fn decode_model(id: String, snap: SnapModel) -> Model {
    let mut model = Model::new(id, snap.name);
    model.context_window = snap.context;
    model.max_input = non_zero(snap.max_input);
    model.max_output = non_zero(snap.output);
    model.input_modalities = snap
        .input
        .split(',')
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect();
    model.reasoning = snap.reason == 1;
    model.attachment = snap.attachment == 1;
    model.structured_output = snap.structured == 1;
    model.no_temperature = snap.no_temperature == 1;
    model.interleaved = match snap.interleaved.as_str() {
        "" => None,
        "true" => Some(Interleaved::Yes),
        field => Some(Interleaved::Field(field.to_owned())),
    };
    model.open_weights = snap.open_weights == 1;
    model.family = non_empty(snap.family);
    model.knowledge = non_empty(snap.knowledge);
    model.status = Status::parse(&snap.status);
    model.release_date = snap.date;
    model.last_updated = non_empty(snap.updated);
    if let [input, output, rest @ ..] = snap.price.as_slice() {
        model.cost = Cost {
            input: *input,
            output: *output,
            cache_read: rest.first().copied().unwrap_or(0.0),
            cache_write: rest.get(1).copied().unwrap_or(0.0),
            reasoning: rest.get(2).copied().unwrap_or(0.0),
            input_audio: rest.get(3).copied().unwrap_or(0.0),
            output_audio: rest.get(4).copied().unwrap_or(0.0),
        };
    }
    model
}

fn encode_provider(provider: &Provider) -> SnapProvider {
    SnapProvider {
        name: provider.name.clone(),
        api: provider.base_url.clone().unwrap_or_default(),
        env: provider.env.clone(),
        protocol: provider
            .protocol
            .as_ref()
            .map(|p| p.package().to_owned())
            .unwrap_or_default(),
        models: provider
            .models
            .iter()
            .map(|(id, model)| (id.clone(), encode_model(model)))
            .collect(),
    }
}

fn encode_model(model: &Model) -> SnapModel {
    let cost = &model.cost;
    SnapModel {
        name: model.name.clone(),
        context: model.context_window,
        output: model.max_output.unwrap_or(0),
        input: model.input_modalities.join(","),
        reason: flag(model.reasoning),
        price: if cost.is_known() {
            vec![
                cost.input,
                cost.output,
                cost.cache_read,
                cost.cache_write,
                cost.reasoning,
                cost.input_audio,
                cost.output_audio,
            ]
        } else {
            Vec::new()
        },
        status: model.status.word().to_owned(),
        date: model.release_date.clone(),
        max_input: model.max_input.unwrap_or(0),
        attachment: flag(model.attachment),
        structured: flag(model.structured_output),
        no_temperature: flag(model.no_temperature),
        interleaved: match &model.interleaved {
            None => String::new(),
            Some(Interleaved::Yes) => "true".to_owned(),
            Some(Interleaved::Field(field)) => field.clone(),
        },
        open_weights: flag(model.open_weights),
        knowledge: model.knowledge.clone().unwrap_or_default(),
        updated: model.last_updated.clone().unwrap_or_default(),
        family: model.family.clone().unwrap_or_default(),
    }
}
