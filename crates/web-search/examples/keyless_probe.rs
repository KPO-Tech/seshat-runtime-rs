//! A manual probe of the keyless search provider, for measurements (never run by `cargo test`).
//!
//! ```sh
//! cargo run -p seshat-web-fetch --example keyless_probe -- "reqwest rust timeout" "photosynthèse définition"
//! ```

#![allow(clippy::print_stdout, clippy::print_stderr)] // a probe prints what it measured

use std::sync::Arc;
use std::time::{Duration, Instant};

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_web_search::{KeylessSearch, SearchProvider, SearchQuery};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let queries: Vec<String> = std::env::args().skip(1).collect();
    if queries.is_empty() {
        eprintln!("usage: keyless_probe <query> [query...]");
        return;
    }
    let client = match EgressClient::public_only(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(10)) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("no HTTP client: {}", error.message());
            return;
        }
    };
    let provider = KeylessSearch::new();
    for text in queries {
        let started = Instant::now();
        let mut asked = SearchQuery::new(text.clone());
        asked.max_results = 10;
        match provider.search_report(&client, &asked).await {
            Ok(answer) => {
                println!(
                    "\n== {text}\n   {} hits in {} ms, dropped {}, insufficient {}",
                    answer.hits.len(),
                    started.elapsed().as_millis(),
                    answer.report.dropped,
                    answer.report.insufficient
                );
                for engine in &answer.report.engines {
                    println!("   [{engine:?}]");
                }
                for note in &answer.report.notes {
                    println!("   note: {note}");
                }
                for (n, hit) in answer.hits.iter().enumerate() {
                    println!("   {}. {} | {}", n + 1, hit.title, hit.url);
                    if let Some(score) = hit.score {
                        println!("      score {:.2}, from {:?}", f64::from(score) / 1000.0, hit.sources);
                    }
                    if !hit.snippet.is_empty() {
                        println!("      {}", hit.snippet.chars().take(140).collect::<String>());
                    }
                }
            }
            Err(error) => println!(
                "\n== {text}\n   FAILED in {} ms: {}",
                started.elapsed().as_millis(),
                error.message()
            ),
        }
    }
}
