//! A named server that reconnects when its connection closes, and its tools as [`Tool`]s.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::{Error, ErrorKind, ImageSource, ToolSpec};
use tokio::sync::{Mutex, watch};
use tokio_util::sync::CancellationToken;

use crate::client::{McpClient, McpOptions, RemoteTool};
use crate::transport::Transport;

/// Makes a new transport to the server: starts the process again, or opens a new HTTP session.
pub type Connect = Box<dyn Fn() -> seshat_core_types::Result<Arc<dyn Transport>> + Send + Sync>;

/// An MCP server by name. It connects on first use, and again when its connection closed, at most
/// [`McpOptions::max_restarts`] times.
pub struct McpServer {
    name: String,
    connect: Connect,
    options: McpOptions,
    client: Mutex<Option<Arc<McpClient>>>,
    restarts: AtomicU32,
    changes: watch::Sender<u64>,
    /// Cancelled once the server is closed: nothing connects again.
    closing: CancellationToken,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("name", &self.name)
            .field("restarts", &self.restarts.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl McpServer {
    /// The server `name`, reached through the transports `connect` makes. Nothing connects yet.
    #[must_use]
    pub fn new(name: impl Into<String>, options: McpOptions, connect: Connect) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            connect,
            options,
            client: Mutex::new(None),
            restarts: AtomicU32::new(0),
            changes: watch::Sender::new(0),
            closing: CancellationToken::new(),
        })
    }

    /// A server started as a child process.
    #[cfg(feature = "stdio")]
    #[must_use]
    pub fn stdio(name: impl Into<String>, command: crate::stdio::StdioCommand, options: McpOptions) -> Arc<Self> {
        Self::new(
            name,
            options,
            Box::new(move || Ok(Arc::new(crate::stdio::StdioTransport::spawn(&command)?) as Arc<dyn Transport>)),
        )
    }

    /// A server reached over Streamable HTTP.
    #[cfg(feature = "http")]
    #[must_use]
    pub fn http(name: impl Into<String>, config: crate::http::HttpConfig, options: McpOptions) -> Arc<Self> {
        Self::new(
            name,
            options,
            Box::new(move || Ok(Arc::new(crate::http::HttpTransport::new(&config)?) as Arc<dyn Transport>)),
        )
    }

    /// Its name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Moves on each time the server's tools may have changed: a `list_changed` notification, or a reconnection.
    /// Call [`McpServer::tools`] again then, and rebuild the registry that holds them.
    #[must_use]
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// The live connection, made (or made again) when needed.
    ///
    /// # Errors
    ///
    /// The connection's error, or [`ErrorKind::Unavailable`] once the restarts are spent or the server is closed.
    pub async fn client(&self) -> seshat_core_types::Result<Arc<McpClient>> {
        let mut current = self.client.lock().await;
        if self.closing.is_cancelled() {
            return Err(self.closed_for_good());
        }
        if let Some(client) = current.as_ref() {
            if !client.is_closed() {
                return Ok(Arc::clone(client));
            }
            if self.restarts.load(Ordering::SeqCst) >= self.options.max_restarts {
                return Err(Error::new(
                    ErrorKind::Unavailable,
                    format!(
                        "the MCP server `{}` closed its connection {} times; it is not started again",
                        self.name,
                        self.options.max_restarts + 1
                    ),
                ));
            }
            self.restarts.fetch_add(1, Ordering::SeqCst);
            *current = None;
        }
        let transport = (self.connect)()?;
        // A connection being made when the server is closed is given up, and its transport dropped.
        let client = tokio::select! {
            client = McpClient::connect(transport, &self.options, self.changes.clone()) => Arc::new(client?),
            () = self.closing.cancelled() => return Err(self.closed_for_good()),
        };
        if self.restarts.load(Ordering::SeqCst) > 0 {
            // A restarted server may offer other tools.
            self.changes.send_modify(|count| *count += 1);
        }
        *current = Some(Arc::clone(&client));
        Ok(client)
    }

    /// Ends the server and waits until it is over ([`McpClient::close`]), for the program that stops: a server over
    /// stdio is told to end by its input closing, so that it writes down what it holds. It is not started again, and
    /// a call then says it is closed.
    pub async fn close(&self) {
        self.closing.cancel();
        // The lock is held meanwhile, so that a second caller waits for the end too.
        let mut current = self.client.lock().await;
        if let Some(client) = current.as_ref() {
            // A transport that failed to end is dropped here all the same, which ends what it holds.
            let _ = client.close().await;
        }
        *current = None;
    }

    fn closed_for_good(&self) -> Error {
        crate::closed(&format!("the MCP server `{}` is closed", self.name))
    }

    /// The server's tools, as tools an agent can call (named `mcp__<server>__<tool>`).
    ///
    /// # Errors
    ///
    /// As [`McpServer::client`] and [`McpClient::list_tools`].
    pub async fn tools(self: &Arc<Self>, cancel: &CancellationToken) -> seshat_core_types::Result<Vec<Arc<dyn Tool>>> {
        let remote = self.client().await?.list_tools(cancel).await?;
        Ok(remote
            .into_iter()
            .map(|tool| Arc::new(McpTool::new(Arc::clone(self), tool)) as Arc<dyn Tool>)
            .collect())
    }

    /// Calls the tool `name`; whatever goes wrong becomes an error output.
    pub async fn call(&self, name: &str, arguments: Value, cancel: &CancellationToken) -> ToolOutput {
        let client = match self.client().await {
            Ok(client) => client,
            Err(error) => return ToolOutput::error(error.message().to_owned()),
        };
        match client.call_tool(name, arguments, cancel).await {
            Ok(result) => output(&result),
            Err(error) if client.is_closed() => {
                let next = if self.closing.is_cancelled() {
                    "is closed"
                } else {
                    "is started again for the next call"
                };
                ToolOutput::error(format!(
                    "{}: the connection closed during the call, so it may have run; the server `{}` {next}",
                    error.message(),
                    self.name
                ))
            }
            Err(error) => ToolOutput::error(error.message().to_owned()),
        }
    }
}

