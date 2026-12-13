//! A real-query relevance set: the keyless search on the real web, its answers kept, and those answers scored against
//! judgements made by hand (never run by `cargo test`).
//!
//! ```sh
//! cargo run -p seshat-web-fetch --release --example real_qrels -- run answers.json "query one" "query two"
//! cargo run -p seshat-web-fetch --release --example real_qrels -- score answers.json judgements.json
//! cargo run -p seshat-web-fetch --release --example real_qrels -- replay answers.json replayed.json
//! cargo run -p seshat-web-fetch --release --example real_qrels -- rerank answers.json reranked.json 1.0
//! ```
//!
//! `semantic` (feature `semantic`) orders them again with the vectors of a local Ollama model, through `SemanticRerank`:
//! `real_qrels semantic answers.json reranked.json bge-m3 1.0 [http://127.0.0.1:11434]`.
//!
//! `rerank` orders the hits again with the question's words (BM25) as one more voice of weight 1.0 (0 changes nothing).
//!
//! `replay` re-applies the filter as the crate now judges a page to a kept answer, without asking the web: same pool,
//! same order, the rule alone. It is how a change of rule is compared on that day's results, where a second run would
//! only measure how much the engines' answers moved (measured: three passes of the same eight queries on 2026-11-29
//! gave Precision@5 of 0.375, 0.400 and 0.300 with the engines changing between them).
//!
//! `run` writes what the engines gave, one query after the other, with each result's title, address, snippet, score and
//! engines: the material a person judges. `score` reads that file and a qrels file of the shape
//! `{"queries": {"query": {"https://address": 2}}}`, where 2 is "answers the query", 1 is "related, partly useful" and 0
//! is "not about it", and prints Precision@5, Precision@10, nDCG@10 and MRR.
//!
//! The judgements in the qrels file are a person's reading of the titles, addresses and snippets, not a ground truth:
//! the metrics below measure the ranking of what was found, against that reading, on that day, with the engines that
//! answered that day. A query with no judgement in the qrels file is refused rather than counted as if it had none.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::cast_precision_loss // ranks and counts, not measures
)]

use std::collections::HashMap;
use std::error::Error;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_web_search::{KeylessSearch, SearchProvider, SearchQuery};

/// How deep a query is asked; the metrics read the first 10.
const DEPTH: usize = 10;
/// How deep an unfiltered query is asked (`run --unfiltered`).
const WIDE: usize = 20;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((mode, rest)) if mode == "run" => run(rest).await,
        Some((mode, rest)) if mode == "score" => score(rest),
        Some((mode, rest)) if mode == "replay" => replay(rest),
        Some((mode, rest)) if mode == "rerank" => rerank(rest),
        #[cfg(feature = "semantic")]
        Some((mode, rest)) if mode == "semantic" => semantic(rest).await,
        _ => {
            eprintln!(
                "usage: real_qrels run <answers.json> <query>...\n       real_qrels score <answers.json> <qrels.json>\n       real_qrels replay <answers.json> <replayed.json>"
            );
            Ok(())
        }
    }
}

/// What the engines answered, one entry per query.
#[derive(Serialize, Deserialize)]
struct Answers {
    started_epoch_s: u64,
    queries: Vec<Answer>,
}

/// One query's answer, kept as it came.
#[derive(Serialize, Deserialize)]
struct Answer {
    query: String,
    ms: u128,
    failed: Option<String>,
    notes: Vec<String>,
    hits: Vec<Kept>,
    /// The candidates the sources answered before the filter (`run --pool` only). Two runs compared on the same
    /// queries can only be compared on the filter if they saw the same pool: this is what says whether they did.
    #[serde(default)]
    pool: Vec<Kept>,
}

/// One result, as the search returned it.
#[derive(Serialize, Deserialize)]
struct Kept {
    rank: usize,
    title: String,
    url: String,
    score: Option<f64>,
    engines: Vec<String>,
    snippet: String,
}

/// The judgements: a grade per address, per query.
#[derive(Deserialize)]
struct Qrels {
    queries: HashMap<String, HashMap<String, u32>>,
}

