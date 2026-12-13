//! What the HTTP providers share: connecting with retries, reading a server-sent event stream with an idle timeout and
//! cancellation, and turning error bodies into messages. A provider brings its request body and a [`Decoder`].

pub(crate) mod sse;

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use futures_util::{StreamExt, stream};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, RETRY_AFTER};
use seshat_core_egress::{EgressClient, EgressPolicy, SendError};
use seshat_core_types::{Error, ErrorKind, Event};

use crate::{CancellationToken, EventStream};
use sse::{SseDecoder, SseItem};

/// When and how often a failed request is sent again.
///
/// Only a request that has not started streaming is retried: on a connection failure, or on status 408, 429, 500,
/// 502, 503, 504 or 529.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetryPolicy {
    /// Retries after the first attempt; 0 disables retrying.
    pub max_retries: u32,
    /// The wait before the first retry; it doubles each time.
    pub initial_delay: Duration,
    /// The longest wait, also the cap on a server's `Retry-After`.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
        }
    }
}

impl RetryPolicy {
    /// No retry at all.
    #[must_use]
    pub fn none() -> Self {
        Self {
            max_retries: 0,
            ..Self::default()
        }
    }

    /// The wait before retry number `retry` (0 for the first).
    fn delay(&self, retry: u32) -> Duration {
        let factor = 2u32.saturating_pow(retry);
        self.initial_delay.saturating_mul(factor).min(self.max_delay)
    }
}

/// Turns the `data:` payloads of one provider's stream into events.
pub(crate) trait Decoder: Send + 'static {
    /// Decodes one payload into `out`. Returns `true` when it finished the message (its `MessageFinished` is in
    /// `out`): the rest of the stream is ignored.
    fn push(&mut self, payload: &str, out: &mut Vec<Event>) -> seshat_core_types::Result<bool>;

    /// The stream ended, by `[DONE]` (`saw_done`) or by the end of the body, before the message was finished.
    fn finish(&mut self, saw_done: bool, out: &mut Vec<Event>) -> seshat_core_types::Result<()>;
}

/// How to reach one endpoint: built once per model, cloned into each call.
#[derive(Clone)]
pub(crate) struct Transport {
    client: EgressClient,
    url: String,
    headers: HeaderMap,
    retry: RetryPolicy,
    idle_timeout: Duration,
}

/// The settings a provider gives to build its [`Transport`].
pub(crate) struct TransportConfig<'a> {
    pub(crate) url: String,
    /// Headers of the provider (authentication, version), already checked.
    pub(crate) provider_headers: Vec<(HeaderName, HeaderValue)>,
    /// Headers of the user, checked here.
    pub(crate) extra_headers: &'a [(String, String)],
    pub(crate) retry: RetryPolicy,
    pub(crate) connect_timeout: Duration,
    pub(crate) idle_timeout: Duration,
    /// Where requests may go.
    pub(crate) egress: Arc<EgressPolicy>,
}

impl Transport {
    /// Builds the client and the headers sent with every call.
    pub(crate) fn new(config: TransportConfig<'_>) -> seshat_core_types::Result<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        for (name, value) in config.provider_headers {
            headers.insert(name, value);
        }
        for (name, value) in config.extra_headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| invalid(format!("`{name}` is not a valid header name")).with_source(error))?;
            headers.insert(name, header_value(value, "a header value")?);
        }
        let client = EgressClient::new(config.egress, config.connect_timeout).map_err(|error| {
            Error::new(ErrorKind::Provider, "the HTTP client could not be built").with_source(error)
        })?;
        Ok(Self {
            client,
            url: config.url,
            headers,
            retry: config.retry,
            idle_timeout: config.idle_timeout,
        })
    }

    /// A copy that also sends `name: value`, for a header that changes between calls (a refreshed token).
    #[cfg(feature = "codex")]
    pub(crate) fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// The endpoint, for `Debug` output (the headers hold secrets and are never printed).
    #[cfg(any(feature = "openai", feature = "anthropic", feature = "gemini"))]
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// Starts one call: sends `body`, then decodes the answer with `decoder`.
    pub(crate) fn stream<D: Decoder>(&self, body: Bytes, decoder: D, cancel: CancellationToken) -> EventStream {
        let reader = Reader {
            transport: self.clone(),
            body,
            cancel,
            response: None,
            sse: SseDecoder::default(),
            decoder,
            pending: VecDeque::new(),
            ended: false,
        };
        Box::pin(stream::unfold(Some(reader), |reader| async move {
            let mut reader = reader?;
            match reader.next().await? {
                Ok(event) => Some((Ok(event), Some(reader))),
                Err(error) => Some((Err(error), None)),
            }
        }))
    }
}

