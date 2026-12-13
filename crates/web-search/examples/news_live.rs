//! Measures the news sources against the live web (14.10v): the same news questions asked of the sources alone, of all of them,
//! and of all but Bing News, with the time each took and what it returned.
//!
//! ```text
//! cargo run -p seshat-web-fetch --example news_live
//! ```
//!
//! With the argument `specialists` it asks each specialist source (crates.io, npm, MDN, GitHub, Hugging Face, Open
//! Library) one question of its subject instead.
//!
//! It touches the network and rests between questions so that no source is asked faster than a person would.

#![allow(clippy::print_stdout)]

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_web_search::{KeylessSearch, SearchProvider, SearchQuery, Vertical};

const QUERIES: &[&str] = &[
    "climate summit",
    "elections présidentielles résultats",
    "OpenAI new model release",
    "Ligue 1 match résumé",
    "earthquake today",
    "inflation rate central bank decision",
    "Tesla earnings",
    "grève SNCF",
    "Mars mission launch",
    "Ukraine peace talks",
    "Apple iPhone announcement",
    "réforme des retraites",
];

/// The specialists: a question of their subject and the source asked alone.
const SPECIALISTS: &[(&str, &str)] = &[
    ("rust http client reqwest timeout", "cratesio"),
    ("npm http client package", "npm"),
    ("javascript fetch abort timeout", "mdn"),
    ("github rust async runtime repository", "github"),
    ("embedding model multilingual", "huggingface"),
    ("book the rust programming language", "openlibrary"),
    ("retrieval augmented generation evaluation", "arxiv"),
    ("retrieval augmented generation clinical", "europepmc"),
    ("intelligence artificielle santé", "hal"),
    ("retrieval augmented generation", "doaj"),
    ("rust reqwest set a timeout on http requests", "brave"),
    ("meilleur restaurant lyon bocuse", "brave"),
    ("how to set timeout in python requests", "brave"),
    // Not a specialist: the titles of Bing's result cards (they were the site and its breadcrumb).
    ("ligue 1 résultats football", "bing"),
];

/// The configurations measured: a name and the engines asked (`None` = all of them).
const SETS: &[(&str, &[&str])] = &[
    ("bingnews", &["bingnews"]),
    ("gdelt", &["gdelt"]),
    ("hackernews", &["hackernews"]),
    ("general", &["duckduckgo", "bing", "mojeek"]),
    (
        "all-but-bingnews",
        &["duckduckgo", "bing", "mojeek", "gdelt", "hackernews"],
    ),
    (
        "all",
        &["duckduckgo", "bing", "mojeek", "gdelt", "hackernews", "bingnews"],
    ),
];