/// The candidates a search saw before the filter: a second search, the filter off, 100 results at most. Being a second
/// search, the engines may answer it differently from the first; what it is good for is saying whether two runs of the
/// same query saw the same pool at all, which no comparison of filtered lists can tell.
async fn candidates(client: &EgressClient, provider: &KeylessSearch, text: &str) -> Vec<Kept> {
    let mut wide = SearchQuery::new(text.to_owned());
    wide.max_results = 100;
    match provider.search_report(client, &wide).await {
        Ok(answer) => answer
            .hits
            .iter()
            .enumerate()
            .map(|(at, hit)| Kept {
                rank: at + 1,
                title: hit.title.clone(),
                url: hit.url.clone(),
                score: hit.score.map(|score| f64::from(score) / 1000.0),
                engines: hit.sources.iter().map(|source| source.engine.clone()).collect(),
                snippet: hit.snippet.clone(),
            })
            .collect(),
        Err(error) => {
            println!("   pool failed: {}", error.message());
            Vec::new()
        }
    }
}

// One flow: ask each query, print what each engine did, keep the answer; splitting it would only scatter that.
#[allow(clippy::too_many_lines)]
async fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (args, with_pool, unfiltered) = match args.split_first() {
        Some((flag, rest)) if flag == "--pool" => (rest, true, false),
        // The answer is the fused list with no relevance gate, `WIDE` deep: what a reranker would be given.
        Some((flag, rest)) if flag == "--unfiltered" => (rest, false, true),
        _ => (args, false, false),
    };
    let (path, queries) = args
        .split_first()
        .ok_or("run needs a file to write and at least one query")?;
    if queries.is_empty() {
        return Err("run needs at least one query".into());
    }
    let client = EgressClient::public_only(policy(), Duration::from_secs(10))?;
    let provider = KeylessSearch::new();
    // `with_relevance(0.0)` keeps every candidate: the pool the filter decided on, saved for a controlled comparison.
    let everything = provider.clone().with_relevance(0.0);
    let mut answers = Vec::new();
    for text in queries {
        let started = Instant::now();
        let mut asked = SearchQuery::new(text.clone());
        asked.max_results = if unfiltered { WIDE } else { DEPTH };
        println!("\n== {text}");
        let answer = match (if unfiltered { &everything } else { &provider })
            .search_report(&client, &asked)
            .await
        {
            Ok(answer) => {
                println!(
                    "   {} hits in {} ms, dropped {}, insufficient {}",
                    answer.hits.len(),
                    started.elapsed().as_millis(),
                    answer.report.dropped,
                    answer.report.insufficient
                );
                for engine in &answer.report.engines {
                    println!(
                        "   [{}] {:?}, {} results",
                        engine.engine, engine.outcome, engine.results
                    );
                }
                Answer {
                    query: text.clone(),
                    ms: started.elapsed().as_millis(),
                    failed: None,
                    pool: Vec::new(),
                    notes: answer.report.notes.clone(),
                    hits: answer
                        .hits
                        .iter()
                        .enumerate()
                        .map(|(at, hit)| Kept {
                            rank: at + 1,
                            title: hit.title.clone(),
                            url: hit.url.clone(),
                            score: hit.score.map(|score| f64::from(score) / 1000.0),
                            engines: hit.sources.iter().map(|source| source.engine.clone()).collect(),
                            snippet: hit.snippet.clone(),
                        })
                        .collect(),
                }
            }
            Err(error) => {
                println!("   FAILED in {} ms: {}", started.elapsed().as_millis(), error.message());
                Answer {
                    query: text.clone(),
                    ms: started.elapsed().as_millis(),
                    failed: Some(error.message().to_owned()),
                    notes: Vec::new(),
                    hits: Vec::new(),
                    pool: Vec::new(),
                }
            }
        };
        let pool = if with_pool {
            candidates(&client, &everything, text).await
        } else {
            Vec::new()
        };
        let mut answer = answer;
        answer.pool = pool;
        if with_pool {
            println!("   pool: {} candidates", answer.pool.len());
        }
        for hit in &answer.hits {
            println!("   {}. {} | {}", hit.rank, hit.title, hit.url);
            if !hit.snippet.is_empty() {
                println!("      {}", hit.snippet.chars().take(160).collect::<String>());
            }
        }
        for note in &answer.notes {
            println!("   note: {note}");
        }
        answers.push(answer);
    }
    let answers = Answers {
        started_epoch_s: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs()),
        queries: answers,
    };
    std::fs::write(path, serde_json::to_string_pretty(&answers)?)?;
    println!("\nwrote {path}: {} queries", answers.queries.len());
    Ok(())
}

