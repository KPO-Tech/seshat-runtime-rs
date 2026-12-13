//! `web_fetch_batch`: several pages in one call, each its own answer or its own error.

use std::fmt::Write as _;

use futures_util::StreamExt as _;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

use crate::fetch::{DEFAULT_CHARS, MAX_CHARS, RenderMode, WebFetch, mark};

/// The most addresses one call may ask for: a batch is a reading list, not a crawl.
pub const MAX_BATCH_URLS: usize = 10;
/// The most characters one call returns for all its pages together: a batch must not fill the model's context.
pub const BATCH_CHARS: usize = 60_000;
/// How many pages are read at once: enough to be quick, few enough not to hammer a host.
const CONCURRENCY: usize = 4;

/// The arguments of `web_fetch_batch`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebFetchBatchArgs {
    /// The pages to read, 1 to 10 addresses, `http` or `https`.
    pub urls: Vec<String>,
    /// The most characters per page. Default: 20000, shared out of a 60000-character budget for the whole call.
    pub max_chars: Option<usize>,
    /// How to read the pages, as `web_fetch` does: `auto` (default), `http` or `browser`.
    pub render_mode: Option<RenderMode>,
}

/// Reads several pages at once, each with its own result: one page failing says nothing about the others.
#[derive(Clone, Debug)]
pub struct WebFetchBatch {
    fetch: WebFetch,
}

impl WebFetchBatch {
    /// The tool, reading pages as `fetch` does and sharing its cache.
    #[must_use]
    pub fn new(fetch: WebFetch) -> Self {
        Self { fetch }
    }
}

impl TypedTool for WebFetchBatch {
    type Args = WebFetchBatchArgs;

    fn name(&self) -> &'static str {
        "web_fetch_batch"
    }

    fn description(&self) -> &'static str {
        "Read several web pages in one call (1 to 10 addresses), each as Markdown with its metadata, or with its \
         own error: one page failing does not fail the others. The pages are read at the same time, and the whole \
         answer is held to a character budget, so it is not a crawl: use it for a reading list found with \
         web_search, and web_crawl to explore a site."
    }

    async fn run(&self, args: WebFetchBatchArgs, ctx: &ToolContext) -> ToolOutput {
        let urls: Vec<String> = args
            .urls
            .into_iter()
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
            .collect();
        if urls.is_empty() {
            return ToolOutput::error("no address to read: give 1 to 10 `urls`");
        }
        if urls.len() > MAX_BATCH_URLS {
            return ToolOutput::error(format!(
                "{} addresses were given, and one call reads at most {MAX_BATCH_URLS}: keep the ones that matter",
                urls.len()
            ));
        }
        let mode = args.render_mode.unwrap_or_default();
        // Each page gets an equal share of the call's budget, and never more than it asked for.
        let asked = args.max_chars.unwrap_or(DEFAULT_CHARS).clamp(1, MAX_CHARS);
        let per_page = asked.min(BATCH_CHARS / urls.len()).max(500);

        let max_bytes = self.fetch.max_bytes();
        let reads = futures_util::stream::iter(urls.into_iter().map(|url| {
            let url = url.clone();
            async move {
                let page = self.fetch.page(&url, mode, ctx).await;
                (url, page)
            }
        }))
        .buffered(CONCURRENCY)
        .collect::<Vec<_>>()
        .await;

        let mut text = String::new();
        let mut pages = Vec::with_capacity(reads.len());
        let mut failed = 0_usize;
        for (url, read) in reads {
            match read {
                Ok((page, from_cache)) => {
                    let (body, cut, total) = crate::fetch::page_text(&page, per_page, max_bytes);
                    let _ = writeln!(text, "## {url}\n{body}\n");
                    pages.push(json!({
                        "url": url,
                        "final_url": page.final_url,
                        "status": page.status,
                        "fetched_at": crate::text::rfc3339(page.fetched_at),
                        "title": page.title,
                        "content_type": page.content_type,
                        "cached": from_cache,
                        "rendered": page.rendered.name(),
                        "chars": total,
                        "cut": cut,
                        "metadata": {
                            "title": page.metadata.title,
                            "description": page.metadata.description,
                            "canonical": page.metadata.canonical,
                            "language": page.metadata.language,
                            "published": page.metadata.published,
                            "site": page.metadata.site,
                            "author": page.metadata.author,
                        },
                        "links": page
                            .links
                            .iter()
                            .map(|link| json!({"url": link.url, "text": link.text}))
                            .collect::<Vec<_>>(),
                        "error": null,
                    }));
                }
                Err(problem) => {
                    failed += 1;
                    let _ = writeln!(text, "## {url}\nFailed: {problem}\n");
                    pages.push(json!({
                        "url": url,
                        "error": problem,
                    }));
                }
            }
        }
        if failed == pages.len() {
            // Nothing was read: an error says so better than a page of failures.
            return mark(ToolOutput::error(text.trim_end().to_owned()));
        }
        let mut output = ToolOutput::text(text.trim_end().to_owned());
        output.structured = Some(json!({
            "pages": pages,
            "read": pages.len() - failed,
            "failed": failed,
            "chars_per_page": per_page,
        }));
        mark(output)
    }

    fn read_only(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_BATCH_URLS, WebFetchBatch, WebFetchBatchArgs};
    use crate::fetch::WebFetch;
    use seshat_agent_tools::TypedTool;

    #[test]
    fn the_call_is_bounded_and_read_only() {
        assert_eq!(MAX_BATCH_URLS, 10);
        let args = WebFetchBatchArgs {
            urls: vec!["https://a.test/".to_owned()],
            max_chars: None,
            render_mode: None,
        };
        assert!(args.urls.len() <= MAX_BATCH_URLS);
        let tool = WebFetchBatch::new(
            WebFetch::new(std::sync::Arc::new(seshat_core_egress::EgressPolicy::default())).unwrap(),
        );
        assert_eq!(tool.name(), "web_fetch_batch");
        assert!(tool.read_only());
    }
}
