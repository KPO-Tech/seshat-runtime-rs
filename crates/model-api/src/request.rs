//! What a model call is asked.

use seshat_core_types::{Message, ToolSpec};

/// Settings of one call that every provider understands. Unset fields keep the provider's default.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ModelOptions {
    /// The most tokens the answer may use.
    pub max_tokens: Option<u32>,
    /// Sampling temperature.
    pub temperature: Option<f32>,
    /// Texts that end the answer when produced.
    pub stop_sequences: Vec<String>,
    /// How much the model may reason before it answers.
    pub reasoning: Reasoning,
}

/// How much a model reasons before it answers. A host sets what its provider understands: a provider with no such switch, or a model
/// that cannot be switched, goes on as it does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reasoning {
    /// What the provider does by default.
    #[default]
    Default,
    /// As little as the model allows: for a plain job (a summary) that does not need to think first.
    Minimal,
}

/// One model call: instructions, the conversation, the tools the model may call, and options.
///
/// ```
/// use seshat_core_types::Message;
/// use seshat_model_api::{ModelOptions, ModelRequest};
///
/// let mut options = ModelOptions::default();
/// options.max_tokens = Some(1024);
/// let request = ModelRequest::new(vec![Message::user("Hello")])
///     .with_system("Answer briefly.")
///     .with_options(options);
/// assert_eq!(request.system.as_deref(), Some("Answer briefly."));
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ModelRequest {
    /// Instructions to the model, apart from the conversation.
    pub system: Option<String>,
    /// The conversation so far, oldest first.
    pub messages: Vec<Message>,
    /// The tools the model may call.
    pub tools: Vec<ToolSpec>,
    /// Settings of the call.
    pub options: ModelOptions,
}

impl ModelRequest {
    /// A request for `messages`, with no instructions, no tools and default options.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            system: None,
            messages,
            tools: Vec::new(),
            options: ModelOptions::default(),
        }
    }

    /// Sets the instructions.
    #[must_use]
    pub fn with_system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }

    /// Sets the tools the model may call.
    #[must_use]
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }

    /// Sets the options.
    #[must_use]
    pub fn with_options(mut self, options: ModelOptions) -> Self {
        self.options = options;
        self
    }
}