/// A stream that yields one error and ends: for a request that cannot even be sent.
pub(crate) fn failed(error: Error) -> EventStream {
    Box::pin(stream::iter([Err(error)]))
}

type BodyStream = Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>;

/// One call: connects, then decodes the stream into events.
struct Reader<D> {
    transport: Transport,
    body: Bytes,
    cancel: CancellationToken,
    response: Option<BodyStream>,
    sse: SseDecoder,
    decoder: D,
    pending: VecDeque<Event>,
    ended: bool,
}

impl<D: Decoder> Reader<D> {
    /// The next event, the error that ends the stream, or `None` once the message is finished.
    async fn next(&mut self) -> Option<seshat_core_types::Result<Event>> {
        let mut items = Vec::new();
        let mut events = Vec::new();
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(Ok(event));
            }
            if self.ended {
                return None;
            }
            if self.cancel.is_cancelled() {
                return Some(Err(Error::cancelled()));
            }
            let Some(response) = self.response.as_mut() else {
                match self.transport.connect(&self.body, &self.cancel).await {
                    Ok(response) => self.response = Some(response),
                    Err(error) => return Some(Err(error)),
                }
                continue;
            };
            let chunk = tokio::select! {
                () = self.cancel.cancelled() => return Some(Err(Error::cancelled())),
                chunk = tokio::time::timeout(self.transport.idle_timeout, response.next()) => chunk,
            };
            let at_end = match chunk {
                Err(_) => return Some(Err(self.transport.silence())),
                Ok(Some(Err(error))) => {
                    return Some(Err(
                        Error::new(ErrorKind::Unavailable, "the stream broke").with_source(error)
                    ));
                }
                Ok(Some(Ok(bytes))) => {
                    self.sse.push(&bytes, &mut items);
                    false
                }
                Ok(None) => {
                    self.sse.finish(&mut items);
                    true
                }
            };
            if let Err(error) = self.handle(&mut items, at_end, &mut events) {
                return Some(Err(error));
            }
            self.pending.extend(events.drain(..));
        }
    }

    fn handle(
        &mut self,
        items: &mut Vec<SseItem>,
        at_end: bool,
        events: &mut Vec<Event>,
    ) -> seshat_core_types::Result<()> {
        for item in items.drain(..) {
            match item {
                SseItem::Data(payload) => {
                    if self.decoder.push(&payload, events)? {
                        self.ended = true;
                        return Ok(());
                    }
                }
                SseItem::Done => {
                    // Anything after `[DONE]` is ignored.
                    self.ended = true;
                    return self.decoder.finish(true, events);
                }
            }
        }
        if at_end {
            self.ended = true;
            return self.decoder.finish(false, events);
        }
        Ok(())
    }
}

