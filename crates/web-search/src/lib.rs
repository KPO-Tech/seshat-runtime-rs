//! Web search for the Seshat agent library: [`WebSearch`] (`web_search`, providers tried in order), the providers with a
//! key (`Brave`, `Exa`, `Jina`, `LangSearch`, `SearXng`, `Tavily`) and [`KeylessSearch`] for the case with none.
//!
//! Both go through `seshat-core-egress`: the host's policy decides where they may go.
//!
//! Without a key, `web_search` runs [`KeylessSearch`]: a meta-search over independent indexes (Bing, through
//! `DuckDuckGo` and `Bing` itself; Mojeek's own crawler) and three vertical sources (`Wikipedia`, Stack Overflow,
//! Hacker News). Their orders are fused per index family, results that talk about another subject are dropped and
//! counted, and the answer says when it found little instead of padding the list.
//!
//! ```no_run
//! use std::sync::Arc;
//! use seshat_agent_tools::ToolRegistry;
//! use seshat_web_search::{KeylessSearch, SearchProvider, WebSearch};
//!
//! # fn build() -> seshat_core_types::Result<()> {
//! let egress = Arc::new(seshat_core_egress::EgressPolicy::default());
//! let mut tools = ToolRegistry::new();
//! let providers: Vec<Arc<dyn SearchProvider>> = vec![Arc::new(KeylessSearch::new())];
//! tools.register_typed(WebSearch::new(egress, providers)?)?;
//! # Ok(())
//! # }
//! ```

mod keyless;
mod search;
#[cfg(feature = "semantic")]
mod semantic;
mod serp;

pub use keyless::{KeylessSearch, SearchHealth, rerank_lexically};
pub use search::{
    Brave, CACHE_FOR, EngineOutcome, EngineReport, Exa, Freshness, HitSource, Jina, LangSearch, ReportFuture, SearXng,
    SearchAnswer, SearchCache, SearchEnd, SearchFuture, SearchGuard, SearchHit, SearchOutcome, SearchProvider,
    SearchQuery, SearchReport, Tavily, Vertical, WebSearch, WebSearchArgs, canonical, domain_of, relevance_in,
};
#[cfg(feature = "semantic")]
pub use semantic::SemanticRerank;
/// The score a result must reach to be shown (`web_search` drops what is under it).
pub use seshat_web_fetch::query::RELEVANT_ENOUGH;
