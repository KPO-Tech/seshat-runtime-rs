//! One connection to an MCP server: the handshake, requests routed by id, timeouts and cancellation.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_core_types::{Error, ErrorKind};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::transport::Transport;

/// The protocol version asked for at `initialize`.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// The versions this client speaks; a server may answer with any of them.
pub const SUPPORTED_VERSIONS: [&str; 3] = [PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];

/// How a client behaves.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct McpOptions {
    /// The longest one request may take. Default: 60 s.
    pub timeout: Duration,
    /// How many times a server is connected again after its connection closed. Default: 3.
    pub max_restarts: u32,
}

impl Default for McpOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_mins(1),
            max_restarts: 3,
        }
    }
}

impl McpOptions {
    /// Sets the request timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets how many restarts are allowed.
    #[must_use]
    pub fn with_max_restarts(mut self, restarts: u32) -> Self {
        self.max_restarts = restarts;
        self
    }
}

/// What the server said about itself at `initialize`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ServerInfo {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The protocol version agreed.
    pub protocol_version: String,
    /// The instructions it gives its clients, if any.
    pub instructions: Option<String>,
    /// Whether it tells when its tool list changes.
    pub tools_list_changed: bool,
}

/// A tool as the server describes it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RemoteTool {
    /// Its name on the server.
    pub name: String,
    /// What it does.
    pub description: String,
    /// The JSON schema of its arguments.
    pub input_schema: Value,
    /// Whether the server says it changes nothing (`annotations.readOnlyHint`).
    pub read_only: bool,
}

type Answer = seshat_core_types::Result<Value>;

struct Shared {
    transport: Arc<dyn Transport>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Answer>>>,
    next_id: AtomicU64,
    closed: AtomicBool,
    changes: watch::Sender<u64>,
}

impl Shared {
    fn pending(&self) -> MutexGuard<'_, HashMap<u64, oneshot::Sender<Answer>>> {
        // Each update is one insert or removal, so a poisoned lock holds consistent data.
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks the connection closed and fails every request still waiting.
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        for (_, waiting) in self.pending().drain() {
            let _ = waiting.send(Err(crate::closed("the MCP server closed the connection")));
        }
    }

    /// Routes one message from the server.
    fn route(self: &Arc<Self>, message: &Value) {
        let method = message.get("method").and_then(Value::as_str);
        match (method, message.get("id")) {
            (None, Some(id)) => {
                let Some(waiting) = id.as_u64().and_then(|id| self.pending().remove(&id)) else {
                    return;
                };
                let answer = match message.get("error") {
                    Some(error) => Err(rpc_error(error)),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = waiting.send(answer);
            }
            (Some(method), Some(id)) => {
                // A request from the server: `ping` is answered, the rest refused.
                let reply = if method == "ping" {
                    json!({"jsonrpc": "2.0", "id": id, "result": {}})
                } else {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}})
                };
                let shared = Arc::clone(self);
                tokio::spawn(async move {
                    let _ = shared.transport.send(reply).await;
                });
            }
            (Some("notifications/tools/list_changed"), None) => {
                self.changes.send_modify(|count| *count += 1);
            }
            _ => {}
        }
    }

    async fn notify(&self, method: &str, params: Value) -> seshat_core_types::Result<()> {
        self.transport
            .send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }
}

/// A connection to an MCP server, ready for requests. Dropping it stops reading and drops the transport (a child
/// process is then ended, in the background; [`McpClient::close`] waits for it).
pub struct McpClient {
    shared: Arc<Shared>,
    reader: JoinHandle<()>,
    info: ServerInfo,
    timeout: Duration,
}