/// The network side of a call. It holds no part of the response, so its futures stay `Send`.
impl Transport {
    /// Sends the request until it starts streaming, retrying what can be retried.
    async fn connect(&self, body: &Bytes, cancel: &CancellationToken) -> seshat_core_types::Result<BodyStream> {
        let mut retry = 0;
        loop {
            let send = self
                .client
                .post(&self.url)
                .headers(self.headers.clone())
                .body(body.clone())
                .send();
            let response = tokio::select! {
                () = cancel.cancelled() => return Err(Error::cancelled()),
                response = tokio::time::timeout(self.idle_timeout, send) => response,
            };
            let (failure, retry_after) = match response {
                Err(_) => (self.silence(), None),
                Ok(Ok(response)) if response.status().is_success() => return Ok(Box::pin(response.bytes_stream())),
                Ok(Ok(response)) => {
                    let status = response.status();
                    let retry_after = retry_after(response.headers());
                    let failure = self.status_error(response, cancel).await?;
                    // A spent quota is not a passing failure: asking again a few seconds later gets the same answer.
                    if !is_retryable(status) || failure.kind() == ErrorKind::Limit {
                        return Err(failure);
                    }
                    (failure, retry_after)
                }
                Ok(Err(SendError::Denied(error))) => return Err(error),
                Ok(Err(SendError::Http(error))) => {
                    let retryable = error.is_connect() || error.is_timeout() || error.is_request();
                    let kind = if retryable {
                        ErrorKind::Unavailable
                    } else {
                        ErrorKind::Provider
                    };
                    let failure = Error::new(kind, "the request could not be sent").with_source(error);
                    if !retryable {
                        return Err(failure);
                    }
                    (failure, None)
                }
                Ok(Err(other)) => return Err(Error::new(ErrorKind::Provider, other.to_string())),
            };
            if retry >= self.retry.max_retries {
                // It was tried again and again: a caller that retries too would only add its waits to these.
                return Err(if self.retry.max_retries > 0 {
                    failure.already_retried()
                } else {
                    failure
                });
            }
            let delay = retry_after.map_or_else(|| self.retry.delay(retry), |wait| wait.min(self.retry.max_delay));
            tokio::select! {
                () = cancel.cancelled() => return Err(Error::cancelled()),
                () = tokio::time::sleep(delay) => {}
            }
            retry += 1;
        }
    }

    /// The error for a failed status, with the message the server gave.
    async fn status_error(
        &self,
        response: reqwest::Response,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<Error> {
        let status = response.status();
        let body = tokio::select! {
            () = cancel.cancelled() => return Err(Error::cancelled()),
            body = tokio::time::timeout(self.idle_timeout, response.text()) => body,
        };
        let body = match body {
            Ok(Ok(body)) => body,
            _ => String::new(),
        };
        let code = body_code(&body);
        let message = body_message(&body);
        let kind = classify(Some(status.as_u16()), code.as_deref(), &message);
        Ok(Error::new(kind, format!("HTTP {status}: {message}")))
    }

    fn silence(&self) -> Error {
        Error::new(
            ErrorKind::Unavailable,
            format!("the server sent nothing for {} s", self.idle_timeout.as_secs()),
        )
    }
}

fn is_retryable(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504 | 529)
}

/// A `Retry-After` in seconds. The date form is ignored: the backoff applies.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers.get(RETRY_AFTER)?.to_str().ok()?.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(seconds))
}

/// The message in an error body (`{"error": {"message": ..}}`, `{"error": ".."}`, `{"message": ..}`), or the start of
/// the body itself.
fn body_message(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(error) = value.get("error") {
            return error_message(error);
        }
        if let Some(serde_json::Value::String(message)) = value.get("message") {
            return message.clone();
        }
    }
    let body = body.trim();
    if body.is_empty() {
        return "(no body)".to_owned();
    }
    body.chars().take(500).collect()
}

/// What providers say when a request is longer than the model's window. There is no common code for it, so the
/// message is matched (the list of the Go runtime).
const CONTEXT_TOO_LONG: &[&str] = &[
    "context length",
    "context_length",
    "maximum context",
    "context window",
    "too many tokens",
    "prompt is too long",
    "prompt too long",
    "input is too long",
    "exceeds the model",
    "exceeds max length",
    "exceeds the max length",
    "exceeds maximum length",
    "request too large",
    "reduce the length",
];

/// What providers say when a policy blocked the request.
const REFUSED: &[&str] = &[
    "content policy",
    "content_policy",
    "content filter",
    "content_filter",
    "safety system",
];