/// The name an agent sees for `tool` of `server`: `mcp__<server>__<tool>`, with characters outside
/// `[A-Za-z0-9_-]` replaced by `_`, and cut to 64 characters with a hash of the whole name when longer.
#[must_use]
pub fn tool_name(server: &str, tool: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let name = format!("mcp__{}__{}", clean(server), clean(tool));
    if name.len() <= 64 {
        return name;
    }
    // FNV-1a over the full name: stable across runs and platforms.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{}_{:08x}", &name[..55], hash & 0xffff_ffff)
}

/// A server's tool, called through the server.
struct McpTool {
    server: Arc<McpServer>,
    remote: String,
    spec: ToolSpec,
    read_only: bool,
}

impl McpTool {
    fn new(server: Arc<McpServer>, tool: RemoteTool) -> Self {
        let mut schema = tool.input_schema;
        if schema.get("type").is_none()
            && let Some(object) = schema.as_object_mut()
        {
            object.insert("type".to_owned(), json!("object"));
        }
        Self {
            spec: ToolSpec::new(tool_name(server.name(), &tool.name), tool.description, schema),
            server,
            remote: tool.name,
            read_only: tool.read_only,
        }
    }
}

impl Tool for McpTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(self.server.call(&self.remote, input, &ctx.cancel))
    }

    fn read_only(&self) -> bool {
        self.read_only
    }
}

/// A `tools/call` result as a tool output: its text and images, `structuredContent`, `isError`.
fn output(result: &Value) -> ToolOutput {
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for item in result["content"].as_array().into_iter().flatten() {
        let field = |name: &str| item.get(name).and_then(Value::as_str);
        match field("type") {
            Some("text") => texts.push(field("text").unwrap_or_default().to_owned()),
            Some("image") => images.push(ImageSource::Base64 {
                media_type: field("mimeType").unwrap_or("image/png").to_owned(),
                data: field("data").unwrap_or_default().to_owned(),
            }),
            Some("resource") => {
                let resource = &item["resource"];
                match resource.get("text").and_then(Value::as_str) {
                    Some(text) => texts.push(text.to_owned()),
                    None => texts.push(format!("[resource {}]", resource["uri"].as_str().unwrap_or("?"))),
                }
            }
            Some("resource_link") => texts.push(format!("[resource {}]", field("uri").unwrap_or("?"))),
            Some(other) => texts.push(format!("[{other} content omitted]")),
            None => {}
        }
    }
    let structured = result.get("structuredContent").cloned();
    if texts.is_empty()
        && let Some(value) = &structured
    {
        texts.push(value.to_string());
    }
    let mut out = ToolOutput::text(texts.join("\n"));
    for image in images {
        out = out.with_image(image);
    }
    out.structured = structured;
    out.is_error = result["isError"].as_bool() == Some(true);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use seshat_core_types::ToolResultContent;

    use super::{output, tool_name};

    #[test]
    fn names_are_cleaned_and_cut() {
        assert_eq!(tool_name("git hub", "list.issues"), "mcp__git_hub__list_issues");
        let long = tool_name("server", &"x".repeat(80));
        assert_eq!(long.len(), 64);
        assert_ne!(
            long,
            tool_name("server", &"x".repeat(81)),
            "the hash tells long names apart"
        );
        assert!(long.starts_with("mcp__server__xxx"));
    }

    #[test]
    fn results_become_outputs() {
        let out = output(&json!({
            "content": [
                {"type": "text", "text": "two"},
                {"type": "image", "data": "AAAA", "mimeType": "image/jpeg"},
                {"type": "resource", "resource": {"uri": "file:///a", "text": "body"}},
                {"type": "audio", "data": "x"}
            ],
            "structuredContent": {"n": 2},
            "isError": true
        }));
        assert_eq!(out.text_content(), "two\nbody\n[audio content omitted]");
        assert!(matches!(out.content[1], ToolResultContent::Image { .. }));
        assert_eq!(out.structured, Some(json!({"n": 2})));
        assert!(out.is_error);
        assert_eq!(
            output(&json!({"content": [], "structuredContent": {"a": 1}})).text_content(),
            "{\"a\":1}"
        );
    }
}