/// Replays a kept answer through the filter as the crate now judges it: the same pool, in the same order, so the rule
/// is the only thing that changed. Answers the pages the rule keeps, ranked again from 1.
fn replay(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [from, to] = args else {
        return Err("replay needs the answers file it reads and the one it writes".into());
    };
    let mut answers: Answers = serde_json::from_str(&std::fs::read_to_string(from)?)?;
    println!("{:<34} {:>7} {:>7}", "query", "before", "after");
    for answer in &mut answers.queries {
        let query = answer.query.clone();
        let before = answer.hits.len();
        // The pool the score weighs its words against is what the file holds: the candidates this search saw. The
        // decision is the search's own (`relevance_in` against `RELEVANT_ENOUGH`), so the rule measured is the rule
        // run — nothing is re-implemented here.
        let keep: Vec<bool> = {
            let pool: Vec<(&str, &str)> = answer
                .hits
                .iter()
                .map(|hit| (hit.title.as_str(), hit.snippet.as_str()))
                .collect();
            answer
                .hits
                .iter()
                .map(|hit| {
                    seshat_web_search::relevance_in(&query, &pool, &hit.title, &hit.snippet)
                        >= seshat_web_search::RELEVANT_ENOUGH
                })
                .collect()
        };
        let mut at = 0_usize;
        answer.hits.retain(|_| {
            let kept = keep.get(at).copied().unwrap_or(false);
            at += 1;
            kept
        });
        for (rank, hit) in answer.hits.iter_mut().enumerate() {
            hit.rank = rank + 1;
        }
        println!("{:<34} {:>7} {:>7}", shorten(&query, 34), before, answer.hits.len());
    }
    std::fs::write(to, serde_json::to_string_pretty(&answers)?)?;
    println!("\nwrote {to}");
    Ok(())
}

/// A provider that answers with hits it was given: the frozen results, to put through `SemanticRerank`.
#[cfg(feature = "semantic")]
struct Frozen(Vec<seshat_web_search::SearchHit>);

#[cfg(feature = "semantic")]
impl SearchProvider for Frozen {
    fn name(&self) -> &'static str {
        "frozen"
    }

    fn search<'a>(&'a self, _http: &'a EgressClient, _query: &'a SearchQuery) -> seshat_web_search::SearchFuture<'a> {
        Box::pin(async move { Ok(self.0.clone()) })
    }
}

/// Re-orders each answer's hits by meaning, as `SemanticRerank` does for a turn, with a local Ollama model's vectors.
/// Same approximation as `rerank`: the frozen hits are the provider's order.
#[cfg(feature = "semantic")]
async fn semantic(args: &[String]) -> Result<(), Box<dyn Error>> {
    use std::sync::Arc;
    let (from, to, model, weight, url) = match args {
        [from, to, model, weight] => (from, to, model, weight, "http://127.0.0.1:11434"),
        [from, to, model, weight, url] => (from, to, model, weight, url.as_str()),
        _ => return Err("semantic needs the answers file, the one it writes, the model and the weight".into()),
    };
    let weight: f64 = weight.parse()?;
    let client = EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(10))?;
    let embedder = Arc::new(seshat_model_embed::OllamaEmbedder::new(
        seshat_model_local::ollama::OllamaEngine::new(client.clone(), url),
        model.as_str(),
    ));
    // The model is loaded once, outside the reranker's 8 seconds: a cold model would time out and look like "no effect".
    let warm = [String::from("warm up")];
    seshat_model_embed::Embedder::embed(embedder.as_ref(), &warm, seshat_model_embed::Kind::Query).await?;
    let mut answers: Answers = serde_json::from_str(&std::fs::read_to_string(from)?)?;
    for answer in &mut answers.queries {
        let hits: Vec<seshat_web_search::SearchHit> = answer
            .hits
            .iter()
            .map(|hit| seshat_web_search::SearchHit::new(hit.title.clone(), hit.url.clone(), hit.snippet.clone()))
            .collect();
        // `SemanticRerank` leaves the order alone when the embedder fails, which would look like "no effect": say so.
        let texts: Vec<String> = hits
            .iter()
            .map(|hit| format!("{}. {}", hit.title, hit.snippet))
            .collect();
        let started = Instant::now();
        match seshat_model_embed::Embedder::embed(embedder.as_ref(), &texts, seshat_model_embed::Kind::Document).await {
            Ok(vectors) if vectors.len() == texts.len() => {}
            Ok(vectors) => eprintln!("{}: {} vectors for {} texts", answer.query, vectors.len(), texts.len()),
            Err(error) => eprintln!("{}: the embedder failed: {}", answer.query, error.message()),
        }
        if started.elapsed() > Duration::from_secs(8) {
            eprintln!(
                "{}: the embedder took {} ms (the reranker waits 8 s)",
                answer.query,
                started.elapsed().as_millis()
            );
        }
        let provider =
            seshat_web_search::SemanticRerank::new(Arc::new(Frozen(hits)), embedder.clone()).with_weight(weight);
        let mut query = SearchQuery::new(answer.query.clone());
        query.max_results = 100;
        let ordered = provider.search(&client, &query).await?;
        let mut kept: Vec<Option<Kept>> = std::mem::take(&mut answer.hits).into_iter().map(Some).collect();
        let mut by_url: HashMap<String, usize> = HashMap::new();
        for (at, hit) in kept.iter().enumerate() {
            if let Some(hit) = hit {
                by_url.entry(hit.url.clone()).or_insert(at);
            }
        }
        answer.hits = ordered
            .iter()
            .filter_map(|hit| by_url.get(&hit.url).and_then(|at| kept[*at].take()))
            .collect();
        for (rank, hit) in answer.hits.iter_mut().enumerate() {
            hit.rank = rank + 1;
        }
    }
    std::fs::write(to, serde_json::to_string_pretty(&answers)?)?;
    Ok(())
}