/// Words of a refusal that says the account has used what it is allowed (a day's free requests, its credits), as opposed to
/// one that says "too fast": waiting a few seconds does not help.
const SPENT_QUOTA: &[&str] = &[
    "per-day",
    "per day",
    "daily limit",
    "insufficient_quota",
    "insufficient credits",
    "insufficient balance",
    "exceeded your current quota",
    "quota exceeded",
    "out of credits",
    "credits to unlock",
];

/// The kind of a provider failure, from its HTTP status (if any), its error code or type (if any), and its message.
pub(crate) fn classify(status: Option<u16>, code: Option<&str>, message: &str) -> ErrorKind {
    // A spent quota says so in its message or its code, on a 429 or a 402 (or in a stream's error, which has no status).
    if matches!(status, None | Some(402 | 429))
        && (code.is_some_and(|code| code.eq_ignore_ascii_case("insufficient_quota"))
            || SPENT_QUOTA
                .iter()
                .any(|phrase| message.to_ascii_lowercase().contains(phrase)))
    {
        return ErrorKind::Limit;
    }
    if status == Some(402) {
        return ErrorKind::Limit;
    }
    match code.map(str::to_ascii_lowercase).as_deref() {
        Some("overloaded_error" | "rate_limit_error" | "rate_limit_exceeded" | "server_error" | "api_error") => {
            return ErrorKind::Unavailable;
        }
        Some("authentication_error" | "permission_error" | "invalid_api_key") => return ErrorKind::Auth,
        Some("context_length_exceeded" | "request_too_large") => return ErrorKind::ContextTooLong,
        Some("content_filter" | "content_policy_violation") => return ErrorKind::Refused,
        _ => {}
    }
    match status {
        Some(401 | 403) => return ErrorKind::Auth,
        Some(413) => return ErrorKind::ContextTooLong,
        Some(408 | 429 | 500..=599) => return ErrorKind::Unavailable,
        _ => {}
    }
    let message = message.to_ascii_lowercase();
    if CONTEXT_TOO_LONG.iter().any(|phrase| message.contains(phrase)) {
        ErrorKind::ContextTooLong
    } else if REFUSED.iter().any(|phrase| message.contains(phrase)) {
        ErrorKind::Refused
    } else {
        ErrorKind::Provider
    }
}

/// The error an `error` value of a stream stands for, classified by its type or code and its message.
#[cfg(any(feature = "openai", feature = "anthropic", feature = "gemini"))]
pub(crate) fn stream_error(error: &serde_json::Value) -> Error {
    let message = error_message(error);
    Error::new(classify(None, error_code(error).as_deref(), &message), message)
}

/// The `type` or `code` of an `error` value (`{"type": ..}` or `{"code": ..}`).
fn error_code(error: &serde_json::Value) -> Option<String> {
    ["type", "code"]
        .iter()
        .find_map(|field| error.get(field).and_then(serde_json::Value::as_str))
        .map(str::to_owned)
}

/// The code of an error body, if it has one.
fn body_code(body: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value.get("error").and_then(error_code))
}

/// The message of an `error` value: `{"message": ..}`, a plain string, or the JSON itself.
pub(crate) fn error_message(error: &serde_json::Value) -> String {
    use serde_json::Value;
    match error {
        Value::String(message) => message.clone(),
        Value::Object(fields) => match fields.get("message") {
            Some(Value::String(message)) => message.clone(),
            _ => error.to_string(),
        },
        _ => error.to_string(),
    }
}

/// Empty arguments are `{}`. Arguments that do not parse are kept as a JSON string: the tool layer rejects them and
/// the model is told why, instead of the whole call failing.
#[cfg(any(feature = "openai", feature = "anthropic", feature = "codex"))]
pub(crate) fn parse_arguments(arguments: &str) -> serde_json::Value {
    if arguments.trim().is_empty() {
        return serde_json::Value::Object(serde_json::Map::new());
    }
    serde_json::from_str(arguments).unwrap_or_else(|_| serde_json::Value::String(arguments.to_owned()))
}

/// A header value, with `what` naming it in the error.
pub(crate) fn header_value(value: &str, what: &str) -> seshat_core_types::Result<HeaderValue> {
    HeaderValue::from_str(value)
        .map_err(|error| invalid(format!("{what} is not a valid header value")).with_source(error))
}

