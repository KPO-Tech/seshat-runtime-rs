//! Memory search by meaning (phase 20.3). [`Semantic`] wraps the memory store: everything is the store's own, except that a
//! write also keeps the vector of the text, and a search looks by meaning first (the vectors of the memories against the
//! vector of the question), then by words for what the meaning left room for. Recall and the agent's memory tools take their
//! store from the host, so both gain it without knowing.
//!
//! What the measurement (phase 20, French set) says, and the rules that follow:
//! - by meaning alone, the right memory was in the first five for 94 % to 100 % of questions, against 71 % by words; fused
//!   with equal weights the two were worse than meaning alone: meaning comes first and the words only complete it;
//! - no similarity floor separates "nothing relevant" from "a little relevant" (the right memory's cosine went from 0.41 up,
//!   an unrelated question's best from 0.33 to 0.48, with `bge-m3`): a memory must stand out from the others *for that
//!   question*, by [`MIN_Z`] standard deviations above the mean score of the scope; half the unrelated questions still get
//!   their nearest memory, which the recall's character budget bounds;
//! - the first call of a model costs seconds: a vector is made when a memory is written, and what is missing is made a few at
//!   a time at search, for at most [`BACKFILL_WAIT`], never holding a turn longer.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use seshat_agent_memory::{Filter, Memories, Memory, MemoryFuture, MemoryId, NewMemory, Scope};
use seshat_core_egress::EgressClient;
use seshat_model_embed::{Embedder, Kind, OllamaEmbedder, OpenAiEmbedder, cosine};
use seshat_model_local::ollama::OllamaEngine;
use seshat_web_search::{SearchProvider, SemanticRerank};

use crate::host::Host;
use crate::models::providers::ProviderKind;

/// How many standard deviations above the mean score of a scope a memory must be to count as a match by meaning.
const MIN_Z: f32 = 2.5;
/// Fewer vectors than this have no distribution to stand out from: the search is by words.
const MIN_VECTORS: usize = 8;
/// How many memories one search embeds when some have no vector yet.
const BACKFILL_BATCH: usize = 16;
/// The longest a search waits for them, and for the vector of the question.
const BACKFILL_WAIT: Duration = Duration::from_secs(4);
const QUERY_WAIT: Duration = Duration::from_secs(8);
/// How long the connection to an embeddings server may take.
const CONNECT: Duration = Duration::from_secs(10);

/// What a check of an embedder found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EmbedderCheck {
    /// How many numbers a vector of the model has.
    pub dims: usize,
    /// How long the call took, in milliseconds (the first one after a pause includes the model's loading).
    pub millis: u64,
}

/// The memory store with vectors.
pub(crate) struct Semantic {
    inner: Arc<dyn Memories>,
    embedder: Arc<dyn Embedder>,
}

impl Semantic {
    pub(crate) fn new(inner: Arc<dyn Memories>, embedder: Arc<dyn Embedder>) -> Self {
        Self { inner, embedder }
    }

    /// Makes and keeps the vector of a memory; a failure leaves the memory without one, found by words until the next search
    /// makes it.
    async fn index(&self, id: MemoryId, content: &str) {
        if let Ok(vectors) = self.embedder.embed(&[content.to_owned()], Kind::Document).await
            && let Some(vector) = vectors.first()
        {
            let _ = self.inner.put_vector(id, self.embedder.model(), vector).await;
        }
    }

    /// Embeds a few of the memories that have no vector yet.
    async fn backfill(&self, scopes: &[Scope]) {
        let Ok(todo) = self
            .inner
            .without_vector(scopes, self.embedder.model(), BACKFILL_BATCH)
            .await
        else {
            return;
        };
        if todo.is_empty() {
            return;
        }
        let texts: Vec<String> = todo.iter().map(|memory| memory.content.clone()).collect();
        if let Ok(vectors) = self.embedder.embed(&texts, Kind::Document).await {
            for (memory, vector) in todo.iter().zip(&vectors) {
                let _ = self.inner.put_vector(memory.id, self.embedder.model(), vector).await;
            }
        }
    }

