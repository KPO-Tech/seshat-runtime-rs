//! The Gemini API provider (feature `gemini`): `streamGenerateContent`, the native API of Google AI Studio.
//!
//! It speaks the streaming generate-content API with the API key in `x-goog-api-key`: text, images, function calls
//! (with the thought signatures Gemini 3 asks to get back) and, when asked, thought summaries. A Google **account**
//! cannot stand in for the key here: Google's terms allow the Gemini CLI sign-in only in Google's own tools.
//!
//! ```no_run
//! use seshat_core_types::Message;
//! use seshat_model_api::gemini::{GeminiConfig, GeminiModel};
//! use seshat_model_api::{CancellationToken, ModelRequest, complete};
//!
//! # async fn run() -> seshat_core_types::Result<()> {
//! let config = GeminiConfig::new("https://generativelanguage.googleapis.com/v1beta", "gemini-2.5-flash").with_api_key("AIza...");
//! let model = GeminiModel::new(config)?;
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

use reqwest::header::HeaderName;
use seshat_core_egress::EgressPolicy;

use crate::http::{self, Transport, TransportConfig};
use crate::{CancellationToken, EventStream, Model, ModelRequest, RetryPolicy};
use decode::EventDecoder;

/// How to reach the Gemini API. Built with [`GeminiConfig::new`] and the `with_` setters.
#[derive(Clone)]
#[non_exhaustive]
pub struct GeminiConfig {
    /// The API root, for example `https://generativelanguage.googleapis.com/v1beta`.
    pub base_url: String,
    /// The model id, without the `models/` prefix.
    pub model: String,
    /// The API key, sent in `x-goog-api-key`.
    pub api_key: Option<String>,
    /// Extra headers sent with each request.
    pub headers: Vec<(String, String)>,
    /// The token limit when the request sets none; `None` leaves the model's own.
    pub default_max_tokens: Option<u32>,
    /// Asks for thought summaries (shown as thinking). Only models that think accept it.
    pub include_thoughts: bool,
    /// The thinking budget in tokens (`0` turns thinking off where the model allows it, `-1` lets the model decide).
    pub thinking_budget: Option<i32>,
    /// Retries of failed requests.
    pub retry: RetryPolicy,
    /// The longest wait to open a connection.
    pub connect_timeout: Duration,
    /// The longest silence, waiting for the answer to start or between two chunks, before the call fails.
    pub idle_timeout: Duration,
    /// Where requests may go. Default: anywhere.
    pub egress: Arc<EgressPolicy>,
}

impl GeminiConfig {
    /// A configuration for `model` at `base_url`: no key, no thought summaries, default retries and timeouts.
    #[must_use]
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            model: model.into(),
            api_key: None,
            headers: Vec::new(),
            default_max_tokens: None,
            include_thoughts: false,
            thinking_budget: None,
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

    /// Adds a header sent with each request.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sets the token limit used when the request sets none.
    #[must_use]
    pub fn with_default_max_tokens(mut self, max_tokens: u32) -> Self {
        self.default_max_tokens = Some(max_tokens);
        self
    }

    /// Asks for thought summaries, with `budget` tokens of thinking when given.
    #[must_use]
    pub fn with_thinking(mut self, budget: Option<i32>) -> Self {
        self.include_thoughts = true;
        self.thinking_budget = budget;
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
impl fmt::Debug for GeminiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<_> = self.headers.iter().map(|(name, _)| name).collect();
        f.debug_struct("GeminiConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("headers", &headers)
            .field("default_max_tokens", &self.default_max_tokens)
            .field("include_thoughts", &self.include_thoughts)
            .field("thinking_budget", &self.thinking_budget)
            .field("retry", &self.retry)
            .field("connect_timeout", &self.connect_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("egress", &self.egress)
            .finish()
    }
}

/// A model served by the Gemini API.
pub struct GeminiModel {
    config: GeminiConfig,
    transport: Transport,
}

impl GeminiModel {
    /// A model for `config`.
    ///
    /// # Errors
    ///
    /// An [`seshat_core_types::ErrorKind::InvalidInput`] error when the key or a header is not a valid header value, and a
    /// [`seshat_core_types::ErrorKind::Provider`] error when the HTTP client cannot be built.
    pub fn new(config: GeminiConfig) -> seshat_core_types::Result<Self> {
        let mut provider_headers = Vec::new();
        if let Some(key) = &config.api_key {
            provider_headers.push((
                HeaderName::from_static("x-goog-api-key"),
                http::secret_header_value(key, "the API key")?,
            ));
        }
        let transport = Transport::new(TransportConfig {
            url: format!(
                "{}/models/{}:streamGenerateContent?alt=sse",
                config.base_url.trim_end_matches('/'),
                config.model
            ),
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
impl fmt::Debug for GeminiModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeminiModel")
            .field("config", &self.config)
            .field("url", &self.transport.url())
            .finish_non_exhaustive()
    }
}

impl Model for GeminiModel {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        match http::encode(&wire::body(&self.config, request)) {
            Ok(body) => self.transport.stream(body, EventDecoder::default(), cancel),
            Err(failed) => failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GeminiConfig, GeminiModel};
    use seshat_core_types::ErrorKind;

    #[test]
    fn the_key_is_not_in_debug_output() {
        let config = GeminiConfig::new("http://localhost", "m")
            .with_api_key("AIza-secret")
            .with_header("X-Team", "t-secret");
        let printed = format!("{config:?}");
        assert!(
            !printed.contains("AIza-secret") && !printed.contains("t-secret"),
            "{printed}"
        );
        let model = GeminiModel::new(config).unwrap();
        let printed = format!("{model:?}");
        assert!(
            !printed.contains("AIza-secret") && !printed.contains("t-secret"),
            "{printed}"
        );
    }

    #[test]
    fn a_bad_key_is_invalid_input() {
        let bad = GeminiConfig::new("http://localhost", "m").with_api_key("line\nbreak");
        assert_eq!(GeminiModel::new(bad).unwrap_err().kind(), ErrorKind::InvalidInput);
    }
}