/// A secret header value: never printed by `HeaderMap`'s `Debug`.
pub(crate) fn secret_header_value(value: &str, what: &str) -> seshat_core_types::Result<HeaderValue> {
    let mut value = header_value(value, what)?;
    value.set_sensitive(true);
    Ok(value)
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, message)
}

/// The JSON body of a request, or the stream that reports why it could not be encoded.
pub(crate) fn encode(body: &impl serde::Serialize) -> Result<Bytes, EventStream> {
    serde_json::to_vec(body)
        .map(Bytes::from)
        .map_err(|error| failed(invalid("the request could not be encoded as JSON").with_source(error)))
}

/// Decodes a whole stream fed `piece` bytes at a time, the way [`Reader`] does: for the decoders' tests.
#[cfg(test)]
pub(crate) fn decode_all<D: Decoder>(
    mut decoder: D,
    stream: &str,
    piece: usize,
) -> seshat_core_types::Result<Vec<Event>> {
    let mut sse = SseDecoder::default();
    let mut items = Vec::new();
    let mut events = Vec::new();
    for bytes in stream.as_bytes().chunks(piece) {
        sse.push(bytes, &mut items);
    }
    sse.finish(&mut items);
    for item in items {
        match item {
            SseItem::Data(payload) => {
                if decoder.push(&payload, &mut events)? {
                    return Ok(events);
                }
            }
            SseItem::Done => {
                decoder.finish(true, &mut events)?;
                return Ok(events);
            }
        }
    }
    decoder.finish(false, &mut events)?;
    Ok(events)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{RetryPolicy, body_message};

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let policy = RetryPolicy::default();
        let delays: Vec<_> = (0..7).map(|retry| policy.delay(retry).as_secs()).collect();
        assert_eq!(delays, [1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(policy.delay(u32::MAX), Duration::from_secs(30));
    }

    #[test]
    fn failures_are_classified() {
        use seshat_core_types::ErrorKind::{Auth, ContextTooLong, Provider, Refused, Unavailable};
        for (status, code, message, kind) in [
            (Some(401), None, "invalid x-api-key", Auth),
            (Some(403), None, "forbidden", Auth),
            (Some(429), None, "slow down", Unavailable),
            (Some(503), None, "", Unavailable),
            (Some(529), Some("overloaded_error"), "Overloaded", Unavailable),
            (Some(413), None, "", ContextTooLong),
            (
                Some(400),
                Some("invalid_request_error"),
                "prompt is too long: 210000 tokens > 200000 maximum",
                ContextTooLong,
            ),
            (
                Some(400),
                Some("context_length_exceeded"),
                "This model's maximum context length is 128000 tokens",
                ContextTooLong,
            ),
            (
                Some(400),
                None,
                "Your request was rejected by the safety system",
                Refused,
            ),
            (Some(400), Some("content_policy_violation"), "no", Refused),
            // Z.AI's way of saying it (the acceptance run of phase 18 met it on the fallback model).
            (Some(400), None, "Prompt exceeds max length", ContextTooLong),
            (Some(400), None, "unknown model `x`", Provider),
            (None, Some("rate_limit_error"), "too fast", Unavailable),
            (None, Some("authentication_error"), "bad key", Auth),
            (None, None, "something odd", Provider),
        ] {
            assert_eq!(
                super::classify(status, code, message),
                kind,
                "{status:?} {code:?} {message}"
            );
        }
    }

    #[test]
    fn error_bodies() {
        assert_eq!(
            body_message(r#"{"error":{"message":"bad model","type":"invalid_request_error"}}"#),
            "bad model"
        );
        assert_eq!(
            body_message(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#),
            "Overloaded"
        );
        assert_eq!(body_message(r#"{"error":"nope"}"#), "nope");
        assert_eq!(body_message(r#"{"message":"slow down"}"#), "slow down");
        assert_eq!(body_message("  \n"), "(no body)");
        assert_eq!(body_message(&"x".repeat(900)).len(), 500);
    }
}
