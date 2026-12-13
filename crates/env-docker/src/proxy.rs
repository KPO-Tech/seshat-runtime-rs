//! The proxy that lets a closed container reach a short list of hosts (phase 31, E6).
//!
//! A container with a network policy of allowed hosts sits on an *internal* Docker network: it has no route out at all.
//! The only door is this proxy, which the host runs on the network's gateway address. It speaks `CONNECT` (https) and
//! absolute-form `GET http://...` (plain http) and decides on every request:
//!
//! - the host must be allowed by the policy (`host`, `*.domain`, as in the egress policy of the host), and the port must
//!   be one of a short list (80 and 443 by default);
//! - the name is resolved here, never by the container, and *every* address it resolves to must be public: a private
//!   range, loopback, link-local (the cloud metadata address among them) or a name that resolves to one of them is
//!   refused;
//! - the connection goes to the address that was checked, not to a second resolution of the name, so a name cannot
//!   answer once with a public address and then with a private one.
//!
//! The proxy fails closed: when it ends, the container has no network at all, and the environment that holds it is
//! stopped (see `lib.rs`), never opened.

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use seshat_core_egress::{EgressPolicy, is_public_address};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// The largest request head the proxy reads before it answers.
const MAX_HEAD: usize = 16 * 1024;
/// How many refusals are kept to be shown.
const MAX_DENIED: usize = 200;
/// How long a client may take to send its request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// What the proxy lets through.
#[derive(Clone)]
pub struct ProxyConfig {
    /// The hosts allowed.
    pub policy: EgressPolicy,
    /// The ports a connection may go to.
    pub ports: Vec<u16>,
    /// Whether an address may be reached. The public ones, always, except in a test that talks to a local server.
    pub address_ok: fn(IpAddr) -> bool,
    /// How long a connection to the host may take.
    pub connect_timeout: Duration,
    /// How many connections run at once.
    pub max_connections: usize,
}

impl ProxyConfig {
    /// The hosts of an environment's list, on ports 80 and 443, public addresses only.
    #[must_use]
    pub fn allowing(hosts: &[String]) -> Self {
        let policy = hosts
            .iter()
            .fold(EgressPolicy::deny_all(), |policy, host| policy.allow(host));
        Self {
            policy,
            ports: vec![80, 443],
            address_ok: is_public_address,
            connect_timeout: Duration::from_secs(10),
            max_connections: 64,
        }
    }
}

/// A running proxy.
pub struct Proxy {
    addr: SocketAddr,
    ended: CancellationToken,
    stop: CancellationToken,
    denied: Arc<Mutex<Vec<String>>>,
}

/// Accepts connections until stopped or until the listener fails.
async fn accept_loop(
    listener: TcpListener,
    config: Arc<ProxyConfig>,
    slots: Arc<Semaphore>,
    record: Arc<Mutex<Vec<String>>>,
    stopping: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = stopping.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, _)) = accepted else {
            // The listener failed: this is the end of the proxy, not of a connection.
            return;
        };
        let Ok(permit) = Arc::clone(&slots).acquire_owned().await else {
            return;
        };
        let (config, record, stopping) = (Arc::clone(&config), Arc::clone(&record), stopping.clone());
        tokio::spawn(async move {
            let _permit = permit;
            tokio::select! {
                () = stopping.cancelled() => {}
                () = serve(stream, &config, &record) => {}
            }
        });
    }
}

/// Cancels a token when it is dropped, so that the accept loop ending in any way (an error, a panic, an abort) is seen.
struct EndGuard(CancellationToken);

impl Drop for EndGuard {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Proxy {
    /// Listens on `bind` (port 0 for any) and serves until [`stop`](Self::stop) or a failure.
    ///
    /// # Errors
    /// The address cannot be bound: it is not an address of this machine (on a host with no such network), or it is taken.
    pub async fn start(bind: SocketAddr, config: ProxyConfig) -> std::io::Result<Self> {
        let listener = TcpListener::bind(bind).await?;
        let addr = listener.local_addr()?;
        let (ended, stop) = (CancellationToken::new(), CancellationToken::new());
        let denied = Arc::new(Mutex::new(Vec::new()));
        let config = Arc::new(config);
        let slots = Arc::new(Semaphore::new(config.max_connections.max(1)));
        let guard = EndGuard(ended.clone());
        let (stopping, record) = (stop.clone(), Arc::clone(&denied));
        tokio::spawn(async move {
            // The listener is dropped inside `accept_loop`, before the guard says the proxy ended: a restart may rebind
            // the same address at once.
            let _guard = guard;
            accept_loop(listener, config, slots, record, stopping).await;
        });
        Ok(Self {
            addr,
            ended,
            stop,
            denied,
        })
    }

    /// Where it listens.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Whether it still serves.
    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.ended.is_cancelled()
    }

    /// Ends it, and the connections it holds.
    pub fn stop(&self) {
        self.stop.cancel();
    }

    /// Resolves when it has ended, for whatever reason: what the environment waits on to fail closed.
    pub fn ended(&self) -> impl Future<Output = ()> + Send + use<> {
        let ended = self.ended.clone();
        async move { ended.cancelled().await }
    }

