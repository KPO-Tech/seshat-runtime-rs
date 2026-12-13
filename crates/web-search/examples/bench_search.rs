//! Benchmark IR hors ligne pour `seshat-web-fetch` : Precision@k, nDCG@k, MRR sur des qrels embarqués, et
//! latence p50/p95 de `KeylessSearch` sur N appels contre un serveur local.
//!
//! Usage : `cargo run -q -p seshat-web-fetch --release --example bench_search`
//! (réseau : aucun, tout tourne sur 127.0.0.1).

#![allow(
    clippy::print_stdout,
    clippy::unwrap_used, // the local test server: an address bound, a request read
    clippy::cast_precision_loss, // ranks and counts, not measures
    clippy::cast_possible_truncation, // a percentile index, bounded above by `n - 1`
    clippy::cast_sign_loss // the same index, from a positive fraction
)] // a probe prints what it measured

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, Typed};
use seshat_core_egress::EgressPolicy;
use seshat_web_search::{KeylessSearch, SearchProvider, WebSearch};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

type Answer = (u16, &'static str, String, String);
type Routes = Arc<dyn Fn(&str) -> Answer + Send + Sync>;

async fn serve(routes: Routes) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let (read, mut write) = socket.into_split();
                let mut read = BufReader::new(read);
                let mut first = String::new();
                if read.read_line(&mut first).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    read.read_line(&mut line).await.unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                read.read_exact(&mut body).await.unwrap();
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let (status, kind, extra, body) = routes(&path);
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n{extra}\r\n",
                    body.len()
                );
                let _ = write.write_all(head.as_bytes()).await;
                let _ = write.write_all(body.as_bytes()).await;
            });
        }
    });
    base
}

fn keyless_routes() -> Routes {
    Arc::new(|path: &str| {
        let base = path.split('?').next().unwrap_or("");
        let html = match base {
            "/ddg-html" => Some(
                r#"<html><body>
                <div class="result results_links web-result"><h2><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.rs%2Freqwest">Rust HTTP client: reqwest</a></h2>
                  <a class="result__snippet">An HTTP client for Rust, with timeouts.</a></div>
                <div class="result results_links web-result result--ad"><h2><a class="result__a" href="https://ads.test/buy">Buy</a></h2></div>
                <div class="result results_links web-result"><h2><a class="result__a" href="https://example.test/other">Another page</a></h2>
                  <a class="result__snippet">Something else entirely.</a></div>
                </body></html>"#,
            ),
            "/bing" => Some(
                r#"<html><body><ol id="b_results">
                <li class="b_algo"><h2><a href="https://docs.rs/reqwest">Rust HTTP client: reqwest</a></h2>
                  <div class="b_caption"><p>An HTTP client for Rust, with timeouts.</p></div></li>
                <li class="b_algo"><h2><a href="https://example.test/cake">Recette de cuisine</a></h2>
                  <div class="b_caption"><p>Un gateau au chocolat.</p></div></li>
                </ol></body></html>"#,
            ),
            "/mojeek" => Some(
                r#"<html><body><ul class="results-standard">
                <li><a class="title" href="https://example.test/guide">Rust HTTP client guide</a>
                  <p class="s">How to pick one.</p></li>
                </ul></body></html>"#,
            ),
            _ => None,
        };
        if let Some(html) = html {
            return (200, "text/html; charset=utf-8", String::new(), html.into());
        }
        let body = match base {
            "/wiki/en" => json!({"query": {"search": [
                {"title": "HTTP client", "snippet": "An <span class=\"searchmatch\">HTTP</span> client &quot;library&quot;"}
            ]}}),
            "/se/search/advanced" => json!({"items": [
                {"title": "Rust HTTP client timeout in reqwest?", "link": "https://stackoverflow.com/q/1", "is_answered": true, "score": 12, "tags": ["rust", "reqwest"]}
            ], "quota_remaining": 250}),
            "/se/similar" => json!({"items": [], "quota_remaining": 249}),
            "/hn" => json!({"hits": [
                {"title": "Reqwest, an HTTP client in Rust", "url": "https://seanmonstar.com/reqwest-1", "objectID": "7", "points": 300, "num_comments": 80, "created_at": "2026-11-01T10:00:00Z"}
            ]}),
            _ => return (404, "text/plain", String::new(), String::new()),
        };
        (200, "application/json", String::new(), body.to_string())
    })
}