// Three measurement modes in one program: each is a loop that prints, and splitting them would only scatter them.
#[allow(clippy::too_many_lines)]
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let client = EgressClient::public_only(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(20))?;
    let academic = std::env::args().any(|argument| argument == "academic");
    if academic || std::env::args().any(|argument| argument == "web") {
        // All the sources of one vertical together, as a host asks them: what comes first and from where.
        let questions: &[&str] = if academic {
            &[
                "retrieval augmented generation evaluation",
                "intelligence artificielle santé diagnostic",
                "CRISPR gene therapy sickle cell",
            ]
        } else {
            &[
                "rust reqwest set a timeout on http requests",
                "meilleur restaurant lyon bocuse",
            ]
        };
        for text in questions {
            let mut query = SearchQuery::new(text.to_owned());
            if academic {
                query.vertical = Vertical::Academic;
            }
            query.max_results = 10;
            let started = Instant::now();
            match KeylessSearch::new().search_report(&client, &query).await {
                Ok(answer) => {
                    let states: Vec<String> = answer
                        .report
                        .engines
                        .iter()
                        .map(|engine| format!("{}:{:?}/{}", engine.engine, engine.outcome, engine.results))
                        .collect();
                    println!(
                        "
== {text}: {} hits in {} ms  {}",
                        answer.hits.len(),
                        started.elapsed().as_millis(),
                        states.join(" ")
                    );
                    for hit in &answer.hits {
                        let from: Vec<&str> = hit.sources.iter().map(|source| source.engine.as_str()).collect();
                        println!(
                            "   {} | {} | {}",
                            hit.date.as_deref().unwrap_or("-"),
                            hit.title.chars().take(70).collect::<String>(),
                            from.join("+")
                        );
                    }
                }
                Err(error) => println!(
                    "
== {text}: failed: {error}"
                ),
            }
            // Brave limits after about two quick requests: space the questions.
            tokio::time::sleep(Duration::from_secs(if academic { 3 } else { 30 })).await;
        }
        return Ok(());
    }
    if std::env::args().any(|argument| argument == "specialists") {
        for (text, engine) in SPECIALISTS {
            // `ONLY=brave` asks one source only.
            if std::env::var("ONLY").is_ok_and(|only| only != *engine) {
                continue;
            }
            let provider = KeylessSearch::new().with_engines([*engine]).with_relevance(0.0);
            let started = Instant::now();
            let mut query = SearchQuery::new((*text).to_owned());
            if ["arxiv", "europepmc", "hal", "doaj"].contains(engine) {
                query.vertical = Vertical::Academic;
            }
            match provider.search_report(&client, &query).await {
                Ok(answer) => {
                    println!(
                        "
== {engine}: {text} -> {} hits in {} ms",
                        answer.hits.len(),
                        started.elapsed().as_millis()
                    );
                    for hit in answer.hits.iter().take(3) {
                        println!(
                            "      {} | {}",
                            hit.title.chars().take(60).collect::<String>(),
                            hit.snippet.chars().take(90).collect::<String>()
                        );
                    }
                }
                Err(error) => println!(
                    "
== {engine}: {text} -> failed: {error}"
                ),
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        return Ok(());
    }
    let mut totals: Vec<(&str, usize, u128, usize)> = SETS.iter().map(|(name, _)| (*name, 0, 0, 0)).collect();
    for text in QUERIES {
        println!("\n== {text}");
        for (at, (name, engines)) in SETS.iter().enumerate() {
            let provider = KeylessSearch::new().with_engines(engines.iter().copied());
            let mut query = SearchQuery::new((*text).to_owned());
            query.vertical = Vertical::News;
            query.max_results = 8;
            let started = Instant::now();
            let answer = provider.search_report(&client, &query).await;
            let ms = started.elapsed().as_millis();
            match answer {
                Ok(answer) => {
                    let dated = answer.hits.iter().filter(|hit| hit.date.is_some()).count();
                    let states: Vec<String> = answer
                        .report
                        .engines
                        .iter()
                        .map(|engine| format!("{}:{:?}/{}", engine.engine, engine.outcome, engine.results))
                        .collect();
                    println!(
                        "  {name:<17} {:>2} hits ({dated} dated) {ms:>5} ms  {}",
                        answer.hits.len(),
                        states.join(" ")
                    );
                    for hit in answer.hits.iter().take(3) {
                        println!(
                            "      {} | {} | {}",
                            hit.date.as_deref().unwrap_or("-"),
                            hit.title.chars().take(70).collect::<String>(),
                            hit.domain.as_deref().unwrap_or("")
                        );
                    }
                    totals[at].1 += answer.hits.len();
                    totals[at].2 += ms;
                    totals[at].3 += usize::from(!answer.hits.is_empty());
                }
                Err(error) => println!("  {name:<17} failed: {error}"),
            }
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
    }
    println!("\n== totals over {} questions", QUERIES.len());
    for (name, hits, ms, answered) in totals {
        println!(
            "  {name:<17} {hits:>3} hits, {answered:>2} questions answered, {} ms on average",
            ms / QUERIES.len() as u128
        );
    }
    Ok(())
}
