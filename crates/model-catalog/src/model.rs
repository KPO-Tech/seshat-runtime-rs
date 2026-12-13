//! One model of a provider, as the catalogue describes it.

use seshat_core_types::Price;

/// The price of a model in US dollars per million tokens. A zero is "unknown, or not billed apart".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    /// Uncached input.
    pub input: f64,
    /// Output.
    pub output: f64,
    /// Input read from the prompt cache.
    pub cache_read: f64,
    /// Input written to the prompt cache.
    pub cache_write: f64,
    /// Reasoning tokens, when billed apart from the output.
    pub reasoning: f64,
    /// Audio input, when billed apart.
    pub input_audio: f64,
    /// Audio output, when billed apart.
    pub output_audio: f64,
}

impl Cost {
    /// Whether the catalogue gives any price at all.
    #[must_use]
    pub fn is_known(&self) -> bool {
        *self != Self::default()
    }

    /// The price as the engine's [`Price`] (input, output, and the cache prices when the catalogue gives them).
    #[must_use]
    pub fn to_price(&self) -> Price {
        let price = Price::new(self.input, self.output);
        if self.cache_read > 0.0 || self.cache_write > 0.0 {
            price.with_cache(self.cache_read, self.cache_write)
        } else {
            price
        }
    }
}

/// Where a model stands in its provider's life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Generally available.
    #[default]
    Stable,
    /// An early preview.
    Alpha,
    /// A preview. A status this crate does not know reads as this one: it is never chosen as a default.
    Beta,
    /// Retired or being retired.
    Deprecated,
}

impl Status {
    /// Reads the catalogue's word for it (`""` is stable).
    pub(crate) fn parse(word: &str) -> Self {
        match word {
            "" => Self::Stable,
            "alpha" => Self::Alpha,
            "deprecated" => Self::Deprecated,
            _ => Self::Beta,
        }
    }

    /// The catalogue's word for it.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Stable => "",
            Self::Alpha => "alpha",
            Self::Beta => "beta",
            Self::Deprecated => "deprecated",
        }
    }
}

/// How a model interleaves its reasoning with its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Interleaved {
    /// It does, and the catalogue does not say in which field of the response.
    Yes,
    /// It does, in this field of the response (`reasoning_content`, `reasoning_details`).
    Field(String),
}

/// One model of a provider.
// The capability flags are the catalogue's own fields, one each: grouping them would only rename them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Model {
    /// The id the provider's API takes.
    pub id: String,
    /// A name to show.
    pub name: String,
    /// The context window, in tokens; `0` when the catalogue does not give one.
    pub context_window: u32,
    /// The limit on the prompt alone, when the catalogue gives one: below the window, the prompt cannot use all of it.
    pub max_input: Option<u32>,
    /// The output limit as the catalogue gives it. See [`Model::output_limit`] for the one to trust.
    pub max_output: Option<u32>,
    /// What the model accepts besides text: `image`, `audio`, `video`, `pdf`.
    pub input_modalities: Vec<String>,
    /// Whether it reasons before it answers.
    pub reasoning: bool,
    /// Whether it accepts file attachments.
    pub attachment: bool,
    /// Whether it supports output constrained by a JSON schema.
    pub structured_output: bool,
    /// Whether the catalogue says the temperature parameter is refused (many reasoning models). A model the catalogue
    /// says nothing about is assumed to take it.
    pub no_temperature: bool,
    /// How it interleaves reasoning with its answer, if it does.
    pub interleaved: Option<Interleaved>,
    /// Whether the weights are public.
    pub open_weights: bool,
    /// The line of models it belongs to (`claude-sonnet`, `gpt`).
    pub family: Option<String>,
    /// The knowledge cutoff, `YYYY-MM` or `YYYY-MM-DD`.
    pub knowledge: Option<String>,
    /// What it costs.
    pub cost: Cost,
    /// Where it stands in its life.
    pub status: Status,
    /// The release date, `YYYY-MM-DD`; empty when unknown.
    pub release_date: String,
    /// The date of the last update of its entry.
    pub last_updated: Option<String>,
}

impl Model {
    /// A model with an id and a name and nothing else known.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            context_window: 0,
            max_input: None,
            max_output: None,
            input_modalities: Vec::new(),
            reasoning: false,
            attachment: false,
            structured_output: false,
            no_temperature: false,
            interleaved: None,
            open_weights: false,
            family: None,
            knowledge: None,
            cost: Cost::default(),
            status: Status::Stable,
            release_date: String::new(),
            last_updated: None,
        }
    }

    /// Whether the model accepts images.
    #[must_use]
    pub fn vision(&self) -> bool {
        self.accepts("image")
    }

    /// Whether the model accepts audio.
    #[must_use]
    pub fn audio(&self) -> bool {
        self.accepts("audio")
    }

    fn accepts(&self, modality: &str) -> bool {
        self.input_modalities.iter().any(|m| m == modality)
    }

    /// Whether the provider has retired or is retiring the model.
    #[must_use]
    pub fn is_deprecated(&self) -> bool {
        self.status == Status::Deprecated
    }

    /// The output limit, when it is a real one. The catalogue often repeats the context window where it does not know
    /// the limit, so a limit equal to (or above) the window, or a missing one, is not trusted.
    #[must_use]
    pub fn output_limit(&self) -> Option<u32> {
        self.max_output
            .filter(|&limit| limit > 0 && limit < self.context_window)
    }

    /// The most a prompt may hold: the input limit when the catalogue gives one below the window, else the window.
    /// `None` when the window is unknown.
    #[must_use]
    pub fn usable_input(&self) -> Option<u32> {
        if self.context_window == 0 {
            return None;
        }
        Some(
            self.max_input
                .filter(|&limit| limit > 0 && limit < self.context_window)
                .unwrap_or(self.context_window),
        )
    }
}
