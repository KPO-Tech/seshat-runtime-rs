//! A manual probe of the general engines' result pages, for measurements (never run by `cargo test`).
//!
//! ```sh
//! cargo run -p seshat-web-fetch --example serp_probe -- "reqwest rust timeout"
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)] // a probe prints what it measured

use std::sync::Arc;
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_web_search::{KeylessSearch, SearchProvider, SearchQuery};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let query = std::env::args().nth(1).unwrap_or_else(|| "rust async".to_owned());
    let client = match EgressClient::public_only(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(10)) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("no HTTP client: {}", error.message());
            return;
        }
    };
    let provider = KeylessSearch::new();
    let mut asked = SearchQuery::new(query.clone());
    asked.max_results = 10;
    match provider.search_report(&client, &asked).await {
        Ok(answer) => {
            println!("{query}: {} hits", answer.hits.len());
            for hit in &answer.hits {
                let sources: Vec<String> = hit
                    .sources
                    .iter()
                    .map(|source| format!("{}#{}", source.engine, source.rank))
                    .collect();
                println!("  {} | {} | {}", hit.title, hit.url, sources.join(","));
            }
        }
        Err(error) => println!("{query}: failed: {}", error.message()),
    }
}