/// DCG@k pour une liste de résultats (pertinence binaire).
fn dcg(relevant: &[&str], results: &[String], k: usize) -> f64 {
    let mut score = 0.0;
    for (i, url) in results.iter().take(k).enumerate() {
        if relevant.contains(&url.as_str()) {
            score += 1.0 / (i as f64 + 2.0).log2();
        }
    }
    score
}

fn precision_at(relevant: &[&str], results: &[String], k: usize) -> f64 {
    let hits = results
        .iter()
        .take(k)
        .filter(|u| relevant.contains(&u.as_str()))
        .count();
    hits as f64 / k as f64
}

fn reciprocal_rank(relevant: &[&str], results: &[String]) -> f64 {
    for (i, url) in results.iter().enumerate() {
        if relevant.contains(&url.as_str()) {
            return 1.0 / (i as f64 + 1.0);
        }
    }
    0.0
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let base = serve(keyless_routes()).await;
    let search = KeylessSearch::with_base(&base);

    // qrels embarqués (fixtures du serveur local).
    let qrels: &[(&str, &[&str])] = &[(
        "rust http client reqwest",
        &["https://docs.rs/reqwest", "https://seanmonstar.com/reqwest-1"],
    )];

    println!("=== Benchmark IR — seshat-web-fetch (serveur local) ===");
    println!("base = {base}");

    for (query, relevant) in qrels {
        let ctx = ToolContext::new(".", CancellationToken::new());
        let tool = Typed::new(
            WebSearch::new(
                Arc::new(EgressPolicy::allow_all()),
                vec![Arc::new(search.clone()) as Arc<dyn SearchProvider>],
            )
            .unwrap(),
        );
        let output = tool.call(json!({"query": query, "max_results": 10}), &ctx).await;
        let data = output.structured.unwrap_or(json!(null));
        let results: Vec<String> = data["results"]
            .as_array()
            .unwrap_or(&vec![])
            .iter()
            .filter_map(|h| h["url"].as_str().map(str::to_owned))
            .collect();

        let relevant_slice: &[&str] = relevant;
        let ideal: Vec<String> = relevant_slice.iter().map(|s| (*s).to_owned()).collect();
        let idcg = dcg(relevant_slice, &ideal, 10);
        let ndcg = if idcg > 0.0 {
            dcg(relevant_slice, &results, 10) / idcg
        } else {
            0.0
        };

        println!("\nquery = {query}");
        println!("  results = {count}", count = results.len());
        println!("  Precision@5  = {:.3}", precision_at(relevant_slice, &results, 5));
        println!("  Precision@10 = {:.3}", precision_at(relevant_slice, &results, 10));
        println!("  nDCG@10      = {ndcg:.3}");
        println!("  MRR          = {:.3}", reciprocal_rank(relevant_slice, &results));
        for (i, u) in results.iter().enumerate() {
            println!("    {}. {}", i + 1, u);
        }
    }

    // Latence p50/p95 sur N runs.
    let n = 20usize;
    let mut latencies: Vec<Duration> = Vec::with_capacity(n);
    for _ in 0..n {
        let ctx = ToolContext::new(".", CancellationToken::new());
        let tool = Typed::new(
            WebSearch::new(
                Arc::new(EgressPolicy::allow_all()),
                vec![Arc::new(search.clone()) as Arc<dyn SearchProvider>],
            )
            .unwrap(),
        );
        let start = Instant::now();
        let _ = tool
            .call(json!({"query": "rust http client reqwest", "max_results": 10}), &ctx)
            .await;
        latencies.push(start.elapsed());
    }
    latencies.sort();
    let p50 = latencies[n / 2];
    let p95 = latencies[((n as f64 * 0.95).floor() as usize).min(n - 1)];
    println!("\n=== Latence KeylessSearch (n={n}) ===");
    println!("  p50 = {p50:?}");
    println!("  p95 = {p95:?}");
    println!("  min = {:?}", latencies[0]);
    println!("  max = {:?}", latencies[n - 1]);
}
