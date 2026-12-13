//! A fake Ollama on 127.0.0.1: it answers each request to a path with the next canned reply and records what it was
//! asked. Plain HTTP, so the tests stay offline.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_model_local::ollama::OllamaEngine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const NDJSON_HEAD: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n";

pub(crate) enum Reply {
    /// A whole answer.
    Full(&'static str, String),
    /// A chunked body: each piece goes out on its own, then the body ends.
    Chunks(Vec<&'static str>),
    /// One piece, then silence with the connection open.
    Stall(&'static str),
}

pub(crate) struct Server {
    pub(crate) url: String,
    /// `(path, body)` of each request.
    pub(crate) seen: Arc<Mutex<Vec<(String, String)>>>,
}

/// Reads one request: its path and its body.
async fn read_request(socket: &mut TcpStream) -> Option<(String, String)> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = socket.read(&mut buffer).await.unwrap();
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
        let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&data[..end]).to_string();
        let length = head
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|value| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        if data.len() >= end + 4 + length {
            let body = String::from_utf8_lossy(&data[end + 4..end + 4 + length]).to_string();
            return Some((head.split_whitespace().nth(1).unwrap().to_owned(), body));
        }
    }
}

async fn write_chunk(socket: &mut TcpStream, piece: &str) {
    socket
        .write_all(format!("{:x}\r\n{piece}\r\n", piece.len()).as_bytes())
        .await
        .unwrap();
    socket.flush().await.unwrap();
}

async fn answer(socket: &mut TcpStream, reply: Option<Reply>) {
    match reply {
        Some(Reply::Full(status, body)) => {
            let text = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(text.as_bytes()).await.unwrap();
        }
        Some(Reply::Chunks(pieces)) => {
            socket.write_all(NDJSON_HEAD).await.unwrap();
            for piece in pieces {
                write_chunk(socket, piece).await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            socket.write_all(b"0\r\n\r\n").await.unwrap();
        }
        Some(Reply::Stall(piece)) => {
            socket.write_all(NDJSON_HEAD).await.unwrap();
            write_chunk(socket, piece).await;
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
        None => {
            let body = r#"{"error":"no such route"}"#;
            let text = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(text.as_bytes()).await.unwrap();
        }
    }
}

/// The n-th request to a path gets the n-th reply for it; the last one repeats.
pub(crate) async fn serve(routes: Vec<(&'static str, Vec<Reply>)>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let routes: HashMap<&'static str, VecDeque<Reply>> = routes
        .into_iter()
        .map(|(path, replies)| (path, replies.into_iter().collect()))
        .collect();
    let routes = Arc::new(Mutex::new(routes));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let (log, routes) = (Arc::clone(&log), Arc::clone(&routes));
            tokio::spawn(async move {
                let Some((path, body)) = read_request(&mut socket).await else {
                    return;
                };
                log.lock().unwrap().push((path.clone(), body));
                let reply = {
                    let mut routes = routes.lock().unwrap();
                    routes.get_mut(path.as_str()).and_then(|queue| {
                        if queue.len() > 1 {
                            queue.pop_front()
                        } else {
                            queue.front().map(|reply| match reply {
                                Reply::Full(status, body) => Reply::Full(status, body.clone()),
                                Reply::Chunks(pieces) => Reply::Chunks(pieces.clone()),
                                Reply::Stall(piece) => Reply::Stall(piece),
                            })
                        }
                    })
                };
                answer(&mut socket, reply).await;
                socket.shutdown().await.ok();
            });
        }
    });
    Server { url, seen }
}

impl Server {
    pub(crate) fn requests(&self, path: &str) -> Vec<serde_json::Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(seen, _)| seen == path)
            .map(|(_, body)| serde_json::from_str(body).unwrap_or(serde_json::Value::Null))
            .collect()
    }

    pub(crate) fn engine(&self) -> OllamaEngine {
        engine(&self.url)
    }
}

pub(crate) fn engine(url: &str) -> OllamaEngine {
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(2)).unwrap();
    OllamaEngine::new(client, url)
}

pub(crate) fn ok(body: &str) -> Reply {
    Reply::Full("200 OK", body.to_owned())
}

pub(crate) fn failure(status: &'static str, body: &str) -> Reply {
    Reply::Full(status, body.to_owned())
}
