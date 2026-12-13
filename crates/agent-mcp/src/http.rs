//! A server reached over Streamable HTTP: each message is a POST, answered with JSON or an SSE stream; a standing
//! GET stream carries what the server sends by itself, and the session is ended with a DELETE when the transport
//! goes.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use seshat_core_egress::{EgressClient, EgressPolicy, SendError};
use seshat_core_types::{Error, ErrorKind};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::transport::{Transport, TransportFuture};

const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";
/// Standing streams that end or fail this many times in a row without bringing a message are not opened again.
const LISTEN_FAILURES: u32 = 3;
/// The wait before a standing stream is opened again.
const LISTEN_PAUSE: Duration = Duration::from_secs(1);
/// The longest the closing DELETE may take.
const DELETE_TIMEOUT: Duration = Duration::from_secs(5);

/// The future [`HeaderSource::headers`] returns.
pub type HeaderFuture<'a> = Pin<Box<dyn Future<Output = seshat_core_types::Result<Vec<(String, String)>>> + Send + 'a>>;

/// Headers asked anew before each request: for a credential that changes while the connection lives, such as a token
/// that is renewed. Its `Debug` must show no secret.
pub trait HeaderSource: Send + Sync + std::fmt::Debug {
    /// The headers to send now. An error fails the request, with its words.
    fn headers(&self) -> HeaderFuture<'_>;
}

/// Where the server is.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct HttpConfig {
    /// The MCP endpoint.
    pub url: String,
    /// Headers sent with every request, such as `Authorization`. Never logged.
    pub headers: Vec<(String, String)>,
    /// More headers, asked before each request; one of the same name replaces a fixed one.
    pub header_source: Option<Arc<dyn HeaderSource>>,
    /// The longest a connection may take to open. Default: 10 s.
    pub connect_timeout: Duration,
    /// Where requests may go. Default: anywhere.
    pub egress: Arc<EgressPolicy>,
}

impl HttpConfig {
    /// The endpoint `url`.
    #[must_use]
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: Vec::new(),
            header_source: None,
            connect_timeout: Duration::from_secs(10),
            egress: Arc::new(EgressPolicy::default()),
        }
    }

    /// Sets where requests may go, usually the policy the host's model providers share.
    #[must_use]
    pub fn with_egress(mut self, policy: Arc<EgressPolicy>) -> Self {
        self.egress = policy;
        self
    }

    /// Adds a header.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Asks `source` for headers before each request.
    #[must_use]
    pub fn with_header_source(mut self, source: Arc<dyn HeaderSource>) -> Self {
        self.header_source = Some(source);
        self
    }
}

/// Puts the header `name: value` in `headers`, marked as sensitive: it is never shown.
fn insert(headers: &mut HeaderMap, name: &str, value: &str) -> seshat_core_types::Result<()> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| Error::new(ErrorKind::InvalidInput, format!("`{name}` is not a valid header name")))?;
    let mut value = HeaderValue::from_str(value).map_err(|_| {
        Error::new(
            ErrorKind::InvalidInput,
            format!("the header `{name}` has an invalid value"),
        )
    })?;
    value.set_sensitive(true);
    headers.insert(name, value);
    Ok(())
}

/// The headers of one request: the fixed ones, then what the source gives now.
#[derive(Clone, Debug)]
struct Headers {
    fixed: HeaderMap,
    source: Option<Arc<dyn HeaderSource>>,
}

impl Headers {
    async fn now(&self) -> seshat_core_types::Result<HeaderMap> {
        let mut headers = self.fixed.clone();
        if let Some(source) = &self.source {
            for (name, value) in source.headers().await? {
                insert(&mut headers, &name, &value)?;
            }
        }
        Ok(headers)
    }
}

/// One HTTP session with a server. Once the session is open, a standing GET stream brings the messages the server
/// sends by itself (a server that offers none answers 405 and is not asked again); when the transport is dropped, the
/// session is ended with a DELETE.
#[derive(Debug)]
pub struct HttpTransport {
    http: EgressClient,
    url: String,
    headers: Headers,
    state: Mutex<State>,
    received: tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>,
    /// Stops the standing stream.
    stop: CancellationToken,
}

#[derive(Debug)]
struct State {
    session: Option<String>,
    version: Option<String>,
    /// Taken when the session ends, which closes the connection for the client.
    sender: Option<mpsc::UnboundedSender<Value>>,
}

