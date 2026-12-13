//! The `WebDriver BiDi` connection (Firefox, 14.10c): commands and their answers by id, events by the browsing context
//! (page) they belong to. The same shape as [`super::cdp`], for the other protocol.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// The most events of one page waiting to be handled; past that the page is given up.
const EVENTS: usize = 1024;

/// A `WebDriver BiDi` connection: commands and their answers by id, events by the browsing context they name. Cheap to
/// clone.
#[derive(Clone)]
pub(crate) struct Bidi {
    shared: Arc<Shared>,
}

type Answer = oneshot::Sender<Result<Value, String>>;
type Events = mpsc::Sender<(String, Value)>;

struct Shared {
    out: mpsc::Sender<String>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, Answer>>,
    contexts: Mutex<HashMap<String, Events>>,
    /// A frame's browsing context to its tab's: a frame's requests are its page's.
    tops: Mutex<HashMap<String, String>>,
}

impl Shared {
    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Answer>> {
        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn contexts(&self) -> std::sync::MutexGuard<'_, HashMap<String, Events>> {
        self.contexts.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn tops(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.tops.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Bidi {
    /// Connects to the browser's `BiDi` server (`ws://host:port`) and starts a session.
    pub(crate) async fn connect(address: &str) -> Result<Self, String> {
        let (socket, _) = tokio_tungstenite::connect_async(format!("{address}/session"))
            .await
            .map_err(|error| format!("the browser's WebDriver BiDi port could not be reached: {error}"))?;
        let (mut sink, mut stream) = socket.split();
        let (out, mut queue) = mpsc::channel::<String>(256);
        let shared = Arc::new(Shared {
            out,
            next: AtomicU64::new(1),
            pending: Mutex::default(),
            contexts: Mutex::default(),
            tops: Mutex::default(),
        });
        tokio::spawn(async move {
            while let Some(text) = queue.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let reader = Arc::downgrade(&shared);
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let Message::Text(text) = message else { continue };
                let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                    continue;
                };
                let Some(shared) = reader.upgrade() else { return };
                dispatch(&shared, &value);
            }
            // The browser is gone: every waiting call ends, every page's events end.
            if let Some(shared) = reader.upgrade() {
                shared.pending().clear();
                shared.contexts().clear();
            }
        });
        let bidi = Self { shared };
        bidi.call("session.new", json!({"capabilities": {}})).await?;
        // Every frame made, so its events reach its tab.
        bidi.call(
            "session.subscribe",
            json!({"events": ["browsingContext.contextCreated", "browsingContext.contextDestroyed"]}),
        )
        .await?;
        Ok(bidi)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.shared.out.is_closed()
    }

    /// Sends a command and waits for its answer.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        let command = json!({"id": id, "method": method, "params": params});
        let (answer, answered) = oneshot::channel();
        self.shared.pending().insert(id, answer);
        if self.shared.out.send(command.to_string()).await.is_err() {
            self.shared.pending().remove(&id);
            return Err("the browser is gone".to_owned());
        }
        answered
            .await
            .map_err(|_| "the browser is gone".to_owned())?
            .map_err(|problem| format!("the browser refused `{method}`: {problem}"))
    }

    /// The events of one browsing context, until the [`Subscription`] is dropped.
    pub(crate) fn subscribe(&self, context: &str) -> Subscription {
        let (sender, events) = mpsc::channel(EVENTS);
        self.shared.contexts().insert(context.to_owned(), sender);
        Subscription {
            shared: Arc::clone(&self.shared),
            context: context.to_owned(),
            events,
        }
    }
}

fn dispatch(shared: &Shared, value: &Value) {
    if let Some(id) = value["id"].as_u64() {
        let answer = shared.pending().remove(&id);
        if let Some(answer) = answer {
            let result = if value["type"] == "error" {
                Err(format!(
                    "{} ({})",
                    value["message"].as_str().unwrap_or("an error"),
                    value["error"].as_str().unwrap_or("error")
                ))
            } else {
                Ok(value.get("result").cloned().unwrap_or(Value::Null))
            };
            let _ = answer.send(result);
        }
        return;
    }
    let Some(method) = value["method"].as_str() else { return };
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    let Some(context) = params["context"].as_str().map(str::to_owned) else {
        return;
    };
    match method {
        "browsingContext.contextCreated" => {
            if let Some(parent) = params["parent"].as_str() {
                let mut tops = shared.tops();
                let top = tops.get(parent).cloned().unwrap_or_else(|| parent.to_owned());
                tops.insert(context, top);
            }
            return;
        }
        "browsingContext.contextDestroyed" => {
            shared.tops().remove(&context);
        }
        _ => {}
    }
    let context = shared.tops().get(&context).cloned().unwrap_or(context);
    let mut contexts = shared.contexts();
    if let Some(events) = contexts.get(&context)
        && events.try_send((method.to_owned(), params)).is_err()
    {
        // Too many events waiting: the page is given up rather than the connection stalled.
        contexts.remove(&context);
    }
}

/// One browsing context's events.
pub(crate) struct Subscription {
    shared: Arc<Shared>,
    context: String,
    events: mpsc::Receiver<(String, Value)>,
}

impl Subscription {
    pub(crate) async fn recv(&mut self) -> Option<(String, Value)> {
        self.events.recv().await
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.shared.contexts().remove(&self.context);
    }
}