/// Re-orders each answer's hits as the search now does with the question's words as one more voice of the fusion, with
/// `weight` for it (0 leaves the order as it was), without asking the web. The fusion score of a hit is rebuilt from its
/// place in the file (one index family, which is what these frozen answers hold), so it is an approximation of the
/// original; the comparison between two weights is on the same approximation.
fn rerank(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [from, to, weight] = args else {
        return Err("rerank needs the answers file it reads, the one it writes and the weight".into());
    };
    let weight: f64 = weight.parse()?;
    let mut answers: Answers = serde_json::from_str(&std::fs::read_to_string(from)?)?;
    for answer in &mut answers.queries {
        let docs: Vec<(&str, &str)> = answer
            .hits
            .iter()
            .map(|hit| (hit.title.as_str(), hit.snippet.as_str()))
            .collect();
        let base: Vec<f64> = (0..docs.len()).map(|at| 1.0 / (60.0 + at as f64 + 1.0)).collect();
        let scores = seshat_web_search::rerank_lexically(&answer.query, &docs, &base, weight);
        let mut order: Vec<usize> = (0..scores.len()).collect();
        order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]).then(a.cmp(b)));
        let mut hits: Vec<Option<Kept>> = std::mem::take(&mut answer.hits).into_iter().map(Some).collect();
        answer.hits = order.into_iter().filter_map(|at| hits[at].take()).collect();
        for (rank, hit) in answer.hits.iter_mut().enumerate() {
            hit.rank = rank + 1;
        }
    }
    std::fs::write(to, serde_json::to_string_pretty(&answers)?)?;
    Ok(())
}

