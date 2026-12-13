//! A response body read one JSON line at a time, which is how Ollama streams downloads and chat.

use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use futures_util::StreamExt;
use seshat_core_types::{Error, ErrorKind};
use tokio_util::sync::CancellationToken;

type Chunks = Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>;

/// The body of a response, cut into lines across chunk boundaries.
pub(super) struct Lines {
    chunks: Chunks,
    buffer: Vec<u8>,
    cancel: CancellationToken,
    /// The longest silence between two chunks; `None` waits as long as the connection lives.
    idle: Option<Duration>,
    finished: bool,
}

impl Lines {
    pub(super) fn new(response: reqwest::Response, cancel: CancellationToken, idle: Option<Duration>) -> Self {
        Self {
            chunks: Box::pin(response.bytes_stream()),
            buffer: Vec::new(),
            cancel,
            idle,
            finished: false,
        }
    }

    /// The next line of the body, or `None` at its end.
    pub(super) async fn next_line(&mut self) -> seshat_core_types::Result<Option<Vec<u8>>> {
        loop {
            if let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = self.buffer.drain(..=end).collect();
                line.pop();
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                return Ok(Some(line));
            }
            if self.finished {
                return Ok((!self.buffer.iter().all(u8::is_ascii_whitespace)).then(|| std::mem::take(&mut self.buffer)));
            }
            let wait = async {
                match self.idle {
                    Some(idle) => tokio::time::timeout(idle, self.chunks.next()).await.ok(),
                    None => Some(self.chunks.next().await),
                }
            };
            let chunk = tokio::select! {
                () = self.cancel.cancelled() => return Err(Error::cancelled()),
                chunk = wait => chunk,
            };
            match chunk {
                None => {
                    return Err(Error::new(
                        ErrorKind::Unavailable,
                        "Ollama went silent: the call timed out",
                    ));
                }
                Some(Some(Ok(bytes))) => self.buffer.extend_from_slice(&bytes),
                Some(Some(Err(error))) => {
                    return Err(Error::new(ErrorKind::Unavailable, "the stream was cut").with_source(error));
                }
                Some(None) => self.finished = true,
            }
        }
    }
}