    /// The memories that stand out for the question, the nearest first; `None` when there is not enough to compare.
    async fn by_meaning(&self, scopes: &[Scope], text: &str, limit: usize) -> Option<Vec<Memory>> {
        let _ = tokio::time::timeout(BACKFILL_WAIT, self.backfill(scopes)).await;
        let vectors = self.inner.vectors(scopes, self.embedder.model()).await.ok()?;
        if vectors.len() < MIN_VECTORS {
            return None;
        }
        let question = tokio::time::timeout(QUERY_WAIT, self.embedder.embed(&[text.to_owned()], Kind::Query))
            .await
            .ok()?
            .ok()?;
        let question = question.first()?;
        let scored: Vec<(MemoryId, f32)> = vectors
            .iter()
            .map(|(id, vector)| (*id, cosine(question, vector)))
            .collect();
        let (mean, deviation) = mean_and_deviation(scored.iter().map(|(_, score)| *score));
        if deviation <= f32::EPSILON {
            return None;
        }
        let mut standing: Vec<(MemoryId, f32)> = scored
            .into_iter()
            .filter(|(_, score)| (score - mean) / deviation >= MIN_Z)
            .collect();
        standing.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut found = Vec::new();
        for (id, _) in standing.into_iter().take(limit) {
            if let Ok(Some(memory)) = self.inner.get(scopes, id).await {
                found.push(memory);
            }
        }
        Some(found)
    }
}

// A handful of scores: the count is far below what an `f32` holds exactly.
#[allow(clippy::cast_precision_loss)]
fn mean_and_deviation(scores: impl Iterator<Item = f32> + Clone) -> (f32, f32) {
    let count = scores.clone().count() as f32;
    if count == 0.0 {
        return (0.0, 0.0);
    }
    let mean = scores.clone().sum::<f32>() / count;
    let variance = scores.map(|score| (score - mean).powi(2)).sum::<f32>() / count;
    (mean, variance.sqrt())
}

impl Memories for Semantic {
    fn add(&self, new: NewMemory) -> MemoryFuture<'_, Memory> {
        Box::pin(async move {
            let memory = self.inner.add(new).await?;
            self.index(memory.id, &memory.content).await;
            Ok(memory)
        })
    }

    fn get<'a>(&'a self, scopes: &'a [Scope], id: MemoryId) -> MemoryFuture<'a, Option<Memory>> {
        self.inner.get(scopes, id)
    }

    fn list<'a>(&'a self, scopes: &'a [Scope], filter: &'a Filter) -> MemoryFuture<'a, Vec<Memory>> {
        self.inner.list(scopes, filter)
    }

    fn by_key<'a>(&'a self, scope: &'a Scope, key: &'a str) -> MemoryFuture<'a, Option<Memory>> {
        self.inner.by_key(scope, key)
    }

    fn search<'a>(&'a self, scopes: &'a [Scope], text: &'a str, limit: usize) -> MemoryFuture<'a, Vec<Memory>> {
        Box::pin(async move {
            let mut found = self.by_meaning(scopes, text, limit).await.unwrap_or_default();
            if found.len() < limit {
                // What the meaning did not name: the words, after it, never in its place.
                for memory in self.inner.search(scopes, text, limit).await? {
                    if found.len() < limit && !found.iter().any(|seen| seen.id == memory.id) {
                        found.push(memory);
                    }
                }
            }
            Ok(found)
        })
    }

    fn supersede(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory> {
        Box::pin(async move {
            let memory = self.inner.supersede(old, new).await?;
            self.index(memory.id, &memory.content).await;
            Ok(memory)
        })
    }

    fn propose(&self, old: MemoryId, new: NewMemory) -> MemoryFuture<'_, Memory> {
        self.inner.propose(old, new)
    }

    fn resolve<'a>(&'a self, scope: &'a Scope, id: MemoryId, keep_new: bool) -> MemoryFuture<'a, bool> {
        self.inner.resolve(scope, id, keep_new)
    }

    fn retire<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool> {
        self.inner.retire(scope, id)
    }

    fn delete<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, bool> {
        self.inner.delete(scope, id)
    }

    fn history<'a>(&'a self, scope: &'a Scope, id: MemoryId) -> MemoryFuture<'a, Vec<Memory>> {
        self.inner.history(scope, id)
    }

    fn clear<'a>(&'a self, scope: &'a Scope) -> MemoryFuture<'a, usize> {
        self.inner.clear(scope)
    }

    fn put_vector<'a>(&'a self, id: MemoryId, model: &'a str, vector: &'a [f32]) -> MemoryFuture<'a, ()> {
        self.inner.put_vector(id, model, vector)
    }

    fn vectors<'a>(&'a self, scopes: &'a [Scope], model: &'a str) -> MemoryFuture<'a, Vec<(MemoryId, Vec<f32>)>> {
        self.inner.vectors(scopes, model)
    }

    fn without_vector<'a>(
        &'a self,
        scopes: &'a [Scope],
        model: &'a str,
        limit: usize,
    ) -> MemoryFuture<'a, Vec<Memory>> {
        self.inner.without_vector(scopes, model, limit)
    }
}

