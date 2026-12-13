//! Web tools for the Seshat agent library: [`WebFetch`] (`web_fetch`, a page as Markdown), and the bounded crawl:
//! [`WebCrawl`] (`web_crawl`, a few pages read from a starting point), [`WebMap`] (`web_map`, a site's addresses) and
//! [`WebSitemap`] (`web_sitemap`, what a site publishes for crawlers).
//!
//! They go through `seshat-core-egress`: the host's policy decides where they may go. `web_fetch` also keeps off local
//! addresses unless told otherwise, since the model chooses its URLs.
//!
//! The search (`web_search`) is the crate `seshat-web-search`, the headless browser `seshat-web-browser`: both build on
//! this one.
//!
//! ```no_run
//! use std::sync::Arc;
//! use seshat_agent_tools::ToolRegistry;
//! use seshat_web_fetch::WebFetch;
//!
//! # fn build() -> seshat_core_types::Result<()> {
//! let egress = Arc::new(seshat_core_egress::EgressPolicy::default());
//! let mut tools = ToolRegistry::new();
//! tools.register_typed(WebFetch::new(egress)?)?;
//! # Ok(())
//! # }
//! ```

mod batch;
mod crawl;
mod extract;
mod fetch;
#[doc(hidden)]
pub mod query;
mod render;
mod robots;
mod shield;
mod sitemap;
#[doc(hidden)]
pub mod text;

pub use batch::{BATCH_CHARS, MAX_BATCH_URLS, WebFetchBatch, WebFetchBatchArgs};
pub use crawl::{
    CRAWL_CHARS, CRAWL_PAGE_CHARS, CRAWL_PAGES, MAP_URLS, MAX_CRAWL_DEPTH, MAX_CRAWL_PAGES, MAX_MAP_URLS,
    MAX_SITEMAP_URLS, MAX_SITEMAPS, SITEMAP_URLS, WebCrawl, WebCrawlArgs, WebMap, WebMapArgs, WebSitemap,
    WebSitemapArgs,
};
pub use extract::{Link, MAX_LINKS, Metadata, Reading, read_page};
pub use fetch::{
    DEFAULT_CHARS, FETCH_CACHE_FOR, FetchCache, MAX_CHARS, RENDER_CHOICE_FOR, RenderMode, WebFetch, WebFetchArgs,
    is_web_mark,
};

/// An HTML page as Markdown, read as `web_fetch` reads one: its main part, without what a reader does not see
/// (scripts, styles, forms, navigation...).
#[must_use]
pub fn html_to_markdown(html: &str) -> String {
    fetch::to_markdown(html)
}

pub use render::{PageRenderer, RenderFuture, RenderedPage};

/// What the browser crate shares with `web_fetch`: the mark put on what others wrote, and the reading of a page.
#[doc(hidden)]
pub mod shared {
    pub use crate::fetch::{EXTERNAL, mark, title_of, to_markdown};
    pub use crate::shield::END;
    pub use crate::{query, text};
}
