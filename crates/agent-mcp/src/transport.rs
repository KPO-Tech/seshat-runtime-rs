//! How messages reach a server and come back: the [`Transport`] trait, and an in-memory pair for tests.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;
use tokio::sync::{Mutex, mpsc};

/// The future a transport returns.
pub type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = seshat_core_types::Result<T>> + Send + 'a>>;

/// One connection to a server: JSON-RPC messages out and in. Sending and receiving may run at the same time.
pub trait Transport: Send + Sync {
    /// Sends one message.
    fn send(&self, message: Value) -> TransportFuture<'_, ()>;

    /// The next message from the server; `None` once the connection is closed.
    fn receive(&self) -> TransportFuture<'_, Option<Value>>;

    /// Told the protocol version agreed at `initialize`, for transports that send it along (HTTP). Default: nothing.
    fn negotiated(&self, _version: &str) {}

    /// Whether the transport knows the connection is over before [`Transport::receive`] says so (an HTTP session the
    /// server ended). Default: `false`.
    fn is_closed(&self) -> bool {
        false
    }

    /// Ends the connection and waits until it is over, for a transport whose other end has something to do before it
    /// goes (a server over stdio, which then writes down what it holds). Default: nothing, dropping it being enough.
    fn close(&self) -> TransportFuture<'_, ()> {
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The client end of an in-memory connection; see [`memory_pair`].
#[derive(Debug)]
pub struct MemoryTransport {
    to_server: mpsc::UnboundedSender<Value>,
    from_server: Mutex<mpsc::UnboundedReceiver<Value>>,
}

/// The server end of an in-memory connection, for a test server written in Rust. Dropping it closes the connection.
#[derive(Debug)]
pub struct MemoryPeer {
    /// What the client sent, in order.
    pub incoming: mpsc::UnboundedReceiver<Value>,
    /// Sends a message to the client.
    pub outgoing: mpsc::UnboundedSender<Value>,
}

/// A connected client end and server end, in memory.
#[must_use]
pub fn memory_pair() -> (MemoryTransport, MemoryPeer) {
    let (to_server, incoming) = mpsc::unbounded_channel();
    let (outgoing, from_server) = mpsc::unbounded_channel();
    (
        MemoryTransport {
            to_server,
            from_server: Mutex::new(from_server),
        },
        MemoryPeer { incoming, outgoing },
    )
}

impl Transport for MemoryTransport {
    fn send(&self, message: Value) -> TransportFuture<'_, ()> {
        let sent = self
            .to_server
            .send(message)
            .map_err(|_| crate::closed("the server end was dropped"));
        Box::pin(std::future::ready(sent))
    }

    fn receive(&self) -> TransportFuture<'_, Option<Value>> {
        Box::pin(async move { Ok(self.from_server.lock().await.recv().await) })
    }
}
