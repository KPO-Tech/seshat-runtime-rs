//! A manual probe of the crawl tools as an agent sees them, for measurements (never run by `cargo test`).
//!
//! ```sh
//! cargo run -p seshat-web-fetch --example crawl_probe -- crawl https://www.rust-lang.org 5 1
//! cargo run -p seshat-web-fetch --example crawl_probe -- map https://www.rust-lang.org
//! cargo run -p seshat-web-fetch --example crawl_probe -- sitemap https://www.rust-lang.org
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)] // a probe prints what it measured

use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolOutput, Typed};
use seshat_core_egress::EgressPolicy;
use seshat_web_fetch::{WebCrawl, WebFetch, WebMap, WebSitemap};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let Some(kind) = args.next() else {
        eprintln!("usage: crawl_probe <crawl|map|sitemap> <url> [pages] [depth]");
        return;
    };
    let Some(url) = args.next() else {
        eprintln!("usage: crawl_probe <crawl|map|sitemap> <url> [pages] [depth]");
        return;
    };
    let fetch = match WebFetch::new(Arc::new(EgressPolicy::allow_all())) {
        Ok(fetch) => fetch,
        Err(error) => {
            eprintln!("no web fetch: {}", error.message());
            return;
        }
    };
    let ctx = ToolContext::new(std::env::temp_dir(), CancellationToken::new());
    let started = Instant::now();
    let (name, output): (&str, ToolOutput) = match kind.as_str() {
        "map" => (
            "map",
            Typed::new(WebMap::new(fetch)).call(json!({ "url": url }), &ctx).await,
        ),
        "sitemap" => (
            "sitemap",
            Typed::new(WebSitemap::new(fetch))
                .call(json!({ "url": url }), &ctx)
                .await,
        ),
        _ => {
            let pages = args.next().and_then(|value| value.parse().ok()).unwrap_or(5);
            let depth = args.next().and_then(|value| value.parse().ok()).unwrap_or(1);
            (
                "crawl",
                Typed::new(WebCrawl::new(fetch))
                    .call(json!({ "url": url, "max_pages": pages, "max_depth": depth }), &ctx)
                    .await,
            )
        }
    };
    let text = output.text_content();
    let data = output.structured.clone().unwrap_or(Value::Null);
    println!(
        "== {name} {url}\n   {} ms, error {}\n   {} chars, count {}, failed {}, cut {}",
        started.elapsed().as_millis(),
        output.is_error,
        text.chars().count(),
        data["count"],
        data["failed"].as_array().map_or(0, Vec::len),
        data["cut"]
    );
    if let Some(sources) = data["sources"].as_array() {
        println!("   sources: {sources:?}");
    }
    if let Some(delay) = data["crawl_delay_ms"].as_u64() {
        println!("   crawl-delay: {delay} ms");
    }
    if let Some(sitemaps) = data["sitemaps"].as_array() {
        println!("   sitemaps read: {sitemaps:?}");
    }
    for line in text.lines().take(24) {
        println!("   {line}");
    }
}