impl std::fmt::Debug for McpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClient")
            .field("info", &self.info)
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl McpClient {
    /// Connects over `transport`: `initialize`, then `notifications/initialized`. Each `list_changed` the server sends
    /// moves `changes` on.
    ///
    /// # Errors
    ///
    /// The transport's error, a timeout, a JSON-RPC error, or a protocol version this client does not speak.
    pub async fn connect(
        transport: Arc<dyn Transport>,
        options: &McpOptions,
        changes: watch::Sender<u64>,
    ) -> seshat_core_types::Result<Self> {
        let shared = Arc::new(Shared {
            transport,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            changes,
        });
        let reading = Arc::clone(&shared);
        let reader = tokio::spawn(async move {
            while let Ok(Some(message)) = reading.transport.receive().await {
                reading.route(&message);
            }
            reading.close();
        });
        let mut client = Self {
            shared,
            reader,
            info: ServerInfo::default(),
            timeout: options.timeout,
        };
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "seshat", "version": env!("CARGO_PKG_VERSION")}
        });
        let result = client.request("initialize", params, &CancellationToken::new()).await?;
        let version = text(&result, "protocolVersion");
        if !SUPPORTED_VERSIONS.contains(&version.as_str()) {
            return Err(Error::new(
                ErrorKind::Provider,
                format!("the MCP server speaks protocol `{version}`, which this client does not"),
            ));
        }
        client.shared.transport.negotiated(&version);
        client.info = ServerInfo {
            name: text(&result["serverInfo"], "name"),
            version: text(&result["serverInfo"], "version"),
            protocol_version: version,
            instructions: result.get("instructions").and_then(Value::as_str).map(str::to_owned),
            tools_list_changed: result["capabilities"]["tools"]["listChanged"].as_bool() == Some(true),
        };
        client.shared.notify("notifications/initialized", json!({})).await?;
        Ok(client)
    }

    /// What the server said about itself.
    #[must_use]
    pub fn info(&self) -> &ServerInfo {
        &self.info
    }

    /// Whether the connection is closed: every request then fails.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst) || self.shared.transport.is_closed()
    }

    /// Ends the connection and waits until it is over ([`Transport::close`]): every request, waiting or later, fails.
    ///
    /// # Errors
    ///
    /// The transport's error; the connection is closed all the same.
    pub async fn close(&self) -> seshat_core_types::Result<()> {
        // What the server still says is read meanwhile, so that it is not held back as it ends.
        let ended = self.shared.transport.close().await;
        self.shared.close();
        ended
    }

    /// Sends `method` with `params` and waits for the answer, at most the timeout. A request cut by its timeout or
    /// by `cancel` is cancelled on the server too (`notifications/cancelled`); whether it ran is unknown.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unavailable`] for a closed connection or a timeout, [`ErrorKind::Cancelled`], the transport's
    /// error, or the server's JSON-RPC error ([`ErrorKind::Provider`]).
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<Value> {
        if self.is_closed() {
            return Err(crate::closed("the MCP server closed the connection"));
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, waiting) = oneshot::channel();
        self.shared.pending().insert(id, answer);
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let exchange = async {
            self.shared.transport.send(message).await?;
            waiting
                .await
                .unwrap_or_else(|_| Err(crate::closed("the MCP server closed the connection")))
        };
        let cut = tokio::select! {
            answer = exchange => return answer,
            () = tokio::time::sleep(self.timeout) => Error::new(
                ErrorKind::Unavailable,
                format!("`{method}` got no answer within {} s; whether it ran is unknown", self.timeout.as_secs()),
            ),
            () = cancel.cancelled() => Error::cancelled(),
        };
        self.shared.pending().remove(&id);
        let reason = if cut.kind() == ErrorKind::Cancelled {
            "cancelled"
        } else {
            "timed out"
        };
        let _ = self
            .shared
            .notify("notifications/cancelled", json!({"requestId": id, "reason": reason}))
            .await;
        Err(cut)
    }

    /// Every tool of the server, following the pages.
    ///
    /// # Errors
    ///
    /// As [`McpClient::request`].
    pub async fn list_tools(&self, cancel: &CancellationToken) -> seshat_core_types::Result<Vec<RemoteTool>> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = cursor.map_or_else(|| json!({}), |cursor| json!({"cursor": cursor}));
            let page = self.request("tools/list", params, cancel).await?;
            for tool in page["tools"].as_array().into_iter().flatten() {
                tools.push(RemoteTool {
                    name: text(tool, "name"),
                    description: text(tool, "description"),
                    input_schema: tool
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object"})),
                    read_only: tool["annotations"]["readOnlyHint"].as_bool() == Some(true),
                });
            }
            match page.get("nextCursor").and_then(Value::as_str) {
                Some(next) if !next.is_empty() => cursor = Some(next.to_owned()),
                _ => return Ok(tools),
            }
        }
    }

    /// Calls the tool `name` with `arguments`; the answer is the `tools/call` result as the server sent it.
    ///
    /// # Errors
    ///
    /// As [`McpClient::request`].
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> seshat_core_types::Result<Value> {
        self.request("tools/call", json!({"name": name, "arguments": arguments}), cancel)
            .await
    }
}

fn text(value: &Value, field: &str) -> String {
    value.get(field).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn rpc_error(error: &Value) -> Error {
    let code = error.get("code").and_then(Value::as_i64).unwrap_or_default();
    let message = error.get("message").and_then(Value::as_str).unwrap_or("no message");
    Error::new(ErrorKind::Provider, format!("MCP error {code}: {message}"))
}
