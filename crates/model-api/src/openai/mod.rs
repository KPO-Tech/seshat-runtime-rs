//! The OpenAI-compatible Chat Completions provider (feature `openai`).
//!
//! It speaks the streaming Chat Completions API, which most model hosts offer besides `OpenAI` itself. Differences
//! between hosts are configuration, never a test on the URL.
//!
//! ```no_run
//! use seshat_core_types::Message;
//! use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
//! use seshat_model_api::{CancellationToken, ModelRequest, complete};
//!
//! # async fn run() -> seshat_core_types::Result<()> {
//! let config = OpenAiConfig::new("https://api.openai.com/v1", "gpt-5-mini").with_api_key("sk-...");
//! let model = OpenAiModel::new(config)?;
//! let request = ModelRequest::new(vec![Message::user("Hello")]);
//! let answer = complete(&model, &request, CancellationToken::new()).await?;
//! println!("{}", answer.message.text());
//! # Ok(())
//! # }
//! ```

mod decode;
mod wire;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::AUTHORIZATION;
use seshat_core_egress::EgressPolicy;

use crate::http::{self, Transport, TransportConfig};
use crate::{CancellationToken, EventStream, Model, ModelRequest, RetryPolicy};
use decode::ChunkDecoder;

/// The request field that carries [`crate::ModelOptions::max_tokens`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MaxTokensField {
    /// `max_tokens`: what most hosts take.
    #[default]
    MaxTokens,
    /// `max_completion_tokens`: what the reasoning models of `OpenAI` require.
    MaxCompletionTokens,
}

/// How to reach an OpenAI-compatible host. Built with [`OpenAiConfig::new`] and the `with_` setters.
#[derive(Clone)]
#[non_exhaustive]
pub struct OpenAiConfig {
    /// The API root, for example `https://api.openai.com/v1`; `/chat/completions` is added to it.
    pub base_url: String,
    /// The model id sent in each request.
    pub model: String,
    /// Sent as a bearer token when set.
    pub api_key: Option<String>,
    /// Extra headers sent with each request.
    pub headers: Vec<(String, String)>,
    /// Where the token limit goes.
    pub max_tokens_field: MaxTokensField,
    /// Retries of failed requests.
    pub retry: RetryPolicy,
    /// The longest wait to open a connection.
    pub connect_timeout: Duration,
    /// The longest silence, waiting for the answer to start or between two chunks, before the call fails.
    pub idle_timeout: Duration,
    /// Where requests may go. Default: anywhere.
    pub egress: Arc<EgressPolicy>,
    /// Fields added to the request body when [`crate::Reasoning::Minimal`] is asked (each host names its own switch). None: nothing is
    /// added and the model reasons as it does.
    pub minimal_reasoning: Option<serde_json::Map<String, serde_json::Value>>,
}

impl OpenAiConfig {
    /// A configuration for `model` at `base_url`, with no key, default retries and timeouts.
    #[must_use]
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            model: model.into(),
            api_key: None,
            headers: Vec::new(),
            max_tokens_field: MaxTokensField::default(),
            retry: RetryPolicy::default(),
            connect_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_mins(2),
            egress: Arc::new(EgressPolicy::default()),
            minimal_reasoning: None,
        }
    }

    /// Sets the body fields that ask for minimal reasoning (a JSON object, for example `{"thinking": {"type": "disabled"}}`).
    /// Anything that is not an object is ignored.
    #[must_use]
    pub fn with_minimal_reasoning(mut self, fields: serde_json::Value) -> Self {
        if let serde_json::Value::Object(map) = fields {
            self.minimal_reasoning = Some(map);
        }
        self
    }

    /// Sets the API key.
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// Adds a header sent with each request.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sets where the token limit goes.
    #[must_use]
    pub fn with_max_tokens_field(mut self, field: MaxTokensField) -> Self {
        self.max_tokens_field = field;
        self
    }

    /// Sets the retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Sets where requests may go, usually one policy shared by every provider and MCP server of the host.
    #[must_use]
    pub fn with_egress(mut self, policy: Arc<EgressPolicy>) -> Self {
        self.egress = policy;
        self
    }

    /// Sets the idle timeout.
    #[must_use]
    pub fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = timeout;
        self
    }
}

// The key and the header values never appear in logs.
impl fmt::Debug for OpenAiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<_> = self.headers.iter().map(|(name, _)| name).collect();
        f.debug_struct("OpenAiConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("headers", &headers)
            .field("max_tokens_field", &self.max_tokens_field)
            .field("retry", &self.retry)
            .field("connect_timeout", &self.connect_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("egress", &self.egress)
            .field("minimal_reasoning", &self.minimal_reasoning)
            .finish()
    }
}

/// A model served by an OpenAI-compatible host.
pub struct OpenAiModel {
    config: OpenAiConfig,
    transport: Transport,
}

impl OpenAiModel {
    /// A model for `config`.
    ///
    /// # Errors
    ///
    /// An [`seshat_core_types::ErrorKind::InvalidInput`] error when a header or the key is not a valid header value, and a
    /// [`seshat_core_types::ErrorKind::Provider`] error when the HTTP client cannot be built (no TLS trust store).
    pub fn new(config: OpenAiConfig) -> seshat_core_types::Result<Self> {
        let mut provider_headers = Vec::new();
        if let Some(key) = &config.api_key {
            provider_headers.push((
                AUTHORIZATION,
                http::secret_header_value(&format!("Bearer {key}"), "the API key")?,
            ));
        }
        let transport = Transport::new(TransportConfig {
            url: format!("{}/chat/completions", config.base_url.trim_end_matches('/')),
            provider_headers,
            extra_headers: &config.headers,
            retry: config.retry,
            connect_timeout: config.connect_timeout,
            idle_timeout: config.idle_timeout,
            egress: Arc::clone(&config.egress),
        })?;
        Ok(Self { config, transport })
    }
}

// Prints the configuration only: the prepared headers hold the key and the custom header values.
impl fmt::Debug for OpenAiModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiModel")
            .field("config", &self.config)
            .field("url", &self.transport.url())
            .finish_non_exhaustive()
    }
}

impl Model for OpenAiModel {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        match http::encode(&wire::body(&self.config, request)) {
            Ok(body) => self.transport.stream(body, ChunkDecoder::default(), cancel),
            Err(failed) => failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OpenAiConfig, OpenAiModel};
    use seshat_core_types::ErrorKind;

    #[test]
    fn the_key_is_not_in_debug_output() {
        let config = OpenAiConfig::new("http://localhost", "m")
            .with_api_key("sk-secret")
            .with_header("X-Team", "t-secret");
        let printed = format!("{config:?}");
        assert!(
            !printed.contains("sk-secret") && !printed.contains("t-secret"),
            "{printed}"
        );
        let model = OpenAiModel::new(config).unwrap();
        let printed = format!("{model:?}");
        assert!(
            !printed.contains("sk-secret") && !printed.contains("t-secret"),
            "{printed}"
        );
    }

    #[test]
    fn invalid_headers_are_invalid_input() {
        let bad_name = OpenAiConfig::new("http://localhost", "m").with_header("bad name", "x");
        assert_eq!(OpenAiModel::new(bad_name).unwrap_err().kind(), ErrorKind::InvalidInput);
        let bad_key = OpenAiConfig::new("http://localhost", "m").with_api_key("line\nbreak");
        assert_eq!(OpenAiModel::new(bad_key).unwrap_err().kind(), ErrorKind::InvalidInput);
    }
}