/// A value a `BiDi` script gives back (`{"type": "string", "value": "..."}`, lists and objects of such values), as plain
/// JSON, as `DevTools` gives it with `returnByValue`.
pub(crate) fn plain(remote: &Value) -> Value {
    match remote["type"].as_str().unwrap_or("") {
        "string" | "boolean" => remote["value"].clone(),
        "number" => match &remote["value"] {
            Value::Number(number) => Value::Number(number.clone()),
            // NaN, Infinity, -0: not JSON.
            _ => Value::Null,
        },
        "array" | "set" => Value::Array(
            remote["value"]
                .as_array()
                .map(|items| items.iter().map(plain).collect())
                .unwrap_or_default(),
        ),
        "object" | "map" => {
            let mut object = serde_json::Map::new();
            for pair in remote["value"].as_array().into_iter().flatten() {
                let key = match &pair[0] {
                    Value::String(key) => key.clone(),
                    other => plain(other).as_str().unwrap_or_default().to_owned(),
                };
                object.insert(key, plain(&pair[1]));
            }
            Value::Object(object)
        }
        _ => Value::Null,
    }
}

/// A header as `BiDi` writes it.
pub(crate) fn header(name: &str, value: &str) -> Value {
    json!({"name": name, "value": {"type": "string", "value": value}})
}

/// The text of a `BiDi` header value (`{"type": "string", "value": ...}`, or base64 bytes).
pub(crate) fn header_text(value: &Value) -> Option<String> {
    match value["type"].as_str() {
        Some("string") => value["value"].as_str().map(str::to_owned),
        Some("base64") => {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(value["value"].as_str()?)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
        }
        _ => None,
    }
}

/// A request's kind as `DevTools` names it (what the network presets and the log go by), from a `BiDi` request's
/// `destination` and `initiatorType`.
pub(crate) fn kind(request: &Value) -> &'static str {
    // A WebSocket's handshake comes as an ordinary request (Firefox adds its `Upgrade` header only later, but its
    // `Sec-WebSocket-*` and `Sec-Fetch-Mode: websocket` are there): an answer over HTTP cannot open one, and fetching
    // it would reach the server, so it is always refused, as in Chromium.
    let upgrade = request["headers"].as_array().into_iter().flatten().any(|header| {
        let name = header["name"].as_str().unwrap_or("").to_ascii_lowercase();
        let value = header_text(&header["value"]).unwrap_or_default().to_ascii_lowercase();
        name.starts_with("sec-websocket-")
            || (matches!(name.as_str(), "upgrade" | "sec-fetch-mode") && value == "websocket")
    });
    let url = request["url"].as_str().unwrap_or("");
    if upgrade || url.starts_with("ws://") || url.starts_with("wss://") || request["destination"] == "websocket" {
        return "WebSocket";
    }
    match request["destination"].as_str().unwrap_or("") {
        "document" | "iframe" | "frame" => "Document",
        "style" => "Stylesheet",
        "image" => "Image",
        "font" => "Font",
        "script" | "worker" | "sharedworker" | "serviceworker" => "Script",
        "audio" | "video" => "Media",
        "track" => "TextTrack",
        "manifest" => "Manifest",
        "report" => "CSPViolationReport",
        _ => match request["initiatorType"].as_str().unwrap_or("") {
            "fetch" => "Fetch",
            "xmlhttprequest" => "XHR",
            "beacon" => "Ping",
            _ => "Other",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{header_text, kind, plain};
    use serde_json::json;

    #[test]
    fn script_values_become_plain_json() {
        let remote = json!({"type": "array", "value": [
            {"type": "string", "value": "https://example.test/"},
            {"type": "number", "value": 3},
            {"type": "number", "value": "NaN"},
            {"type": "object", "value": [["a", {"type": "boolean", "value": true}], ["b", {"type": "null"}]]},
            {"type": "undefined"}
        ]});
        assert_eq!(
            plain(&remote),
            json!(["https://example.test/", 3, null, {"a": true, "b": null}, null])
        );
    }

    #[test]
    fn requests_get_the_kinds_the_presets_know() {
        assert_eq!(kind(&json!({"destination": "image"})), "Image");
        assert_eq!(kind(&json!({"destination": "style"})), "Stylesheet");
        assert_eq!(kind(&json!({"destination": "document"})), "Document");
        assert_eq!(kind(&json!({"destination": "", "initiatorType": "fetch"})), "Fetch");
        assert_eq!(kind(&json!({"destination": ""})), "Other");
        let handshake = json!({"url": "http://example.test/socket", "destination": "",
            "headers": [{"name": "Upgrade", "value": {"type": "string", "value": "websocket"}}]});
        assert_eq!(kind(&handshake), "WebSocket", "refused whatever its address");
        assert_eq!(kind(&json!({"url": "wss://example.test/socket"})), "WebSocket");
        let firefox = json!({"url": "http://example.test/socket", "destination": "",
            "headers": [{"name": "Sec-WebSocket-Key", "value": {"type": "string", "value": "abc=="}},
                        {"name": "Sec-Fetch-Mode", "value": {"type": "string", "value": "websocket"}}]});
        assert_eq!(
            kind(&firefox),
            "WebSocket",
            "as Firefox announces it, before its Upgrade header"
        );
        assert_eq!(
            header_text(&json!({"type": "string", "value": "x=1"})).as_deref(),
            Some("x=1")
        );
        assert_eq!(
            header_text(&json!({"type": "base64", "value": "eD0x"})).as_deref(),
            Some("x=1")
        );
    }
}
