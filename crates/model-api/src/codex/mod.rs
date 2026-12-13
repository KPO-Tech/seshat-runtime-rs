//! The Codex backend of a `ChatGPT` account (feature `codex`): a subscription instead of an API key.
//!
//! It speaks the Responses API, not Chat Completions, at `https://chatgpt.com/backend-api/codex`. The token comes from
//! a [`TokenSource`] for each call; [`auth::ChatGptSession`] is the one that signs in with a `ChatGPT` account and
//! refreshes. That sign-in uses the OAuth client of `OpenAI`'s own Codex product, not a public API: it may change or be
//! refused without notice.
//!
//! ```no_run
//! use std::sync::Arc;
//! use seshat_core_types::Message;
//! use seshat_model_api::codex::{CodexConfig, CodexModel, StaticToken};
//! use seshat_model_api::{CancellationToken, ModelRequest, complete};
//!
//! # async fn run() -> seshat_core_types::Result<()> {
//! let config = CodexConfig::new("gpt-5.5", Arc::new(StaticToken::new("an access token")));
//! let model = CodexModel::new(config)?;
//! let answer = complete(&model, &ModelRequest::new(vec![Message::user("Hello")]), CancellationToken::new()).await?;
//! println!("{}", answer.message.text());
//! # Ok(())
//! # }
//! ```

pub mod auth;
mod decode;
mod wire;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{StreamExt, stream};
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue, USER_AGENT};
use seshat_core_egress::EgressPolicy;

use crate::http::{self, Transport, TransportConfig};
use crate::{CancellationToken, EventStream, Model, ModelRequest, RetryPolicy};
use decode::ResponseDecoder;

/// The backend's address.
pub const CODEX_BASE_URL: &str = "https://chatgpt.com/backend-api/codex";

/// A future that gives an access token.
pub type TokenFuture<'a> = Pin<Box<dyn Future<Output = seshat_core_types::Result<String>> + Send + 'a>>;

/// Where the access token of each call comes from.
pub trait TokenSource: Send + Sync {
    /// A token valid now, refreshed first if needed.
    ///
    /// # Errors
    ///
    /// [`seshat_core_types::ErrorKind::Auth`] when there is none and the person must sign in.
    fn token(&self) -> TokenFuture<'_>;
}

/// A token given once, never refreshed: for tests and short scripts.
pub struct StaticToken(String);

impl StaticToken {
    /// `token`, as is.
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }
}

impl TokenSource for StaticToken {
    fn token(&self) -> TokenFuture<'_> {
        Box::pin(std::future::ready(Ok(self.0.clone())))
    }
}

/// How to reach the Codex backend.
#[derive(Clone)]
#[non_exhaustive]
pub struct CodexConfig {
    /// The backend; `/responses` is added to it.
    pub base_url: String,
    /// The model id, for example `gpt-5.5`.
    pub model: String,
    /// Where tokens come from.
    pub credentials: Arc<dyn TokenSource>,
    /// Retries of failed requests.
    pub retry: RetryPolicy,
    /// The longest wait to open a connection.
    pub connect_timeout: Duration,
    /// The longest silence before the call fails.
    pub idle_timeout: Duration,
    /// Where requests may go.
    pub egress: Arc<EgressPolicy>,
}

impl CodexConfig {
    /// `model` on the backend, with tokens from `credentials`.
    #[must_use]
    pub fn new(model: impl Into<String>, credentials: Arc<dyn TokenSource>) -> Self {
        Self {
            base_url: CODEX_BASE_URL.to_owned(),
            model: model.into(),
            credentials,
            retry: RetryPolicy::default(),
            connect_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_mins(2),
            egress: Arc::new(EgressPolicy::default()),
        }
    }

    /// Sets the backend address (a test server).
    #[must_use]
    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into();
        self
    }

    /// Sets the retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Sets where requests may go.
    #[must_use]
    pub fn with_egress(mut self, policy: Arc<EgressPolicy>) -> Self {
        self.egress = policy;
        self
    }
}

// The tokens never appear: only where they come from is a type, not a value.
impl fmt::Debug for CodexConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodexConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("retry", &self.retry)
            .field("connect_timeout", &self.connect_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("egress", &self.egress)
            .finish_non_exhaustive()
    }
}

/// A model served by the Codex backend of a `ChatGPT` account.
pub struct CodexModel {
    config: CodexConfig,
    transport: Transport,
}

impl fmt::Debug for CodexModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodexModel")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl CodexModel {
    /// A model for `config`.
    ///
    /// # Errors
    ///
    /// A [`seshat_core_types::ErrorKind::Provider`] error when the HTTP client cannot be built.
    pub fn new(config: CodexConfig) -> seshat_core_types::Result<Self> {
        let user_agent = concat!("seshat-runtime-rs/", env!("CARGO_PKG_VERSION"));
        let transport = Transport::new(TransportConfig {
            url: format!("{}/responses", config.base_url.trim_end_matches('/')),
            provider_headers: vec![
                // The backend expects it (the Go runtime learned it live); the agent says who it is otherwise.
                (
                    HeaderName::from_static("originator"),
                    HeaderValue::from_static("codex_cli_rs"),
                ),
                (USER_AGENT, HeaderValue::from_static(user_agent)),
            ],
            extra_headers: &[],
            retry: config.retry,
            connect_timeout: config.connect_timeout,
            idle_timeout: config.idle_timeout,
            egress: Arc::clone(&config.egress),
        })?;
        Ok(Self { config, transport })
    }
}

impl Model for CodexModel {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        let body = match http::encode(&wire::body(&self.config.model, request)) {
            Ok(body) => body,
            Err(failed) => return failed,
        };
        let credentials = Arc::clone(&self.config.credentials);
        let transport = self.transport.clone();
        Box::pin(
            stream::once(async move { credentials.token().await }).flat_map(move |token| {
                let bearer = token.and_then(|token| http::secret_header_value(&format!("Bearer {token}"), "the token"));
                match bearer {
                    Ok(bearer) => transport.clone().with_header(AUTHORIZATION, bearer).stream(
                        body.clone(),
                        ResponseDecoder::default(),
                        cancel.clone(),
                    ),
                    Err(error) => http::failed(error),
                }
            }),
        )
    }
}
