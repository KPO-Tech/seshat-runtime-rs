//! Semantic reranking of search results (feature `semantic`).
//!
//! The words decide which results stay and, with BM25, where close ones stand ([`crate::rerank_lexically`]); they cannot
//! tell that a page about "ending a process" answers a question about "killing a task". [`SemanticRerank`] wraps a
//! provider and, when its answer is in, asks an [`Embedder`] for the vector of the question and of each result's title
//! and snippet, then fuses two orders by reciprocal rank: the provider's, and the one by cosine similarity. Both count
//! about the same (`weight` 1.0), so a page the provider put second and the meaning puts first moves up, while one that
//! only looks close in meaning does not jump over the provider's best.
//!
//! It is a refinement, never a condition: an embedder that fails, is slow (eight seconds) or answers something else than
//! one vector per text leaves the provider's order as it was. Only the question and the results' short texts are sent.

use std::sync::Arc;
use std::time::Duration;

use seshat_core_egress::EgressClient;
use seshat_model_embed::{Embedder, Kind, cosine};

use crate::search::{ReportFuture, SearchFuture, SearchProvider, SearchQuery, Vertical};

/// The results reordered: the first ones, where the order matters. The rest keep their places behind them.
const RERANKED: usize = 30;
/// The characters of a result's title and snippet that are embedded.
const TEXT_CHARS: usize = 600;
/// How long the embedder is waited for.
const EMBED_WITHIN: Duration = Duration::from_secs(8);
/// Reciprocal rank fusion's constant, the keyless search's.
const RRF_K: f64 = 60.0;

/// A search provider whose results are put in order of meaning as well as of rank.
pub struct SemanticRerank {
    inner: Arc<dyn SearchProvider>,
    embedder: Arc<dyn Embedder>,
    weight: f64,
}

impl std::fmt::Debug for SemanticRerank {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SemanticRerank")
            .field("provider", &self.inner.name())
            .field("model", &self.embedder.model())
            .finish_non_exhaustive()
    }
}

impl SemanticRerank {
    /// Reranks what `inner` finds with `embedder`, the similarity counting as much as the provider's own order.
    #[must_use]
    pub fn new(inner: Arc<dyn SearchProvider>, embedder: Arc<dyn Embedder>) -> Self {
        Self {
            inner,
            embedder,
            weight: 1.0,
        }
    }

    /// How much the similarity counts against the provider's order (1.0 by default, 0 turns it off).
    #[must_use]
    pub fn with_weight(mut self, weight: f64) -> Self {
        self.weight = weight.max(0.0);
        self
    }

    /// The similarity of the question to each of the first results, or `None` when the embedder did not give one vector
    /// per text in time.
    async fn similarities(&self, query: &str, texts: &[String]) -> Option<Vec<f32>> {
        let asked = [query.to_owned()];
        let both = futures_util::future::join(
            self.embedder.embed(&asked, Kind::Query),
            self.embedder.embed(texts, Kind::Document),
        );
        let (question, documents) = tokio::time::timeout(EMBED_WITHIN, both).await.ok()?;
        let question = question.ok()?;
        let documents = documents.ok()?;
        let question = question.first()?;
        (documents.len() == texts.len()).then(|| documents.iter().map(|vector| cosine(question, vector)).collect())
    }
}

/// The order the first results take: their indexes, best first. `similarity[i]` is how close result `i` is in meaning;
/// the provider's rank of `i` is `i`.
fn order(similarity: &[f32], weight: f64) -> Vec<(usize, f64)> {
    let mut by_meaning: Vec<usize> = (0..similarity.len()).collect();
    by_meaning.sort_by(|a, b| similarity[*b].total_cmp(&similarity[*a]));
    let mut meaning_rank = vec![0_usize; similarity.len()];
    for (rank, index) in by_meaning.into_iter().enumerate() {
        meaning_rank[index] = rank;
    }
    let mut scored: Vec<(usize, f64)> = (0..similarity.len())
        .map(|index| {
            #[allow(clippy::cast_precision_loss)] // a rank below thirty
            let (own, meaning) = (index as f64, meaning_rank[index] as f64);
            (index, 1.0 / (RRF_K + own + 1.0) + weight / (RRF_K + meaning + 1.0))
        })
        .collect();
    // Stable: results of equal score keep the provider's order.
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

/// The text of a result that is embedded.
fn text_of(hit: &crate::search::SearchHit) -> String {
    format!("{}. {}", hit.title, hit.snippet)
        .chars()
        .take(TEXT_CHARS)
        .collect()
}

impl SearchProvider for SemanticRerank {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move { Ok(self.search_report(http, query).await?.hits) })
    }

    fn search_report<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> ReportFuture<'a> {
        Box::pin(async move {
            let mut answer = self.inner.search_report(http, query).await?;
            let count = answer.hits.len().min(RERANKED);
            if count < 2 || self.weight <= 0.0 {
                return Ok(answer);
            }
            let texts: Vec<String> = answer.hits[..count].iter().map(text_of).collect();
            let Some(similarity) = self.similarities(&query.query, &texts).await else {
                return Ok(answer);
            };
            let scored = order(&similarity, self.weight);
            let best = scored.first().map_or(1.0, |(_, score)| *score);
            let mut slots: Vec<Option<crate::search::SearchHit>> = answer.hits.drain(..count).map(Some).collect();
            let rest = std::mem::take(&mut answer.hits);
            for (index, score) in scored {
                if let Some(mut hit) = slots[index].take() {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 1000
                    let per_mille = (score / best * 1000.0).round() as u16;
                    hit.score = Some(per_mille);
                    answer.hits.push(hit);
                }
            }
            answer.hits.extend(rest);
            Ok(answer)
        })
    }

    fn note(&self) -> Option<String> {
        self.inner.note()
    }

    fn covers(&self, vertical: Vertical) -> bool {
        self.inner.covers(vertical)
    }
}

#[cfg(test)]
mod tests {
    use super::order;

    #[test]
    fn a_page_the_meaning_puts_first_moves_up_without_jumping_the_whole_list() {
        // Five results; the fourth is the closest in meaning.
        let similarity = [0.2, 0.3, 0.1, 0.9, 0.0];
        let indexes: Vec<usize> = order(&similarity, 1.0).into_iter().map(|(index, _)| index).collect();
        assert_eq!(
            indexes[0], 0,
            "the provider's best, still close in meaning, stays first: {indexes:?}"
        );
        // Fourth for the provider, third once the meaning counts.
        assert_eq!(indexes.iter().position(|i| *i == 3), Some(2), "{indexes:?}");
        // A weight of zero is the provider's order.
        let same: Vec<usize> = order(&similarity, 0.0).into_iter().map(|(index, _)| index).collect();
        assert_eq!(same, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn equal_similarities_keep_the_providers_order() {
        let same: Vec<usize> = order(&[0.5; 4], 1.0).into_iter().map(|(index, _)| index).collect();
        assert_eq!(same, vec![0, 1, 2, 3]);
    }
}
