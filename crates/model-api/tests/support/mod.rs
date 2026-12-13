//! A local HTTP server for the provider tests: it answers each connection with the next canned reply and records the
//! requests it received. Plain HTTP/1.1 on 127.0.0.1, so the tests stay offline.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_model_api::RetryPolicy;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the server answers to one connection.
pub(crate) enum Reply {
    /// A whole response, written as is.
    Full(String),
    /// A streamed response that sends `first` and then stays silent, connection open.
    Stall { first: String },
}

pub(crate) fn sse(body: &str) -> Reply {
    Reply::Full(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ))
}

pub(crate) fn status(line: &str, headers: &str, body: &str) -> Reply {
    Reply::Full(format!(
        "HTTP/1.1 {line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    ))
}

pub(crate) struct Server {
    pub(crate) url: String,
    /// Each request received: its head (request line and headers) and its body.
    requests: Arc<Mutex<Vec<(String, String)>>>,
}

impl Server {
    pub(crate) fn requests(&self) -> Vec<(String, String)> {
        self.requests.lock().unwrap().clone()
    }
}

/// Starts a server that answers the n-th connection with the n-th reply.
pub(crate) async fn serve(replies: Vec<Reply>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        for reply in replies {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let request = read_request(&mut socket).await;
            seen.lock().unwrap().push(request);
            match reply {
                Reply::Full(response) => {
                    socket.write_all(response.as_bytes()).await.unwrap();
                    socket.shutdown().await.ok();
                }
                Reply::Stall { first } => {
                    let head =
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                    let chunk = format!("{:x}\r\n{first}\r\n", first.len());
                    socket.write_all(head.as_bytes()).await.unwrap();
                    socket.write_all(chunk.as_bytes()).await.unwrap();
                    // Keep the connection open and silent until the client gives up.
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        drop(socket);
                    });
                }
            }
        }
    });
    Server { url, requests }
}

async fn read_request(socket: &mut TcpStream) -> (String, String) {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = socket.read(&mut buffer).await.unwrap();
        assert!(read > 0, "the client closed before sending a whole request");
        data.extend_from_slice(&buffer[..read]);
        let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&data[..end]).into_owned();
        let length = head
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().to_owned())
            })
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        while data.len() < end + 4 + length {
            let read = socket.read(&mut buffer).await.unwrap();
            data.extend_from_slice(&buffer[..read]);
        }
        let body = String::from_utf8_lossy(&data[end + 4..end + 4 + length]).into_owned();
        return (head, body);
    }
}

pub(crate) fn fast_retries(max_retries: u32) -> RetryPolicy {
    let mut retry = RetryPolicy::none();
    retry.max_retries = max_retries;
    retry.initial_delay = Duration::from_millis(1);
    retry.max_delay = Duration::from_millis(20);
    retry
}
