#![allow(clippy::unwrap_used, clippy::panic)]
//! The proxy that is the only door of a closed container (31.E6), on real sockets and a local upstream.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use seshat_env_docker::{Proxy, ProxyConfig};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// A server that echoes what it receives (a tunnel's far end), and keeps the first bytes it got.
async fn upstream() -> (u16, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let record = Arc::clone(&record);
            tokio::spawn(async move {
                let mut buffer = [0_u8; 4096];
                let Ok(count) = stream.read(&mut buffer).await else {
                    return;
                };
                if count == 0 {
                    return;
                }
                record.lock().unwrap().extend_from_slice(&buffer[..count]);
                if buffer[..count].starts_with(b"GET ") {
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
                        .await;
                    return;
                }
                // A tunnel: echo what came, then what follows.
                let _ = stream.write_all(&buffer[..count]).await;
                while let Ok(count) = stream.read(&mut buffer).await {
                    if count == 0 || stream.write_all(&buffer[..count]).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, seen)
}

fn anything_goes(_: std::net::IpAddr) -> bool {
    true
}

/// A proxy that allows `hosts`, on the ports given, reaching local addresses (the upstream of a test is one).
async fn local_proxy(hosts: &[&str], ports: Vec<u16>) -> Proxy {
    let hosts: Vec<String> = hosts.iter().map(|host| (*host).to_owned()).collect();
    let mut config = ProxyConfig::allowing(&hosts);
    config.ports = ports;
    config.address_ok = anything_goes;
    Proxy::start(SocketAddr::from(([127, 0, 0, 1], 0)), config)
        .await
        .unwrap()
}

async fn ask(proxy: &Proxy, request: &str) -> String {
    let mut client = TcpStream::connect(proxy.addr()).await.unwrap();
    client.write_all(request.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut reply)).await;
    String::from_utf8_lossy(&reply).into_owned()
}

#[tokio::test]
async fn an_allowed_host_is_tunnelled_and_the_bytes_go_both_ways() {
    let (port, _) = upstream().await;
    let proxy = local_proxy(&["127.0.0.1"], vec![port]).await;
    let mut client = TcpStream::connect(proxy.addr()).await.unwrap();
    client
        .write_all(format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = vec![0_u8; 39];
    client.read_exact(&mut head).await.unwrap();
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 200 Connection Established"));
    client.write_all(b"ping").await.unwrap();
    let mut echoed = [0_u8; 4];
    tokio::time::timeout(Duration::from_secs(5), client.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&echoed, b"ping");
    assert!(proxy.denied().is_empty());
}

#[tokio::test]
async fn a_host_that_is_not_on_the_list_is_refused_before_any_lookup() {
    let proxy = local_proxy(&["crates.io"], vec![443]).await;
    let reply = ask(&proxy, "CONNECT evil.example:443 HTTP/1.1\r\n\r\n").await;
    assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
    assert!(reply.contains("does not allow"), "{reply}");
    assert!(proxy.denied()[0].starts_with("evil.example:443"));
}

#[tokio::test]
async fn a_port_that_is_not_listed_is_refused_even_for_an_allowed_host() {
    let proxy = local_proxy(&["crates.io"], vec![443]).await;
    let reply = ask(&proxy, "CONNECT crates.io:22 HTTP/1.1\r\n\r\n").await;
    assert!(
        reply.starts_with("HTTP/1.1 403") && reply.contains("port 22"),
        "{reply}"
    );
}

#[tokio::test]
async fn local_addresses_are_refused_even_when_the_list_names_them() {
    let (port, _) = upstream().await;
    // The default filter: only public addresses. The list is as wide as it can be, and still nothing local gets out.
    let hosts = ["127.0.0.1", "localhost", "169.254.169.254", "10.0.0.5", "*"].map(str::to_owned);
    let mut config = ProxyConfig::allowing(&hosts);
    config.ports = vec![80, 443, port];
    let proxy = Proxy::start(SocketAddr::from(([127, 0, 0, 1], 0)), config)
        .await
        .unwrap();
    for target in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        "169.254.169.254:80".to_owned(),
        "10.0.0.5:443".to_owned(),
        "[::1]:443".to_owned(),
    ] {
        let reply = ask(&proxy, &format!("CONNECT {target} HTTP/1.1\r\n\r\n")).await;
        assert!(reply.starts_with("HTTP/1.1 403"), "{target}: {reply}");
        assert!(reply.contains("local address"), "{target}: {reply}");
    }
    assert_eq!(proxy.denied().len(), 5);
}

#[tokio::test]
async fn a_plain_http_request_is_forwarded_in_the_form_a_server_expects() {
    let (port, seen) = upstream().await;
    let proxy = local_proxy(&["127.0.0.1"], vec![port]).await;
    let reply = ask(
        &proxy,
        &format!(
            "GET http://127.0.0.1:{port}/path?x=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nProxy-Connection: keep-alive\r\nAccept: */*\r\n\r\n"
        ),
    )
    .await;
    assert!(
        reply.starts_with("HTTP/1.1 200 OK") && reply.ends_with("hello"),
        "{reply}"
    );
    let sent = String::from_utf8(seen.lock().unwrap().clone()).unwrap();
    assert!(sent.starts_with("GET /path?x=1 HTTP/1.1\r\n"), "{sent}");
    assert!(
        sent.contains("Accept: */*") && sent.contains("Connection: close"),
        "{sent}"
    );
    assert!(!sent.to_ascii_lowercase().contains("proxy-connection"), "{sent}");
}

#[tokio::test]
async fn what_is_not_a_tunnel_or_plain_http_is_refused() {
    let proxy = local_proxy(&["127.0.0.1"], vec![80]).await;
    for request in [
        "GET https://127.0.0.1/ HTTP/1.1\r\n\r\n",
        "GET http://user:pw@127.0.0.1/ HTTP/1.1\r\n\r\n",
        "GET / HTTP/1.1\r\n\r\n",
        "nonsense\r\n\r\n",
        "CONNECT 127.0.0.1:abc HTTP/1.1\r\n\r\n",
        "CONNECT 127.0.0.1:80 HTTP/2\r\n\r\n",
    ] {
        let reply = ask(&proxy, request).await;
        assert!(reply.starts_with("HTTP/1.1 400"), "{request:?}: {reply}");
    }
}

#[tokio::test]
async fn an_oversized_head_is_cut_off() {
    let proxy = local_proxy(&["127.0.0.1"], vec![80]).await;
    let long = format!("GET http://127.0.0.1/ HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(40_000));
    let reply = ask(&proxy, &long).await;
    assert!(reply.starts_with("HTTP/1.1 400"), "{reply}");
}

#[tokio::test]
async fn stopping_ends_the_proxy_and_is_seen() {
    let proxy = local_proxy(&["127.0.0.1"], vec![80]).await;
    assert!(proxy.is_running());
    let ended = proxy.ended();
    proxy.stop();
    tokio::time::timeout(Duration::from_secs(5), ended).await.unwrap();
    assert!(!proxy.is_running());
    // Nothing answers any more: a closed door, not an open one.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let attempt = TcpStream::connect(proxy.addr()).await;
    assert!(attempt.is_err(), "the port is closed after the stop");
}
