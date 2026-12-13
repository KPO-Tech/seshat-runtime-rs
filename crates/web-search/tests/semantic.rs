//! `SemanticRerank` (feature `semantic`): a provider's results put in order of meaning as well as of rank, with a fake
//! provider and a fake embedder, so nothing is asked of the network.
#![cfg(feature = "semantic")]
#![allow(clippy::unwrap_used)] // tests

use std::sync::Arc;
use std::time::Duration;

use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_model_embed::{EmbedFuture, Embedder, Kind};
use seshat_web_search::{SearchAnswer, SearchFuture, SearchHit, SearchProvider, SearchQuery, SemanticRerank, Vertical};

/// Five results, as a provider ranks them.
struct Five;

impl SearchProvider for Five {
    fn name(&self) -> &'static str {
        "five"
    }

    fn search<'a>(&'a self, _http: &'a EgressClient, _query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async {
            Ok(vec![
                SearchHit::new("Stopping a service", "https://a.test/", "systemctl stop"),
                SearchHit::new("Process list", "https://b.test/", "ps and top"),
                SearchHit::new("Cooking", "https://c.test/", "a recipe"),
                SearchHit::new("Ending a running program", "https://d.test/", "kill and signals"),
                SearchHit::new("Gardening", "https://e.test/", "roses"),
            ])
        })
    }

    fn covers(&self, vertical: Vertical) -> bool {
        vertical == Vertical::News
    }

    fn note(&self) -> Option<String> {
        Some("a note".to_owned())
    }
}

/// An embedder where a text is close to the question the more it is about ending programs: `[1, 0]` is the question's,
/// "kill" is the same, a service stop is nearly, a process list a little, the others not at all.
struct Meaning {
    fail: bool,
}

impl Embedder for Meaning {
    fn model(&self) -> &'static str {
        "meaning"
    }

    fn embed<'a>(&'a self, texts: &'a [String], kind: Kind) -> EmbedFuture<'a, Vec<Vec<f32>>> {
        Box::pin(async move {
            if self.fail {
                return Err(seshat_core_types::Error::new(
                    seshat_core_types::ErrorKind::Unavailable,
                    "down",
                ));
            }
            Ok(texts
                .iter()
                .map(|text| {
                    if kind == Kind::Query || text.contains("kill") {
                        vec![1.0, 0.0]
                    } else if text.contains("systemctl") {
                        vec![0.9, 0.1]
                    } else if text.contains("ps and top") {
                        vec![0.3, 0.7]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect())
        })
    }
}

fn client() -> EgressClient {
    EgressClient::new(Arc::new(EgressPolicy::allow_all()), Duration::from_secs(5)).unwrap()
}

async fn titles(provider: &dyn SearchProvider) -> (Vec<String>, SearchAnswer) {
    let query = SearchQuery::new("kill a task");
    let answer = provider.search_report(&client(), &query).await.unwrap();
    (answer.hits.iter().map(|hit| hit.title.clone()).collect(), answer)
}

#[tokio::test]
async fn results_close_in_meaning_move_up_and_the_others_keep_their_relative_order() {
    let reranked = SemanticRerank::new(Arc::new(Five), Arc::new(Meaning { fail: false }));
    let (titles, answer) = titles(&reranked).await;
    assert_eq!(
        titles,
        [
            "Stopping a service",
            "Ending a running program",
            "Process list",
            "Cooking",
            "Gardening"
        ]
    );
    // Scores are per-mille of the best, best first.
    let scores: Vec<u16> = answer.hits.iter().map(|hit| hit.score.unwrap()).collect();
    assert_eq!(scores[0], 1000);
    assert!(scores.windows(2).all(|pair| pair[0] >= pair[1]), "{scores:?}");
}

#[tokio::test]
async fn an_embedder_that_fails_leaves_the_providers_order_untouched() {
    let reranked = SemanticRerank::new(Arc::new(Five), Arc::new(Meaning { fail: true }));
    let (titles, _) = titles(&reranked).await;
    assert_eq!(
        titles,
        [
            "Stopping a service",
            "Process list",
            "Cooking",
            "Ending a running program",
            "Gardening"
        ]
    );
}

#[tokio::test]
async fn a_weight_of_zero_is_no_reranking_and_the_wrapper_speaks_for_its_provider() {
    let reranked = SemanticRerank::new(Arc::new(Five), Arc::new(Meaning { fail: false })).with_weight(0.0);
    let (titles, _) = titles(&reranked).await;
    assert_eq!(titles[1], "Process list");
    assert_eq!(reranked.name(), "five");
    assert_eq!(reranked.note().as_deref(), Some("a note"));
    assert!(reranked.covers(Vertical::News) && !reranked.covers(Vertical::Web));
}