impl Host {
    /// The embedder the person chose (the `embedding_model` preference, `{"provider": ..., "model": ...}`): a local Ollama, or a
    /// provider that speaks `OpenAI`'s embeddings. `None` when none is chosen or it cannot be built (no key, a kind that has no
    /// embeddings): the memory is then searched by words alone.
    pub(crate) fn embedder(&self) -> Option<Arc<dyn Embedder>> {
        let prefs = self.preferences();
        let chosen = prefs.get("embedding_model")?;
        let provider = chosen
            .get("provider")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())?;
        let model = chosen.get("model").and_then(Value::as_str).filter(|m| !m.is_empty())?;
        self.build_embedder(provider, model).ok()
    }

    /// `providers`, each put in order of meaning as well as of rank, when the person asked for it (the
    /// `semantic_rerank` web search preference, off unless set) and chose an embedder. The question and the results' short texts
    /// go to that embedder, which may be a remote provider: that is why it is a choice and not a consequence of having one.
    pub(crate) fn rerank_search(&self, providers: Vec<Arc<dyn SearchProvider>>) -> Vec<Arc<dyn SearchProvider>> {
        let wanted = self.web_search().prefs().is_ok_and(|prefs| prefs.semantic_rerank);
        let Some(embedder) = wanted.then(|| self.embedder()).flatten() else {
            return providers;
        };
        providers
            .into_iter()
            .map(|provider| Arc::new(SemanticRerank::new(provider, Arc::clone(&embedder))) as Arc<dyn SearchProvider>)
            .collect()
    }

    /// The embedder of `model` at `provider`.
    ///
    /// # Errors
    /// There is no such provider, its kind has no embeddings (only a local Ollama and the providers that speak `OpenAI`'s have),
    /// it needs a key that is not set, or the client cannot be built.
    pub(crate) fn build_embedder(&self, provider: &str, model: &str) -> seshat_core_types::Result<Arc<dyn Embedder>> {
        let providers = self.providers();
        let config = providers.get(provider)?.ok_or_else(|| {
            seshat_core_types::Error::new(
                seshat_core_types::ErrorKind::InvalidInput,
                format!("there is no provider `{provider}`"),
            )
        })?;
        let client = EgressClient::new(Arc::clone(&self.egress), CONNECT)?;
        match config.kind {
            ProviderKind::Ollama => Ok(Arc::new(OllamaEmbedder::new(
                OllamaEngine::new(client, &config.base_url),
                model,
            ))),
            ProviderKind::OpenAi => {
                let key = providers.api_key(&config, self.catalog.as_deref(), |name| std::env::var(name).ok())?;
                if key.is_none() && !config.is_local() {
                    return Err(seshat_core_types::Error::new(
                        seshat_core_types::ErrorKind::Auth,
                        format!("`{}` has no key: set it in the provider's settings", config.name),
                    ));
                }
                Ok(Arc::new(OpenAiEmbedder::new(client, &config.base_url, key, model)))
            }
            _ => Err(seshat_core_types::Error::new(
                seshat_core_types::ErrorKind::InvalidInput,
                format!(
                    "`{}` has no embeddings here: choose a local Ollama or a provider that speaks OpenAI's API",
                    config.name
                ),
            )),
        }
    }

    /// Asks `model` at `provider` for the vector of a short text: whether it answers, how long, and how many numbers a vector
    /// has. The settings page shows it, so that a wrong choice is seen at once instead of the search quietly staying on words.
    ///
    /// # Errors
    /// As building the embedder, or the engine or provider does not answer.
    pub async fn check_embedder(&self, provider: &str, model: &str) -> seshat_core_types::Result<EmbedderCheck> {
        let embedder = self.build_embedder(provider, model)?;
        let started = std::time::Instant::now();
        let vectors = embedder.embed(&["bonjour".to_owned()], Kind::Query).await?;
        let dims = vectors.first().map_or(0, Vec::len);
        if dims == 0 {
            return Err(seshat_core_types::Error::new(
                seshat_core_types::ErrorKind::Provider,
                "the model answered with an empty vector",
            ));
        }
        Ok(EmbedderCheck {
            dims,
            millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    /// The memory store as the agent and the recall use it: with vectors when an embedder is chosen, as it is otherwise.
    pub(crate) fn searching_memory(&self) -> Option<Arc<dyn Memories>> {
        let store = self.memory_store.clone()?;
        Some(match self.embedder() {
            Some(embedder) => Arc::new(Semantic::new(store, embedder)),
            None => store,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mean_and_the_deviation_of_scores() {
        let (mean, deviation) = mean_and_deviation([1.0_f32, 2.0, 3.0, 4.0].into_iter());
        assert!((mean - 2.5).abs() < 1e-6 && (deviation - 1.118_034).abs() < 1e-5);
        assert_eq!(mean_and_deviation(std::iter::empty()), (0.0, 0.0));
    }

    use seshat_agent_memory::{Category, Origin};
    use seshat_agent_store::SqliteStore;
    use seshat_model_embed::EmbedFuture;

    /// Meaning as a few concept axes: a text's vector counts the words of each concept it holds, so that two texts of one
    /// concept are near without sharing a word. `fail` makes it refuse, like a server that is down.
    struct Concepts {
        fail: bool,
    }

    const AXES: [&[&str]; 4] = [
        &["terrain", "parcelle", "lot", "foncier"],
        &["prix", "cout", "tarif", "cher"],
        &["code", "test", "commit", "clippy"],
        &["cuisine", "riz", "recette", "poisson"],
    ];

    impl Embedder for Concepts {
        #[allow(clippy::unnecessary_literal_bound)]
        fn model(&self) -> &str {
            "concepts"
        }

        fn embed<'a>(&'a self, texts: &'a [String], _kind: Kind) -> EmbedFuture<'a, Vec<Vec<f32>>> {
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
                        let lower = text.to_lowercase();
                        #[allow(clippy::cast_precision_loss)]
                        let mut vector: Vec<f32> = AXES
                            .iter()
                            .map(|axis| axis.iter().filter(|word| lower.contains(**word)).count() as f32)
                            .collect();
                        // a little of everything, so that no vector is empty and unrelated ones are not exactly orthogonal
                        for x in &mut vector {
                            *x += 0.01;
                        }
                        vector
                    })
                    .collect())
            })
        }
    }

    fn fact(scope: &Scope, text: &str) -> NewMemory {
        NewMemory::new(scope.clone(), Category::Semantic, "fact", text, Origin::Stated)
    }

    const NOISE: [&str; 8] = [
        "Le test du navigateur est lent.",
        "Un commit propre pour le dépôt.",
        "Clippy doit passer avant le code.",
        "La recette du riz au poisson.",
        "La cuisine du dimanche est longue.",
        "Le prix du transport monte.",
        "Un tarif cher pour le forage.",
        "Le tarif de la main d'œuvre baisse.",
    ];

    async fn world(embedder: Arc<dyn Embedder>) -> (Arc<dyn Memories>, Semantic, Scope) {
        let raw: Arc<dyn Memories> = Arc::new(SqliteStore::open_in_memory().unwrap());
        let semantic = Semantic::new(Arc::clone(&raw), embedder);
        let ana = Scope::User("ana".into());
        for text in NOISE {
            semantic.add(fact(&ana, text)).await.unwrap();
        }
        (raw, semantic, ana)
    }

    #[tokio::test]
    async fn a_question_finds_the_memory_of_its_meaning_without_a_shared_word() {
        let (raw, semantic, ana) = world(Arc::new(Concepts { fail: false })).await;
        let land = semantic
            .add(fact(&ana, "Les terrains de Diamniadio sont chers."))
            .await
            .unwrap();
        // Written through the wrapper: its vector is already there.
        assert_eq!(
            raw.vectors(std::slice::from_ref(&ana), "concepts").await.unwrap().len(),
            9
        );
        // "parcelle" is not in the memory, "terrain" is: by words alone there is nothing, by meaning there is the memory.
        assert!(
            raw.search(std::slice::from_ref(&ana), "parcelle", 5)
                .await
                .unwrap()
                .is_empty()
        );
        let found = semantic
            .search(std::slice::from_ref(&ana), "parcelle", 5)
            .await
            .unwrap();
        assert_eq!(found.first().map(|m| m.id), Some(land.id), "{found:?}");
    }

    #[tokio::test]
    async fn the_words_complete_the_meaning_and_memories_written_before_the_embedder_are_embedded_at_search() {
        let raw: Arc<dyn Memories> = Arc::new(SqliteStore::open_in_memory().unwrap());
        let ana = Scope::User("ana".into());
        for text in NOISE {
            raw.add(fact(&ana, text)).await.unwrap();
        }
        raw.add(fact(&ana, "Le titre foncier de Soundiata est en règle."))
            .await
            .unwrap();
        assert!(
            raw.vectors(std::slice::from_ref(&ana), "concepts")
                .await
                .unwrap()
                .is_empty()
        );
        let semantic = Semantic::new(Arc::clone(&raw), Arc::new(Concepts { fail: false }));
        let found = semantic
            .search(std::slice::from_ref(&ana), "Soundiata", 5)
            .await
            .unwrap();
        assert!(
            found.iter().any(|m| m.content.contains("Soundiata")),
            "found by its word: {found:?}"
        );
        assert_eq!(
            raw.vectors(std::slice::from_ref(&ana), "concepts").await.unwrap().len(),
            9,
            "embedded by the search"
        );
    }

    #[tokio::test]
    async fn without_enough_vectors_or_with_a_server_down_the_search_is_by_words() {
        let raw: Arc<dyn Memories> = Arc::new(SqliteStore::open_in_memory().unwrap());
        let ana = Scope::User("ana".into());
        raw.add(fact(&ana, "Le terrain de Pikine est inondable."))
            .await
            .unwrap();
        let few = Semantic::new(Arc::clone(&raw), Arc::new(Concepts { fail: false }));
        let found = few.search(std::slice::from_ref(&ana), "terrain", 5).await.unwrap();
        assert_eq!(
            found.len(),
            1,
            "one vector is nothing to stand out from: the words answer"
        );
        let (_raw, down, ana2) = world(Arc::new(Concepts { fail: true })).await;
        let found = down.search(std::slice::from_ref(&ana2), "tarif", 5).await.unwrap();
        assert!(found.iter().any(|m| m.content.contains("tarif")), "{found:?}");
    }

    #[tokio::test]
    async fn a_retired_memory_is_no_longer_found_by_meaning() {
        let (_raw, semantic, ana) = world(Arc::new(Concepts { fail: false })).await;
        let land = semantic.add(fact(&ana, "Le lot foncier est cher.")).await.unwrap();
        assert!(
            !semantic
                .search(std::slice::from_ref(&ana), "parcelle", 5)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(semantic.retire(&ana, land.id).await.unwrap());
        assert!(
            semantic
                .search(std::slice::from_ref(&ana), "parcelle", 5)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