    /// The requests it refused, with why, oldest first.
    #[must_use]
    pub fn denied(&self) -> Vec<String> {
        self.denied.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

/// One request, from its head to the end of its connection.
async fn serve(mut client: TcpStream, config: &ProxyConfig, denied: &Mutex<Vec<String>>) {
    let Some((head, rest)) = read_head(&mut client).await else {
        let _ = reply(&mut client, "400 Bad Request", "the request could not be read").await;
        return;
    };
    let request = match parse(&head) {
        Ok(request) => request,
        Err(why) => {
            let _ = reply(&mut client, "400 Bad Request", &why).await;
            return;
        }
    };
    let target = format!("{}:{}", request.host, request.port);
    let address = match decide(&request, config).await {
        Ok(address) => address,
        Err((status, why)) => {
            note_denied(denied, format!("{target}: {why}"));
            let _ = reply(&mut client, status, &why).await;
            return;
        }
    };
    let Ok(Ok(mut upstream)) = tokio::time::timeout(config.connect_timeout, TcpStream::connect(address)).await else {
        let _ = reply(&mut client, "502 Bad Gateway", "the host did not answer").await;
        return;
    };
    let first = match &request.kind {
        Kind::Connect => {
            if client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .is_err()
            {
                return;
            }
            rest
        }
        Kind::Plain { head } => {
            let mut bytes = head.clone().into_bytes();
            bytes.extend_from_slice(&rest);
            bytes
        }
    };
    if upstream.write_all(&first).await.is_err() {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

fn note_denied(denied: &Mutex<Vec<String>>, line: String) {
    let mut denied = denied.lock().unwrap_or_else(PoisonError::into_inner);
    if denied.len() < MAX_DENIED {
        denied.push(line);
    }
}

/// A parsed request.
struct Request {
    host: String,
    port: u16,
    scheme: &'static str,
    kind: Kind,
}

enum Kind {
    /// A tunnel: the bytes after the head go to the host untouched.
    Connect,
    /// A plain http request, rewritten to the form a server expects.
    Plain { head: String },
}

async fn read_head(client: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 2048];
    let read = async {
        loop {
            if let Some(end) = find_end(&buffer) {
                let rest = buffer.split_off(end);
                return Some((String::from_utf8(buffer).ok()?, rest));
            }
            if buffer.len() > MAX_HEAD {
                return None;
            }
            let count = client.read(&mut chunk).await.ok()?;
            if count == 0 {
                return None;
            }
            buffer.extend_from_slice(&chunk[..count]);
        }
    };
    tokio::time::timeout(HEAD_TIMEOUT, read).await.ok().flatten()
}

fn find_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|at| at + 4)
}

fn parse(head: &str) -> Result<Request, String> {
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.split(' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return Err("not an http request".to_owned());
    };
    if !version.starts_with("HTTP/1.") {
        return Err("only http/1 is spoken here".to_owned());
    }
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split_authority(target, 443)?;
        return Ok(Request {
            host,
            port,
            scheme: "https",
            kind: Kind::Connect,
        });
    }
    let url = parse_target(target)?;
    let mut rewritten = format!("{method} {} {version}\r\n", url.path);
    for line in lines.filter(|line| !line.is_empty()) {
        let name = line.split(':').next().unwrap_or_default().trim().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "proxy-connection" | "proxy-authorization" | "connection" | "keep-alive"
        ) {
            continue;
        }
        rewritten.push_str(line);
        rewritten.push_str("\r\n");
    }
    rewritten.push_str("Connection: close\r\n\r\n");
    Ok(Request {
        host: url.host,
        port: url.port,
        scheme: "http",
        kind: Kind::Plain { head: rewritten },
    })
}

/// What an absolute-form target holds.
struct PlainUrl {
    host: String,
    port: u16,
    path: String,
}

fn parse_target(target: &str) -> Result<PlainUrl, String> {
    let rest = target
        .strip_prefix("http://")
        .ok_or_else(|| "only http:// and CONNECT requests are served".to_owned())?;
    let (authority, path) = rest.find('/').map_or((rest, "/"), |at| (&rest[..at], &rest[at..]));
    if authority.contains('@') {
        return Err("a request with a user name is refused".to_owned());
    }
    let (host, port) = split_authority(authority, 80)?;
    Ok(PlainUrl {
        host,
        port,
        path: path.to_owned(),
    })
}

fn split_authority(authority: &str, default_port: u16) -> Result<(String, u16), String> {
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (host, rest) = inner.split_once(']').ok_or("a bad address")?;
        (host, rest.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = match port {
        Some(port) => port.parse::<u16>().map_err(|_| "a bad port".to_owned())?,
        None => default_port,
    };
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '/' || c == '\\') {
        return Err("a bad host".to_owned());
    }
    Ok((host.to_ascii_lowercase(), port))
}

/// Whether the request may go out, and to which address.
async fn decide(request: &Request, config: &ProxyConfig) -> Result<SocketAddr, (&'static str, String)> {
    let forbidden = |why: String| ("403 Forbidden", why);
    if !config.ports.contains(&request.port) {
        return Err(forbidden(format!("port {} is not allowed", request.port)));
    }
    let shown = if request.host.contains(':') {
        format!("[{}]", request.host)
    } else {
        request.host.clone()
    };
    config
        .policy
        .check(&format!("{}://{shown}:{}/", request.scheme, request.port))
        .map_err(|error| forbidden(error.to_string()))?;
    let found: Vec<SocketAddr> = lookup_host((request.host.as_str(), request.port))
        .await
        .map_err(|_| ("502 Bad Gateway", "the name does not resolve".to_owned()))?
        .collect();
    let Some(first) = found.first().copied() else {
        return Err(("502 Bad Gateway", "the name does not resolve".to_owned()));
    };
    // Every address must be fine: a name that also points inside is refused, not trusted for its first answer.
    if let Some(local) = found.iter().find(|address| !(config.address_ok)(address.ip())) {
        return Err(forbidden(format!("it resolves to {}, a local address", local.ip())));
    }
    Ok(first)
}

async fn reply(client: &mut TcpStream, status: &str, why: &str) -> std::io::Result<()> {
    let body = format!("seshat: {why}\n");
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    client.write_all(head.as_bytes()).await?;
    client.write_all(body.as_bytes()).await?;
    client.shutdown().await
}
