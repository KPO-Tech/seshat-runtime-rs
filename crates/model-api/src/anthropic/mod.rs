//! The Anthropic Messages provider (feature `anthropic`).
//!
//! It speaks the streaming Messages API, with extended thinking, tool use and prompt caching. Hosts that offer the
//! same API take the same configuration, with [`AnthropicAuth::Bearer`] when they want a bearer token.
//!
//! ```no_run
//! use seshat_core_types::Message;
//! use seshat_model_api::anthropic::{AnthropicConfig, AnthropicModel};
//! use seshat_model_api::{CancellationToken, ModelRequest, complete};
//!
//! # async fn run() -> seshat_core_types::Result<()> {
//! let config = AnthropicConfig::new("https://api.anthropic.com/v1", "claude-sonnet-5-5").with_api_key("sk-ant-...");
//! let model = AnthropicModel::new(config)?;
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

use reqwest::header::{AUTHORIZATION, HeaderName};
use seshat_core_egress::EgressPolicy;

use crate::http::{self, Transport, TransportConfig};
use crate::{CancellationToken, EventStream, Model, ModelRequest, RetryPolicy};
use decode::EventDecoder;

/// How the API key is sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AnthropicAuth {
    /// The `x-api-key` header, as the Anthropic API takes it.
    #[default]
    XApiKey,
    /// `Authorization: Bearer`, as some compatible hosts take it.
    Bearer,
}

/// How to reach a Messages API host. Built with [`AnthropicConfig::new`] and the `with_` setters.
#[derive(Clone)]
#[non_exhaustive]
pub struct AnthropicConfig {
    /// The API root, for example `https://api.anthropic.com/v1`; `/messages` is added to it.
    pub base_url: String,
    /// The model id sent in each request.
    pub model: String,
    /// The API key, sent as [`AnthropicConfig::auth`] says.
    pub api_key: Option<String>,
    /// How the key is sent.
    pub auth: AnthropicAuth,
    /// The `anthropic-version` header.
    pub version: String,
    /// Extra headers sent with each request (`anthropic-beta`, for example).
    pub headers: Vec<(String, String)>,
    /// The token limit when the request sets none: the API requires one.
    pub default_max_tokens: u32,
    /// Enables extended thinking with this budget. The token limit of the request must be larger.
    pub thinking_budget: Option<u32>,
    /// Marks the system prompt, the last tool and the last block of the conversation for prompt caching.
    pub prompt_cache: bool,
    /// Retries of failed requests.
    pub retry: RetryPolicy,
    /// The longest wait to open a connection.
    pub connect_timeout: Duration,
    /// The longest silence, waiting for the answer to start or between two chunks, before the call fails.
    pub idle_timeout: Duration,
    /// Where requests may go. Default: anywhere.
    pub egress: Arc<EgressPolicy>,
}

impl AnthropicConfig {
    /// A configuration for `model` at `base_url`: no key, `x-api-key` auth, version `2023-06-01`, 8192 tokens by
    /// default, no thinking, prompt caching on, default retries and timeouts.
    #[must_use]
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            model: model.into(),
            api_key: None,
            auth: AnthropicAuth::default(),
            version: "2023-06-01".to_owned(),
            headers: Vec::new(),
            default_max_tokens: 8192,
            thinking_budget: None,
            prompt_cache: true,
            retry: RetryPolicy::default(),
            connect_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_mins(2),
            egress: Arc::new(EgressPolicy::default()),
        }
    }

    /// Sets the API key.
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// Sets how the key is sent.
    #[must_use]
    pub fn with_auth(mut self, auth: AnthropicAuth) -> Self {
        self.auth = auth;
        self
    }

    /// Adds a header sent with each request.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sets the token limit used when the request sets none.
    #[must_use]
    pub fn with_default_max_tokens(mut self, max_tokens: u32) -> Self {
        self.default_max_tokens = max_tokens;
        self
    }

    /// Enables extended thinking with `budget` tokens.
    #[must_use]
    pub fn with_thinking_budget(mut self, budget: u32) -> Self {
        self.thinking_budget = Some(budget);
        self
    }

    /// Turns prompt caching on or off.
    #[must_use]
    pub fn with_prompt_cache(mut self, enabled: bool) -> Self {
        self.prompt_cache = enabled;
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
impl fmt::Debug for AnthropicConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<_> = self.headers.iter().map(|(name, _)| name).collect();
        f.debug_struct("AnthropicConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("auth", &self.auth)
            .field("version", &self.version)
            .field("headers", &headers)
            .field("default_max_tokens", &self.default_max_tokens)
            .field("thinking_budget", &self.thinking_budget)
            .field("prompt_cache", &self.prompt_cache)
            .field("retry", &self.retry)
            .field("connect_timeout", &self.connect_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("egress", &self.egress)
            .finish()
    }
}

/// A model served by a Messages API host.
pub struct AnthropicModel {
    config: AnthropicConfig,
    transport: Transport,
}

impl AnthropicModel {
    /// A model for `config`.
    ///
    /// # Errors
    ///
    /// An [`seshat_core_types::ErrorKind::InvalidInput`] error when a header, the version or the key is not a valid header
    /// value, and a [`seshat_core_types::ErrorKind::Provider`] error when the HTTP client cannot be built.
    pub fn new(config: AnthropicConfig) -> seshat_core_types::Result<Self> {
        let mut provider_headers = vec![(
            HeaderName::from_static("anthropic-version"),
            http::header_value(&config.version, "the version")?,
        )];
        if let Some(key) = &config.api_key {
            provider_headers.push(match config.auth {
                AnthropicAuth::Bearer => (
                    AUTHORIZATION,
                    http::secret_header_value(&format!("Bearer {key}"), "the API key")?,
                ),
                AnthropicAuth::XApiKey => (
                    HeaderName::from_static("x-api-key"),
                    http::secret_header_value(key, "the API key")?,
                ),
            });
        }
        let transport = Transport::new(TransportConfig {
            url: format!("{}/messages", config.base_url.trim_end_matches('/')),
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
impl fmt::Debug for AnthropicModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicModel")
            .field("config", &self.config)
            .field("url", &self.transport.url())
            .finish_non_exhaustive()
    }
}

impl Model for AnthropicModel {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        match http::encode(&wire::body(&self.config, request)) {
            Ok(body) => self.transport.stream(body, EventDecoder::default(), cancel),
            Err(failed) => failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AnthropicConfig, AnthropicModel};
    use seshat_core_types::ErrorKind;

    #[test]
    fn the_key_is_not_in_debug_output() {
        let config = AnthropicConfig::new("http://localhost", "m")
            .with_api_key("sk-ant-secret")
            .with_header("X-Team", "t-secret");
        let printed = format!("{config:?}");
        assert!(
            !printed.contains("sk-ant-secret") && !printed.contains("t-secret"),
            "{printed}"
        );
        let model = AnthropicModel::new(config).unwrap();
        let printed = format!("{model:?}");
        assert!(
            !printed.contains("sk-ant-secret") && !printed.contains("t-secret"),
            "{printed}"
        );
    }

    #[test]
    fn invalid_values_are_invalid_input() {
        let mut bad_version = AnthropicConfig::new("http://localhost", "m");
        bad_version.version = "2023\n06".into();
        assert_eq!(
            AnthropicModel::new(bad_version).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        let bad_key = AnthropicConfig::new("http://localhost", "m").with_api_key("line\nbreak");
        assert_eq!(
            AnthropicModel::new(bad_key).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
}