impl HttpTransport {
    /// A transport to `config.url`; nothing is sent yet.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidInput`] for a header that is not valid HTTP, or a client that cannot be built.
    pub fn new(config: &HttpConfig) -> seshat_core_types::Result<Self> {
        let mut fixed = HeaderMap::new();
        for (name, value) in &config.headers {
            insert(&mut fixed, name, value)?;
        }
        let http = EgressClient::new(Arc::clone(&config.egress), config.connect_timeout)
            .map_err(|error| Error::new(ErrorKind::InvalidInput, format!("no HTTP client: {}", error.message())))?;
        let (sender, received) = mpsc::unbounded_channel();
        Ok(Self {
            http,
            url: config.url.clone(),
            headers: Headers {
                fixed,
                source: config.header_source.clone(),
            },
            state: Mutex::new(State {
                session: None,
                version: None,
                sender: Some(sender),
            }),
            received: tokio::sync::Mutex::new(received),
            stop: CancellationToken::new(),
        })
    }

    /// Opens the standing GET stream of the session, in the background, when there is a session and a runtime.
    fn listen(&self) {
        let (Some(session), Some(sender)) = ({
            let state = self.state();
            (state.session.clone(), state.sender.clone())
        }) else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let version = self.state().version.clone();
        let request = Listen {
            http: self.http.clone(),
            url: self.url.clone(),
            headers: self.headers.clone(),
            session,
            version,
        };
        runtime.spawn(request.run(sender, self.stop.clone()));
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Each message of a JSON body: one object, or a batch.
    fn deliver_json(&self, body: &[u8]) {
        if let Some(sender) = &self.state().sender {
            deliver_json(sender, body);
        }
    }

    async fn post(&self, message: Value) -> seshat_core_types::Result<()> {
        let headers = self.headers.now().await?;
        let mut request = self
            .http
            .post(&self.url)
            .headers(headers)
            .header(ACCEPT, HeaderValue::from_static("application/json, text/event-stream"))
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .body(message.to_string());
        {
            let state = self.state();
            for (name, value) in [(SESSION, &state.session), (VERSION, &state.version)] {
                if let Some(value) = value.as_deref().and_then(|value| HeaderValue::from_str(value).ok()) {
                    request = request.header(HeaderName::from_static(name), value);
                }
            }
        }
        let response = request.send().await.map_err(|error| match error {
            SendError::Denied(error) => error,
            other => Error::new(
                ErrorKind::Unavailable,
                format!("the MCP server could not be reached: {other}"),
            ),
        })?;
        if let Some(session) = response.headers().get(SESSION).and_then(|value| value.to_str().ok()) {
            self.state().session = Some(session.to_owned());
        }
        let status = response.status();
        if status == StatusCode::NOT_FOUND && self.state().session.is_some() {
            // The session is gone: the connection is over, the server is connected again on the next call.
            self.state().sender = None;
            return Err(crate::closed("the MCP server ended the session"));
        }
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(Error::new(
                ErrorKind::Auth,
                format!("the MCP server refused the credentials ({status})"),
            ));
        }
        if !status.is_success() {
            return Err(Error::new(
                ErrorKind::Unavailable,
                format!("the MCP server answered {status}"),
            ));
        }
        let event_stream = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|kind| kind.starts_with("text/event-stream"));
        if event_stream {
            let mut events = Sse::default();
            let mut body = response.bytes_stream();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.map_err(|error| crate::closed(&format!("the MCP stream broke: {error}")))?;
                for data in events.push(&chunk) {
                    self.deliver_json(data.as_bytes());
                }
            }
        } else if status != StatusCode::ACCEPTED {
            let body = response
                .bytes()
                .await
                .map_err(|error| crate::closed(&format!("the MCP answer broke: {error}")))?;
            self.deliver_json(&body);
        }
        Ok(())
    }
}

impl Transport for HttpTransport {
    fn send(&self, message: Value) -> TransportFuture<'_, ()> {
        Box::pin(self.post(message))
    }

    fn receive(&self) -> TransportFuture<'_, Option<Value>> {
        Box::pin(async move { Ok(self.received.lock().await.recv().await) })
    }

    fn negotiated(&self, version: &str) {
        self.state().version = Some(version.to_owned());
        self.listen();
    }

    fn is_closed(&self) -> bool {
        self.state().sender.is_none()
    }
}