fn score(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [answers_path, qrels_path] = args else {
        return Err("score needs the answers file and the qrels file".into());
    };
    let answers: Answers = serde_json::from_str(&std::fs::read_to_string(answers_path)?)?;
    let qrels: Qrels = serde_json::from_str(&std::fs::read_to_string(qrels_path)?)?;

    let mut unjudged = Vec::new();
    let mut judged = 0usize;
    let mut grades_seen: HashMap<u32, usize> = HashMap::new();
    let (mut precision5, mut precision10, mut ndcg10, mut mrr) = (0.0, 0.0, 0.0, 0.0);
    let mut scored = 0usize;
    println!(
        "{:<34} {:>4} {:>5} {:>5} {:>6} {:>5}",
        "query", "hits", "P@5", "P@10", "nDCG@10", "RR"
    );
    for answer in &answers.queries {
        let Some(grades) = qrels.queries.get(&answer.query) else {
            unjudged.push(answer.query.clone());
            continue;
        };
        if answer.hits.is_empty() {
            // A question the search answered with nothing counts as a zero, not as a missing judgement — it was
            // asked, and nothing relevant came back. An empty qrels entry is how that is said on purpose; any
            // other query without hits stays unjudged, because the qrels file never looked at it.
            if grades.is_empty() {
                println!(
                    "{:<34} {:>4} {:>5.2} {:>5.2} {:>6.3} {:>5.2}",
                    shorten(&answer.query, 34),
                    0,
                    0.0,
                    0.0,
                    0.0,
                    0.0
                );
                scored += 1;
                continue;
            }
            unjudged.push(format!("{} (no hits)", answer.query));
            continue;
        }
        for hit in &answer.hits {
            if !grades.contains_key(&hit.url) {
                unjudged.push(format!("{} → {}", answer.query, hit.url));
            }
        }
        let grade_of = |hit: &Kept| grades.get(&hit.url).copied().unwrap_or(0);
        let at = |k: usize| answer.hits.iter().take(k).map(grade_of).collect::<Vec<u32>>();
        let p5 = precision(&at(5), 5);
        let p10 = precision(&at(10), 10);
        let ndcg = ndcg_at_10(&at(10), grades);
        let rr = answer
            .hits
            .iter()
            .position(|hit| grade_of(hit) > 0)
            .map_or(0.0, |at| 1.0 / (at as f64 + 1.0));
        println!(
            "{:<34} {:>4} {:>5.2} {:>5.2} {:>6.3} {:>5.2}",
            shorten(&answer.query, 34),
            answer.hits.len(),
            p5,
            p10,
            ndcg,
            rr
        );
        for hit in &answer.hits {
            let grade = grade_of(hit);
            judged += 1;
            *grades_seen.entry(grade).or_default() += 1;
            println!("      {} {:<3} {}", hit.rank, grade, shorten(&hit.url, 90));
        }
        precision5 += p5;
        precision10 += p10;
        ndcg10 += ndcg;
        mrr += rr;
        scored += 1;
    }
    if scored == 0 {
        return Err("no query of the answers file has judgements".into());
    }
    let n = scored as f64;
    println!(
        "\n{scored} queries, {judged} judgements ({:?}), {} answers from {}",
        grades_seen, answers.started_epoch_s, answers_path
    );
    println!("  Precision@5  = {:.3}", precision5 / n);
    println!("  Precision@10 = {:.3}", precision10 / n);
    println!("  nDCG@10      = {:.3}", ndcg10 / n);
    println!("  MRR          = {:.3}", mrr / n);
    if !unjudged.is_empty() {
        println!("\nnot judged ({}):", unjudged.len());
        for line in unjudged.iter().take(40) {
            println!("  {line}");
        }
    }
    Ok(())
}

/// The share of the first `k` places a person would have wanted, over `k` places even when fewer came back.
fn precision(grades: &[u32], k: usize) -> f64 {
    let wanted = grades.iter().filter(|&&grade| grade > 0).count();
    wanted as f64 / k as f64
}

/// nDCG@10 over the graded judgements, the ideal being those same judgements in their best order: it measures how
/// well the found pages are ranked, not whether the search found every relevant page (which no qrels of one page's
/// results can say).
fn ndcg_at_10(grades: &[u32], all: &HashMap<String, u32>) -> f64 {
    let found = dcg(&grades[..grades.len().min(10)]);
    let mut ideal: Vec<u32> = all.values().copied().filter(|&grade| grade > 0).collect();
    ideal.sort_unstable_by(|a, b| b.cmp(a));
    let best = dcg(&ideal[..ideal.len().min(10)]);
    if best == 0.0 { 0.0 } else { found / best }
}

fn dcg(grades: &[u32]) -> f64 {
    grades
        .iter()
        .enumerate()
        .map(|(at, &grade)| {
            let gain = f64::from((1u32 << grade.min(20)) - 1);
            gain / (at as f64 + 2.0).log2()
        })
        .sum()
}

fn shorten(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width.saturating_sub(1)).chain(['…']).collect()
}

/// The policy an example may use: any public address, which the client checks.
fn policy() -> std::sync::Arc<EgressPolicy> {
    std::sync::Arc::new(EgressPolicy::allow_all())
}
