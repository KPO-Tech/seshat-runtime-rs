//! The MCP client of the Seshat agent library: servers started as child processes (feature `stdio`) or reached over
//! Streamable HTTP (feature `http`), and their tools offered to agents as [`seshat_agent_tools::Tool`]s.
//!
//! An [`McpServer`] connects on first use and again after its connection closed. Its [`McpServer::tools`] are named
//! `mcp__<server>__<tool>`; when [`McpServer::changes`] moves on, list them again and rebuild the registry.
//!
//! ```
//! use std::sync::Arc;
//! use serde_json::json;
//! use seshat_agent_mcp::{McpOptions, McpServer, memory_pair};
//! use seshat_agent_tools::CancellationToken;
//!
//! # tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
//! let (transport, mut server) = memory_pair();
//! // A tiny server: it answers `initialize` and `tools/list`.
//! tokio::spawn(async move {
//!     while let Some(message) = server.incoming.recv().await {
//!         let result = match message["method"].as_str() {
//!             Some("initialize") => json!({"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "demo", "version": "1"}}),
//!             Some("tools/list") => json!({"tools": [{"name": "echo", "description": "Echoes.", "inputSchema": {"type": "object"}}]}),
//!             _ => continue,
//!         };
//!         server.outgoing.send(json!({"jsonrpc": "2.0", "id": message["id"], "result": result})).unwrap();
//!     }
//! });
//! let transport = Arc::new(transport);
//! let demo = McpServer::new("demo", McpOptions::default(), Box::new(move || Ok(transport.clone())));
//! let tools = demo.tools(&CancellationToken::new()).await.unwrap();
//! assert_eq!(tools[0].spec().name, "mcp__demo__echo");
//! # });
//! ```

mod client;
#[cfg(feature = "http")]
pub mod http;
mod server;
#[cfg(feature = "stdio")]
pub mod stdio;
mod transport;

use seshat_core_types::{Error, ErrorKind};

pub use client::{McpClient, McpOptions, PROTOCOL_VERSION, RemoteTool, SUPPORTED_VERSIONS, ServerInfo};
pub use server::{Connect, McpServer, tool_name};
pub use transport::{MemoryPeer, MemoryTransport, Transport, TransportFuture, memory_pair};

/// The error of a closed connection.
fn closed(message: &str) -> Error {
    Error::new(ErrorKind::Unavailable, message)
}
