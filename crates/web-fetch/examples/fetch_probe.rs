//! A manual probe of `web_fetch` as an agent sees it, for measurements (never run by `cargo test`).
//!
//! ```sh
//! cargo run -p seshat-web-fetch --example fetch_probe -- https://example.org/article
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)] // a probe prints what it measured

use std::sync::Arc;
use std::time::Instant;

use serde_json::json;
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, Typed};
use seshat_core_egress::EgressPolicy;
use seshat_web_fetch::WebFetch;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let tool = match WebFetch::new(Arc::new(EgressPolicy::allow_all())) {
        Ok(fetch) => Typed::new(fetch),
        Err(error) => {
            eprintln!("no web fetch: {}", error.message());
            return;
        }
    };
    let ctx = ToolContext::new(std::env::temp_dir(), CancellationToken::new());
    for url in std::env::args().skip(1) {
        let started = Instant::now();
        let output = tool.call(json!({ "url": url, "max_chars": 100_000 }), &ctx).await;
        let text = output.text_content();
        let data = output.structured.clone().unwrap_or_default();
        let metadata = &data["metadata"];
        let fields = [
            "title",
            "description",
            "canonical",
            "language",
            "published",
            "site",
            "author",
        ]
        .iter()
        .filter(|field| !metadata[*field].is_null())
        .map(|field| format!("{field}={}", metadata[*field]))
        .collect::<Vec<_>>();
        println!(
            "== {url}\n   {} ms, error {}\n   {} chars, cut {}, {} links, metadata: {}",
            started.elapsed().as_millis(),
            output.is_error,
            text.chars().count(),
            data["cut"],
            data["links"].as_array().map_or(0, Vec::len),
            if fields.is_empty() {
                "none".to_owned()
            } else {
                fields.join(", ")
            }
        );
        if output.is_error {
            println!("   {}", text.lines().next().unwrap_or_default());
        }
    }
}
