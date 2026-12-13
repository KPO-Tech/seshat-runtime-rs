//! What llama.cpp's `llama-server` and vLLM share: both serve the `OpenAI` API, so a probe is a `GET` of JSON through the
//! egress client, and a model call is [`seshat_model_api::openai`].

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde::de::DeserializeOwned;
use seshat_core_egress::{EgressClient, EgressPolicy, SendError};
use seshat_core_types::{Error, ErrorKind};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};

/// The longest answer read: a listing of a few models is far below it.
const MAX_BODY: usize = 4 * 1024 * 1024;

/// A probe must not hang on a machine where nothing listens.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// A server of the `OpenAI` API at `url`, named `label` in errors.
#[derive(Clone, Debug)]
pub(crate) struct Served {
    client: EgressClient,
    url: String,
    label: &'static str,
    api_key: Option<String>,
}

/// The address to use from a value the caller read from the environment: none or empty is `default`; a bare `host:port`
/// gets `http://`; a trailing slash is dropped.
pub(crate) fn resolve(host: Option<&str>, default: &str) -> String {
    let host = host.map_or("", str::trim);
    if host.is_empty() {
        return default.to_owned();
    }
    let with_scheme = if host.contains("://") {
        host.to_owned()
    } else {
        format!("http://{host}")
    };
    with_scheme.trim_end_matches('/').to_owned()
}

impl Served {
    pub(crate) fn new(client: EgressClient, url: impl Into<String>, label: &'static str) -> Self {
        Self {
            client,
            url: url.into().trim_end_matches('/').to_owned(),
            label,
            api_key: None,
        }
    }

    pub(crate) fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// A `GET` of `path`, read as `T`; an answer that is not a success is an error.
    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        timeout: Option<Duration>,
    ) -> seshat_core_types::Result<T> {
        let mut request = self.client.get(&format!("{}{path}", self.url));
        if let Some(key) = &self.api_key {
            let mut value = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| {
                Error::new(
                    ErrorKind::InvalidInput,
                    "the API key has a character a header cannot hold",
                )
            })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let unreachable = || {
            Error::new(
                ErrorKind::Unavailable,
                format!("{} does not answer at {}", self.label, self.url),
            )
        };
        let response = request.send().await.map_err(|error| match error {
            SendError::Denied(error) => error,
            SendError::Http(error) => unreachable().with_source(error),
            _ => unreachable(),
        })?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|error| {
            Error::new(ErrorKind::Unavailable, format!("{}'s answer was cut", self.label)).with_source(error)
        })?;
        if !status.is_success() {
            let kind = match status.as_u16() {
                401 | 403 => ErrorKind::Auth,
                404 => ErrorKind::InvalidInput,
                // llama-server answers 503 while it loads its model.
                503 => ErrorKind::Unavailable,
                _ => ErrorKind::Provider,
            };
            return Err(Error::new(kind, format!("{} {path} answered {status}", self.label)));
        }
        if bytes.len() > MAX_BODY {
            return Err(Error::new(
                ErrorKind::Provider,
                format!("{} {path} answered more than {MAX_BODY} bytes", self.label),
            ));
        }
        serde_json::from_slice(&bytes).map_err(|error| {
            Error::new(
                ErrorKind::Provider,
                format!("{} {path} answered something unexpected", self.label),
            )
            .with_source(error)
        })
    }

    /// The chat model for `name` on this server, through the `OpenAI` client.
    pub(crate) fn model(&self, name: &str, egress: Arc<EgressPolicy>) -> seshat_core_types::Result<OpenAiModel> {
        let mut config = OpenAiConfig::new(format!("{}/v1", self.url), name).with_egress(egress);
        if let Some(key) = &self.api_key {
            config = config.with_api_key(key);
        }
        OpenAiModel::new(config)
    }
}