impl Drop for HttpTransport {
    /// Stops the standing stream and ends the session with a DELETE, in the background: a drop cannot wait. A
    /// process that exits at once may not send it; the server then forgets the session on its own.
    fn drop(&mut self) {
        self.stop.cancel();
        let session = self.state().session.clone();
        let (Some(session), Ok(runtime)) = (session, tokio::runtime::Handle::try_current()) else {
            return;
        };
        let Ok(value) = HeaderValue::from_str(&session) else {
            return;
        };
        let request = self
            .http
            .request(Method::DELETE, &self.url)
            .header(HeaderName::from_static(SESSION), value)
            .timeout(DELETE_TIMEOUT);
        let headers = self.headers.clone();
        runtime.spawn(async move {
            // With no headers to be had, the server forgets the session on its own. A server that keeps sessions
            // forever answers 405: nothing to do either way.
            if let Ok(headers) = headers.now().await {
                let _ = request.headers(headers).send().await;
            }
        });
    }
}

/// Each message of a JSON body, one object or a batch, to `sender`.
fn deliver_json(sender: &mpsc::UnboundedSender<Value>, body: &[u8]) {
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(messages)) => messages.into_iter().for_each(|message| {
            let _ = sender.send(message);
        }),
        Ok(message @ Value::Object(_)) => {
            let _ = sender.send(message);
        }
        _ => {}
    }
}

/// The standing GET stream of one session.
struct Listen {
    http: EgressClient,
    url: String,
    headers: Headers,
    session: String,
    version: Option<String>,
}

impl Listen {
    /// Reads the stream into `sender`, opening it again when it ends, until `stop`, the client goes, the server says
    /// it offers none (or the session is over), or it fails [`LISTEN_FAILURES`] times in a row.
    async fn run(self, sender: mpsc::UnboundedSender<Value>, stop: CancellationToken) {
        let mut failures = 0;
        while failures < LISTEN_FAILURES && !stop.is_cancelled() && !sender.is_closed() {
            let headers = tokio::select! {
                () = stop.cancelled() => return,
                headers = self.headers.now() => headers,
            };
            // No headers to be had (a connection that ended): the stream is not opened without them, and the next
            // request says why.
            let Ok(headers) = headers else { return };
            let mut request = self
                .http
                .get(&self.url)
                .headers(headers)
                .header(ACCEPT, HeaderValue::from_static("text/event-stream"));
            for (name, value) in [(SESSION, Some(&self.session)), (VERSION, self.version.as_ref())] {
                if let Some(value) = value.and_then(|value| HeaderValue::from_str(value).ok()) {
                    request = request.header(HeaderName::from_static(name), value);
                }
            }
            let response = tokio::select! {
                () = stop.cancelled() => return,
                response = request.send() => response,
            };
            let mut brought = false;
            match response {
                Ok(response) if response.status().is_success() => {
                    let mut events = Sse::default();
                    let mut body = response.bytes_stream();
                    loop {
                        let chunk = tokio::select! {
                            () = stop.cancelled() => return,
                            chunk = body.next() => chunk,
                        };
                        let Some(Ok(chunk)) = chunk else { break };
                        for data in events.push(&chunk) {
                            brought = true;
                            deliver_json(&sender, data.as_bytes());
                        }
                    }
                }
                // 405: no standing stream offered; 404: the session is over; any other answer is not a stream.
                Ok(_) => return,
                Err(_) => {}
            }
            failures = if brought { 0 } else { failures + 1 };
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(LISTEN_PAUSE) => {}
            }
        }
    }
}

/// Server-sent events cut from a byte stream: the `data` of each event.
#[derive(Default)]
struct Sse {
    buffer: String,
}

impl Sse {
    fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buffer
            .push_str(&String::from_utf8_lossy(chunk).replace("\r\n", "\n"));
        let mut events = Vec::new();
        while let Some(end) = self.buffer.find("\n\n") {
            let event: String = self.buffer.drain(..end + 2).collect();
            let data: Vec<&str> = event
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(|data| data.strip_prefix(' ').unwrap_or(data))
                .collect();
            if !data.is_empty() {
                events.push(data.join("\n"));
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::Sse;

    #[test]
    fn events_are_cut_across_chunks() {
        let mut sse = Sse::default();
        assert!(sse.push(b"event: message\r\ndata: {\"a\"").is_empty());
        assert_eq!(
            sse.push(b":1}\r\n\r\n: comment\n\ndata: x\ndata: y\n\n"),
            ["{\"a\":1}", "x\ny"]
        );
    }
}
