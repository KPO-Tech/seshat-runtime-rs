//! Crawling a site, bounded: `web_crawl` reads a few pages, `web_map` lists where its pages are, `web_sitemap` reads
//! what the site publishes for crawlers.
//!
//! The crawl is a breadth-first walk of the links of a seed page, staying on its host unless told otherwise, under
//! `robots.txt` (see [`crate::robots`]), and bounded four ways: pages, depth, characters and the call's cancellation.
//! Every page is read the way `web_fetch` reads one (its main content as Markdown), so a crawl answers with reading
//! material; `web_map` is for the addresses alone. What most of the crawl's pages share at their two ends (a menu, a
//! banner, a footer) is left out of each page: it is the site's furniture, not the pages' own text.
//!
//! Nothing here invents a site's structure: the frontier is the site's own links, and the map is its sitemaps plus its
//! seed page. A page a site hides from crawlers is not read, and a site without `robots.txt` is not a site without
//! limits — the bounds above are always the caller's.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::time::Duration;

use reqwest::Url;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

use crate::fetch::{Fetched, Page, RenderMode, WebFetch, mark};
use crate::robots::Robots;
use crate::sitemap;

/// The agent name a site's `robots.txt` sees.
const AGENT: &str = "seshat-runtime-rs";

/// The pages one `web_crawl` reads when the model does not say.
pub const CRAWL_PAGES: usize = 5;
/// The most pages one `web_crawl` may read.
pub const MAX_CRAWL_PAGES: usize = 25;
/// The deepest `web_crawl` goes from its seed.
pub const MAX_CRAWL_DEPTH: usize = 3;
/// The characters one page keeps in a crawl's answer when the model does not say.
pub const CRAWL_PAGE_CHARS: usize = 4_000;
/// The characters a whole crawl returns: a crawl must not fill the model's context.
pub const CRAWL_CHARS: usize = 60_000;
/// The addresses `web_map` lists when the model does not say.
pub const MAP_URLS: usize = 200;
/// The most addresses `web_map` may list.
pub const MAX_MAP_URLS: usize = 2_000;
/// The addresses `web_sitemap` returns when the model does not say.
pub const SITEMAP_URLS: usize = 1_000;
/// The most addresses `web_sitemap` may return.
pub const MAX_SITEMAP_URLS: usize = 5_000;
/// The sitemap documents one call reads at most.
pub const MAX_SITEMAPS: usize = 20;
/// The sitemap documents a call reads when the model does not say.
const SITEMAP_DOCS: usize = 10;
/// The most bytes read from one sitemap, compressed or not.
const SITEMAP_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes read from a `robots.txt`.
const ROBOTS_BYTES: usize = 512 * 1024;
/// The pause between two requests to one host when `robots.txt` asks for none: a crawl is a guest.
const POLITE_DELAY: Duration = Duration::from_millis(100);
/// The hosts a crawl may visit when it is allowed off its seed host.
const MAX_CRAWL_HOSTS: usize = 4;
/// The redirects followed from one address before the crawl gives up on it.
const MAX_REDIRECTS: usize = 5;
/// The pages a crawl needs before it can tell a site's furniture from a page's own text.
const FURNITURE_PAGES: usize = 3;
/// The share of a crawl's pages a line must sit on to be that furniture, in fifths (`3/5`, 60 %).
const FURNITURE_FIFTHS: usize = 3;

/// The arguments of `web_crawl`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebCrawlArgs {
    /// Where to start, `http` or `https`.
    pub url: String,
    /// The most pages to read. Default: 5; at most 25.
    pub max_pages: Option<usize>,
    /// How many links away from the start to go. Default: 1; at most 3.
    pub max_depth: Option<usize>,
    /// Whether to stay on the start's host. Default: true.
    pub same_site: Option<bool>,
    /// The most characters kept per page. Default: 4000, inside a 60000-character budget for the whole crawl.
    pub max_chars: Option<usize>,
    /// Only follow addresses matching one of these patterns (`*` is a wildcard, plain text is a substring).
    pub include: Option<Vec<String>>,
    /// Never follow addresses matching one of these patterns.
    pub exclude: Option<Vec<String>>,
}

/// The arguments of `web_map`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebMapArgs {
    /// The site to map, `http` or `https`.
    pub url: String,
    /// The most addresses to list. Default: 200; at most 2000.
    pub max_urls: Option<usize>,
    /// Only list addresses matching one of these patterns (`*` is a wildcard, plain text is a substring).
    pub include: Option<Vec<String>>,
    /// Never list addresses matching one of these patterns.
    pub exclude: Option<Vec<String>>,
    /// Only list addresses containing this text, case-insensitively.
    pub search: Option<String>,
}

/// The arguments of `web_sitemap`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebSitemapArgs {
    /// A site, or one of its sitemaps, `http` or `https`.
    pub url: String,
    /// The most addresses to return. Default: 1000; at most 5000.
    pub max_urls: Option<usize>,
    /// The most sitemap documents to read (an index's children included). Default: 10; at most 20.
    pub max_sitemaps: Option<usize>,
}

/// What one crawl was asked to do.
struct Plan {
    max_pages: usize,
    max_depth: usize,
    same_site: bool,
    per_page: usize,
    include: Vec<String>,
    exclude: Vec<String>,
}

/// A page a crawl read.
struct Crawled {
    url: String,
    title: Option<String>,
    description: Option<String>,
    depth: usize,
    chars: usize,
    links: usize,
    text: String,
}

/// What one crawl found.
#[derive(Default)]
struct Report {
    pages: Vec<Crawled>,
    failures: Vec<(String, String)>,
    chars: usize,
    cut: bool,
    cancelled: bool,
    depth: usize,
    delay: Option<Duration>,
}

/// Crawls a site from one page, under `robots.txt` and the caller's bounds.
#[derive(Clone, Debug)]
pub struct WebCrawl {
    fetch: WebFetch,
}

impl WebCrawl {
    /// The tool, reading pages as `fetch` does and sharing its cache.
    #[must_use]
    pub fn new(fetch: WebFetch) -> Self {
        Self { fetch }
    }

    // One breadth-first pass: the frontier, the rules of each host and the budget are one state, and splitting them
    // would pass the same four collections to every helper.
    #[allow(clippy::too_many_lines)]
    async fn read(&self, seed: &Url, plan: &Plan, ctx: &ToolContext) -> Report {
        let mut report = Report::default();
        let mut rules: HashMap<String, Robots> = HashMap::new();
        let seed_rules = fetch_rules(&self.fetch, seed, ctx).await;
        let origin = seed.origin().ascii_serialization();
        if !seed_rules.allows(seed.as_str()) {
            report.failures.push((
                seed.to_string(),
                "robots.txt disallows this page, so it was not read".to_owned(),
            ));
            return report;
        }
        report.delay = seed_rules.crawl_delay();
        rules.insert(origin, seed_rules);

        let mut queue: VecDeque<(Url, usize)> = VecDeque::new();
        queue.push_back((seed.clone(), 0));
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(key(seed));
        let mut landed: HashSet<String> = HashSet::new();
        let mut requests = 0_usize;

        while let Some((url, depth)) = queue.pop_front() {
            if report.pages.len() >= plan.max_pages {
                report.cut = true;
                break;
            }
            if ctx.cancel.is_cancelled() {
                report.cancelled = true;
                break;
            }
            if requests > 0 {
                let wait = rules
                    .get(&url.origin().ascii_serialization())
                    .and_then(Robots::crawl_delay)
                    .unwrap_or(POLITE_DELAY);
                tokio::select! {
                    () = ctx.cancel.cancelled() => {
                        report.cancelled = true;
                        break;
                    }
                    () = tokio::time::sleep(wait) => {}
                }
            }
            requests += 1;
            let page = match self.follow(&url, seed, plan, &mut rules, ctx).await {
                Ok(page) => page,
                Err(problem) => {
                    report.failures.push((url.to_string(), problem));
                    continue;
                }
            };
            // A redirect may land on a page the frontier holds already.
            if !landed.insert(key_of(&page.final_url)) {
                continue;
            }
            let room = CRAWL_CHARS.saturating_sub(report.chars);
            if room == 0 {
                report.cut = true;
                break;
            }
            let total = page.content.chars().count();
            let take = plan.per_page.min(room);
            let text: String = page.content.chars().take(take).collect();
            if total > take {
                report.cut = true;
            }
            report.chars += text.chars().count();
            report.depth = report.depth.max(depth);
            report.pages.push(Crawled {
                url: page.final_url.clone(),
                title: page.title.clone(),
                description: page.metadata.description.clone(),
                depth,
                chars: total,
                links: page.links.len(),
                text,
            });
            if depth >= plan.max_depth {
                continue;
            }
            let mut candidates: Vec<Url> = Vec::new();
            for link in &page.links {
                let Ok(link) = Url::parse(&link.url) else {
                    continue;
                };
                if plan.same_site && bare_host(&link) != bare_host(seed) {
                    continue;
                }
                if !crawlable(&link)
                    || !wanted(link.as_str(), &plan.include, &plan.exclude, None)
                    || visited.contains(&key(&link))
                {
                    continue;
                }
                // A crawl allowed off its host still visits a handful of them, not the whole web.
                if !plan.same_site
                    && !rules.contains_key(&link.origin().ascii_serialization())
                    && rules.len() >= MAX_CRAWL_HOSTS
                {
                    continue;
                }
                candidates.push(link);
            }
            for candidate in candidates {
                let origin = candidate.origin().ascii_serialization();
                if !rules.contains_key(&origin) {
                    if rules.len() >= MAX_CRAWL_HOSTS {
                        continue;
                    }
                    let fetched = fetch_rules(&self.fetch, &candidate, ctx).await;
                    rules.insert(origin.clone(), fetched);
                }
                if !rules.get(&origin).is_some_and(|rules| rules.allows(candidate.as_str())) {
                    continue;
                }
                if visited.insert(key(&candidate)) {
                    queue.push_back((candidate, depth + 1));
                }
            }
        }
        report
    }
}

impl WebCrawl {
    /// The page at `url`, following redirects only where the crawl is allowed to go: every hop is checked against the
    /// site (its host) and its `robots.txt` **before** it is requested. A server that sends a crawl off its site or to
    /// a page it hides from crawlers gets nothing read, and the answer says so.
    async fn follow(
        &self,
        url: &Url,
        seed: &Url,
        plan: &Plan,
        rules: &mut HashMap<String, Robots>,
        ctx: &ToolContext,
    ) -> Result<Page, String> {
        let mut current = url.clone();
        let mut hops = 0;
        loop {
            match self.fetch.page_unfollowed(current.as_str(), ctx).await? {
                Fetched::Page(page) => return Ok(*page),
                Fetched::Redirect(target) => {
                    hops += 1;
                    if hops > MAX_REDIRECTS {
                        return Err(format!("it redirects more than {MAX_REDIRECTS} times: not read"));
                    }
                    let target =
                        Url::parse(&target).map_err(|_| "it redirects to an address that cannot be read".to_owned())?;
                    if plan.same_site && bare_host(&target) != bare_host(seed) {
                        return Err(format!(
                            "it redirects to {target}, outside {}: not read",
                            bare_host(seed)
                        ));
                    }
                    if !allowed(&self.fetch, rules, &target, ctx).await {
                        return Err(format!(
                            "it redirects to {target}, which robots.txt disallows: not read"
                        ));
                    }
                    current = target;
                }
            }
        }
    }
}

/// What reading a site's sitemaps found.
#[derive(Default)]
struct SitemapRead {
    entries: Vec<sitemap::Entry>,
    documents: Vec<String>,
    failures: Vec<(String, String)>,
    more: bool,
    cancelled: bool,
}

// The path is lower-cased before it is compared, so a plain comparison is the case-insensitive one.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
async fn read_sitemaps(
    fetch: &WebFetch,
    seed: &Url,
    ctx: &ToolContext,
    max_urls: usize,
    max_docs: usize,
) -> SitemapRead {
    let mut read = SitemapRead::default();
    let mut docs: VecDeque<Url> = VecDeque::new();
    let mut seen_docs: HashSet<String> = HashSet::new();
    let path = seed.path().to_ascii_lowercase();
    if path.ends_with(".xml") || path.ends_with(".xml.gz") || path.contains("sitemap") {
        docs.push_back(seed.clone());
        seen_docs.insert(key(seed));
    } else {
        let robots = fetch_rules(fetch, seed, ctx).await;
        for line in robots.sitemaps() {
            if let Ok(url) = Url::parse(line)
                && seen_docs.insert(key(&url))
            {
                docs.push_back(url);
            }
        }
        // Many sites publish a sitemap without naming it in their robots.txt.
        if let Ok(root) = seed.join("/sitemap.xml")
            && seen_docs.insert(key(&root))
        {
            docs.push_back(root);
        }
    }
    let mut seen_entries: HashSet<String> = HashSet::new();
    while let Some(doc) = docs.pop_front() {
        if read.documents.len() >= max_docs || read.entries.len() >= max_urls {
            read.more = true;
            break;
        }
        if ctx.cancel.is_cancelled() {
            read.cancelled = true;
            break;
        }
        let raw = match fetch.raw(doc.as_str(), ctx, SITEMAP_BYTES).await {
            Ok(raw) if (200..300).contains(&raw.status) => raw,
            Ok(raw) => {
                read.failures
                    .push((doc.to_string(), format!("the server answered {}", raw.status)));
                continue;
            }
            Err(problem) => {
                read.failures.push((doc.to_string(), problem));
                continue;
            }
        };
        // A site answering an unknown address with its HTML page is not publishing a sitemap.
        if raw.content_type.contains("html") {
            read.failures
                .push((doc.to_string(), "the answer is a web page, not a sitemap".to_owned()));
            continue;
        }
        let Some(text) = sitemap::decode(&raw.body, SITEMAP_BYTES) else {
            read.failures
                .push((doc.to_string(), "the sitemap could not be read".to_owned()));
            continue;
        };
        read.documents.push(doc.to_string());
        let index = sitemap::is_index(&text);
        // A sitemap should give absolute addresses; a relative one is read against the document, as a browser
        // would, rather than dropped.
        for entry in sitemap::entries(&text) {
            if index {
                if let Ok(child) = doc.join(&entry.url)
                    && seen_docs.insert(key(&child))
                {
                    docs.push_back(child);
                }
                continue;
            }
            if read.entries.len() >= max_urls {
                read.more = true;
                break;
            }
            let url = doc.join(&entry.url).map_or(entry.url.clone(), |url| url.to_string());
            if let Ok(parsed) = Url::parse(&url)
                && seen_entries.insert(key(&parsed))
            {
                read.entries.push(sitemap::Entry {
                    url,
                    lastmod: entry.lastmod,
                });
            }
        }
    }
    read
}

impl TypedTool for WebCrawl {
    type Args = WebCrawlArgs;

    fn name(&self) -> &'static str {
        "web_crawl"
    }

    fn description(&self) -> &'static str {
        "Crawl a site from one page: a bounded breadth-first walk of its links, on its host unless told otherwise, \
         reading each page as Markdown (its main content) under robots.txt. Bounded by pages (default 5), depth \
         (default 1) and characters; a page that fails is reported without failing the crawl. Use web_map for the \
         addresses alone, web_sitemap for what the site publishes to crawlers."
    }

    async fn run(&self, args: WebCrawlArgs, ctx: &ToolContext) -> ToolOutput {
        let seed = match address(&args.url) {
            Ok(url) => url,
            Err(problem) => return ToolOutput::error(problem),
        };
        let plan = Plan {
            max_pages: args.max_pages.unwrap_or(CRAWL_PAGES).clamp(1, MAX_CRAWL_PAGES),
            max_depth: args.max_depth.unwrap_or(1).min(MAX_CRAWL_DEPTH),
            same_site: args.same_site.unwrap_or(true),
            per_page: args.max_chars.unwrap_or(CRAWL_PAGE_CHARS).clamp(200, 20_000),
            include: args.include.unwrap_or_default(),
            exclude: args.exclude.unwrap_or_default(),
        };
        let report = self.read(&seed, &plan, ctx).await;
        if report.pages.is_empty() {
            let mut text = format!("No page of {} was read.\n", bare_host(&seed));
            for (url, problem) in &report.failures {
                let _ = writeln!(text, "Failed: {url} — {problem}");
            }
            return mark(ToolOutput::error(text.trim_end().to_owned()));
        }
        let (text, data) = render(&seed, &plan, &report);
        let mut output = ToolOutput::text(text);
        output.structured = Some(data);
        mark(output)
    }

    fn read_only(&self) -> bool {
        true
    }
}

/// Lists a site's addresses from its sitemaps and its seed page, without reading every page.
#[derive(Clone, Debug)]
pub struct WebMap {
    fetch: WebFetch,
}

impl WebMap {
    /// The tool, reading as `fetch` does and sharing its cache.
    #[must_use]
    pub fn new(fetch: WebFetch) -> Self {
        Self { fetch }
    }
}

impl TypedTool for WebMap {
    type Args = WebMapArgs;

    fn name(&self) -> &'static str {
        "web_map"
    }

    fn description(&self) -> &'static str {
        "List the addresses of a site without reading its pages: its sitemaps (when it publishes any, through \
         robots.txt or /sitemap.xml) and the links of the seed page, filtered by patterns. Use it to find the pages \
         worth reading, then web_fetch or web_fetch_batch on them."
    }

    async fn run(&self, args: WebMapArgs, ctx: &ToolContext) -> ToolOutput {
        let seed = match address(&args.url) {
            Ok(url) => url,
            Err(problem) => return ToolOutput::error(problem),
        };
        let max_urls = args.max_urls.unwrap_or(MAP_URLS).clamp(1, MAX_MAP_URLS);
        let include = args.include.unwrap_or_default();
        let exclude = args.exclude.unwrap_or_default();
        let search = args
            .search
            .as_deref()
            .map(str::trim)
            .filter(|search| !search.is_empty());
        let mut found: Vec<String> = Vec::new();
        let mut listed: HashSet<String> = HashSet::new();
        let mut sources: Vec<&str> = Vec::new();
        let mut failures: Vec<(String, String)> = Vec::new();

        // The sitemaps first: they know the pages a link walk cannot see.
        let sitemaps = read_sitemaps(&self.fetch, &seed, ctx, max_urls, SITEMAP_DOCS).await;
        if !sitemaps.documents.is_empty() {
            sources.push("sitemap");
        }
        failures.extend(sitemaps.failures);
        let host = bare_host(&seed);
        for entry in sitemaps.entries {
            if found.len() >= max_urls {
                break;
            }
            let Ok(url) = Url::parse(&entry.url) else {
                continue;
            };
            if bare_host(&url) != host || !wanted(&entry.url, &include, &exclude, search) || !listed.insert(key(&url)) {
                continue;
            }
            found.push(entry.url);
        }
        // Then what the page itself points to.
        if found.len() < max_urls {
            match self.fetch.page(seed.as_str(), RenderMode::Http, ctx).await {
                Ok((page, _)) => {
                    sources.push("page");
                    for link in page.links {
                        if found.len() >= max_urls {
                            break;
                        }
                        let Ok(url) = Url::parse(&link.url) else {
                            continue;
                        };
                        if bare_host(&url) != host
                            || !content_address(&url)
                            || !wanted(&link.url, &include, &exclude, search)
                            || !listed.insert(key(&url))
                        {
                            continue;
                        }
                        found.push(link.url);
                    }
                }
                Err(problem) => failures.push((seed.to_string(), problem)),
            }
        }
        if found.is_empty() {
            let mut text = format!("No address was found for {}.", bare_host(&seed));
            for (url, problem) in &failures {
                let _ = write!(text, "\nFailed: {url} — {problem}");
            }
            return mark(ToolOutput::error(text));
        }
        let mut text = format!("# Addresses of {host}: {}\n\n", found.len());
        for url in &found {
            let _ = writeln!(text, "{url}");
        }
        let cut = found.len() >= max_urls;
        if cut {
            let _ = write!(
                text,
                "\n[... cut at {max_urls} addresses; raise max_urls or narrow include]"
            );
        }
        let mut output = ToolOutput::text(text);
        output.structured = Some(json!({
            "url": seed.as_str(),
            "host": host,
            "urls": found,
            "count": found.len(),
            "sources": sources,
            "sitemaps": sitemaps.documents,
            "failed": failures.iter().map(|(url, problem)| json!({"url": url, "error": problem})).collect::<Vec<_>>(),
            "cut": cut,
        }));
        mark(output)
    }

    fn read_only(&self) -> bool {
        true
    }
}

/// Reads a site's sitemaps, following an index of them.
#[derive(Clone, Debug)]
pub struct WebSitemap {
    fetch: WebFetch,
}

impl WebSitemap {
    /// The tool, reading as `fetch` does and sharing its cache.
    #[must_use]
    pub fn new(fetch: WebFetch) -> Self {
        Self { fetch }
    }
}

impl TypedTool for WebSitemap {
    type Args = WebSitemapArgs;

    fn name(&self) -> &'static str {
        "web_sitemap"
    }

    fn description(&self) -> &'static str {
        "Read what a site publishes for crawlers: its sitemap (the address given, or the one its robots.txt names, \
         or /sitemap.xml), following an index of sitemaps, with each address's last modification when the sitemap \
         states it. Use it before web_fetch_batch to see which pages a site offers; a site may publish none."
    }

    async fn run(&self, args: WebSitemapArgs, ctx: &ToolContext) -> ToolOutput {
        let seed = match address(&args.url) {
            Ok(url) => url,
            Err(problem) => return ToolOutput::error(problem),
        };
        let max_urls = args.max_urls.unwrap_or(SITEMAP_URLS).clamp(1, MAX_SITEMAP_URLS);
        let max_docs = args.max_sitemaps.unwrap_or(SITEMAP_DOCS).clamp(1, MAX_SITEMAPS);
        let sitemaps = read_sitemaps(&self.fetch, &seed, ctx, max_urls, max_docs).await;
        if sitemaps.entries.is_empty() {
            let mut text = format!("{} publishes no sitemap address that could be read.", bare_host(&seed));
            for (url, problem) in &sitemaps.failures {
                let _ = write!(text, "\nFailed: {url} — {problem}");
            }
            return mark(ToolOutput::error(text));
        }
        let mut text = format!(
            "# Sitemap of {}: {} address{}\n\n",
            bare_host(&seed),
            sitemaps.entries.len(),
            if sitemaps.entries.len() == 1 { "" } else { "es" }
        );
        for entry in &sitemaps.entries {
            let _ = writeln!(text, "{}", entry.url);
            if let Some(lastmod) = &entry.lastmod {
                let _ = writeln!(text, "  last modified: {lastmod}");
            }
        }
        if sitemaps.more {
            let _ = write!(text, "\n[... cut at {max_urls} addresses or {max_docs} sitemaps]");
        }
        let mut output = ToolOutput::text(text);
        output.structured = Some(json!({
            "url": seed.as_str(),
            "host": bare_host(&seed),
            "entries": sitemaps.entries.iter().map(|entry| json!({
                "url": entry.url,
                "lastmod": entry.lastmod,
            })).collect::<Vec<_>>(),
            "count": sitemaps.entries.len(),
            "sitemaps": sitemaps.documents,
            "failed": sitemaps.failures.iter().map(|(url, problem)| json!({"url": url, "error": problem})).collect::<Vec<_>>(),
            "cut": sitemaps.more,
            "cancelled": sitemaps.cancelled,
        }));
        mark(output)
    }

    fn read_only(&self) -> bool {
        true
    }
}

/// The lines a crawl's pages share: the site's menu, its banner, its footer. A line is furniture when it sits on
/// most pages of the same crawl, so a sentence two of five pages happen to share stays where it was read.
///
/// The idea of comparing a crawl's pages to each other is Wigolo's (`src/crawl/dedup.ts`, AGPL-3.0), kept for what it
/// says and written here from scratch: no line of that project is used, and its block hashing, its stored per-domain
/// hashes and its Markdown splitting are left out (this cuts the two ends of a page, which is what a crawl's answer
/// needs, and never a block in the middle).
fn furniture_lines(pages: &[Crawled]) -> HashSet<String> {
    if pages.len() < FURNITURE_PAGES {
        return HashSet::new();
    }
    let needed = (pages.len() * FURNITURE_FIFTHS).div_ceil(5).max(FURNITURE_PAGES);
    let mut pages_per_line: HashMap<&str, usize> = HashMap::new();
    for page in pages {
        let mut on_this_page = HashSet::new();
        for line in page.text.lines() {
            let line = line.trim();
            if !line.is_empty() && on_this_page.insert(line) {
                *pages_per_line.entry(line).or_default() += 1;
            }
        }
    }
    pages_per_line
        .into_iter()
        .filter(|&(_, count)| count >= needed)
        .map(|(line, _)| line.to_owned())
        .collect()
}

/// `text` without the furniture at its two ends. Only the ends are cut: a shared line in the middle of a page is that
/// page's own (a section title its pages have in common, a table's repeated header).
fn without_furniture(text: &str, furniture: &HashSet<String>) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let furniture_or_blank = |line: &&str| line.trim().is_empty() || furniture.contains(line.trim());
    let start = lines
        .iter()
        .position(|line| !furniture_or_blank(line))
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !furniture_or_blank(line))
        .map_or(start, |at| at + 1);
    lines[start..end].join("\n")
}

/// The crawl's answer: what was read, and why it stopped where it did.
fn render(seed: &Url, plan: &Plan, report: &Report) -> (String, Value) {
    let host = bare_host(seed);
    let mut text = format!(
        "# Crawl of {host}: {} page{}\n\n",
        report.pages.len(),
        if report.pages.len() == 1 { "" } else { "s" }
    );
    let furniture = furniture_lines(&report.pages);
    if !furniture.is_empty() {
        let _ = writeln!(
            text,
            "[... {} line{} that most pages of this crawl share (menu, banner, footer) left out of each page]\n",
            furniture.len(),
            if furniture.len() == 1 { "" } else { "s" }
        );
    }
    for page in &report.pages {
        let _ = writeln!(text, "## {}", page.url);
        if let Some(title) = &page.title {
            let _ = writeln!(text, "Title: {title}");
        }
        if let Some(description) = &page.description {
            let _ = writeln!(text, "Description: {description}");
        }
        let _ = writeln!(text, "Depth: {}\n", page.depth);
        let read = page.text.chars().count();
        let body = without_furniture(&page.text, &furniture);
        let shown = body.chars().count();
        text.push_str(&body);
        if page.chars > read {
            let _ = write!(text, "\n\n[... cut at {shown} of {} characters]", page.chars);
        }
        text.push_str("\n\n");
    }
    if report.cut {
        let _ = writeln!(
            text,
            "[... stopped at {} pages or {CRAWL_CHARS} characters; narrow the crawl or read a page on its own]",
            plan.max_pages
        );
    }
    if report.cancelled {
        let _ = writeln!(text, "[... the crawl was cancelled]");
    }
    for (url, problem) in &report.failures {
        let _ = writeln!(text, "Failed: {url} — {problem}");
    }
    let data = json!({
        "seed": seed.as_str(),
        "host": host,
        "pages": report.pages.iter().map(|page| json!({
            "url": page.url,
            "title": page.title,
            "description": page.description,
            "depth": page.depth,
            "chars": page.chars,
            "links": page.links,
        })).collect::<Vec<_>>(),
        "count": report.pages.len(),
        "failed": report.failures.iter().map(|(url, problem)| json!({"url": url, "error": problem})).collect::<Vec<_>>(),
        "chars": report.chars,
        "cut": report.cut,
        "cancelled": report.cancelled,
        "max_pages": plan.max_pages,
        "max_depth": plan.max_depth,
        "crawl_delay_ms": report.delay.map(|delay| delay.as_millis()),
    });
    (text.trim_end().to_owned(), data)
}

/// Whether `url` may be read: its site's `robots.txt`, fetched at most once per origin and for at most
/// [`MAX_CRAWL_HOSTS`] origins per crawl.
async fn allowed(fetch: &WebFetch, rules: &mut HashMap<String, Robots>, url: &Url, ctx: &ToolContext) -> bool {
    let origin = url.origin().ascii_serialization();
    if !rules.contains_key(&origin) {
        if rules.len() >= MAX_CRAWL_HOSTS {
            return false;
        }
        let fetched = fetch_rules(fetch, url, ctx).await;
        rules.insert(origin.clone(), fetched);
    }
    rules.get(&origin).is_some_and(|rules| rules.allows(url.as_str()))
}

/// The rules of `page`'s site; a site with no readable `robots.txt` allows everything.
async fn fetch_rules(fetch: &WebFetch, page: &Url, ctx: &ToolContext) -> Robots {
    let Ok(robots_url) = page.join("/robots.txt") else {
        return Robots::default();
    };
    match fetch.raw(robots_url.as_str(), ctx, ROBOTS_BYTES).await {
        Ok(raw) if (200..300).contains(&raw.status) => {
            let text = sitemap::decode(&raw.body, ROBOTS_BYTES).unwrap_or_default();
            Robots::parse(&text, AGENT)
        }
        _ => Robots::default(),
    }
}

/// `text` as an address a crawl may start from: its fragment dropped, `http` or `https` only.
fn address(text: &str) -> Result<Url, String> {
    let text = text.trim();
    let mut url = Url::parse(text).map_err(|_| format!("`{text}` is not an address"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(format!("`{text}` is not an http or https address"));
    }
    url.set_fragment(None);
    Ok(url)
}

/// The host as two pages of one site share it: case-insensitive, `www.` included or not.
fn bare_host(url: &Url) -> String {
    url.host_str()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_ascii_lowercase()
}

/// What an address is, for deduplication: no fragment.
fn key(url: &Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    url.to_string()
}

fn key_of(url: &str) -> String {
    Url::parse(url).map_or_else(|_| url.to_owned(), |url| key(&url))
}

/// Whether an address is a page rather than a file: no stylesheet, script, image, archive or document.
fn content_address(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    let last = path.rsplit('/').next().unwrap_or_default();
    match last.rsplit_once('.') {
        Some((_, extension)) => !ASSETS.iter().any(|known| known.eq_ignore_ascii_case(extension)),
        None => true,
    }
}

/// Whether a crawl should follow an address: a page, and not a login, a cart or an administration screen.
fn crawlable(url: &Url) -> bool {
    if !content_address(url) {
        return false;
    }
    let path = url.path().to_ascii_lowercase();
    !path.split('/').any(|part| !part.is_empty() && UTILITY.contains(&part))
}

/// Whether an address passes the caller's include and exclude patterns, and its search words when given.
fn wanted(url: &str, include: &[String], exclude: &[String], search: Option<&str>) -> bool {
    if !include.is_empty() && !include.iter().any(|pattern| glob(pattern, url)) {
        return false;
    }
    if exclude.iter().any(|pattern| glob(pattern, url)) {
        return false;
    }
    match search {
        Some(search) => url.to_ascii_lowercase().contains(&search.to_ascii_lowercase()),
        None => true,
    }
}

/// Whether `pattern` matches `text`: plain text is a substring, `*` matches any run of characters anywhere.
fn glob(pattern: &str, text: &str) -> bool {
    let pattern = pattern.trim().to_ascii_lowercase();
    if pattern.is_empty() {
        return true;
    }
    if !pattern.contains('*') {
        return text.to_ascii_lowercase().contains(&pattern);
    }
    wildcard(&format!("*{pattern}*"), &text.to_ascii_lowercase())
}

/// The classic greedy wildcard match, where `*` matches any run of characters.
fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < text.len() {
        if pi < pattern.len() && pattern[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < pattern.len() && pattern[pi] == text[ti] {
            pi += 1;
            ti += 1;
        } else if let Some((star_pi, star_ti)) = star {
            pi = star_pi + 1;
            ti = star_ti + 1;
            star = Some((star_pi, star_ti + 1));
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// The file extensions a page's path ends with: what a crawl leaves to `web_fetch`.
const ASSETS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "svg", "webp", "ico", "bmp", "avif", "css", "js", "mjs", "map", "json", "xml", "rss",
    "atom", "txt", "pdf", "zip", "gz", "tar", "bz2", "7z", "rar", "exe", "dmg", "pkg", "deb", "rpm", "apk", "ipa",
    "mp4", "avi", "mov", "wmv", "flv", "webm", "mkv", "mp3", "wav", "ogg", "m4a", "aac", "woff", "woff2", "ttf", "otf",
    "eot",
];

/// The path segments that name a screen rather than a page.
const UTILITY: &[&str] = &[
    "login",
    "logout",
    "signin",
    "signup",
    "register",
    "cart",
    "checkout",
    "wp-admin",
    "wp-login.php",
];

#[cfg(test)]
mod tests {
    use super::{
        Crawled, Plan, WebCrawl, WebMap, WebSitemap, address, bare_host, content_address, crawlable, furniture_lines,
        glob, key, wanted, without_furniture,
    };
    use crate::fetch::WebFetch;
    use seshat_agent_tools::TypedTool;
    use std::sync::Arc;

    fn tool() -> WebCrawl {
        WebCrawl::new(WebFetch::new(Arc::new(seshat_core_egress::EgressPolicy::default())).unwrap())
    }

    #[test]
    fn only_web_addresses_are_crawled() {
        assert_eq!(address("https://a.test/x#part").unwrap().as_str(), "https://a.test/x");
        assert!(address("ftp://a.test/x").is_err());
        assert!(address("not an address").is_err());
        assert_eq!(bare_host(&address("https://WWW.A.test/").unwrap()), "a.test");
    }

    #[test]
    fn files_and_utility_screens_are_left_to_other_tools() {
        let page = |url: &str| content_address(&address(url).unwrap());
        assert!(page("https://a.test/article"));
        assert!(page("https://a.test/blog/2026/post.html"));
        assert!(!page("https://a.test/style.css"));
        assert!(!page("https://a.test/logo.PNG"));
        assert!(!page("https://a.test/sitemap.xml"));
        let follow = |url: &str| crawlable(&address(url).unwrap());
        assert!(follow("https://a.test/article"));
        assert!(!follow("https://a.test/login?next=/"));
        assert!(!follow("https://a.test/wp-admin/"));
    }

    #[test]
    fn patterns_are_substrings_or_wildcards() {
        assert!(glob("/blog/", "https://a.test/blog/post"));
        assert!(glob("https://a.test/*/post", "https://a.test/blog/post"));
        assert!(!glob("https://a.test/*/post", "https://a.test/blog/other"));
        assert!(glob("*.test/blog/*", "https://a.test/blog/post"));
        assert!(glob("", "anything"));
        let includes = vec!["*/blog/*".to_owned()];
        assert!(wanted("https://a.test/blog/post", &includes, &[], None));
        assert!(!wanted("https://a.test/shop/x", &includes, &[], None));
        let excludes = vec!["/shop/".to_owned()];
        assert!(!wanted("https://a.test/shop/x", &[], &excludes, None));
        assert!(wanted("https://a.test/blog/post", &[], &excludes, Some("post")));
        assert!(!wanted("https://a.test/blog/post", &[], &[], Some("photo")));
    }

    #[test]
    fn the_three_tools_are_read_only_and_named() {
        assert_eq!(tool().name(), "web_crawl");
        let fetch = WebFetch::new(Arc::new(seshat_core_egress::EgressPolicy::default())).unwrap();
        assert_eq!(WebMap::new(fetch.clone()).name(), "web_map");
        assert_eq!(WebSitemap::new(fetch).name(), "web_sitemap");
        assert!(tool().read_only());
        assert!(WebMap::new(WebFetch::new(Arc::default()).unwrap()).read_only());
        assert!(WebSitemap::new(WebFetch::new(Arc::default()).unwrap()).read_only());
    }

    fn page(url: &str, text: &str) -> Crawled {
        Crawled {
            url: url.to_owned(),
            title: None,
            description: None,
            depth: 1,
            chars: text.chars().count(),
            links: 0,
            text: text.to_owned(),
        }
    }

    #[test]
    fn what_most_pages_share_is_the_sites_furniture() {
        let pages = vec![
            page("https://a.test/1", "Home | Docs\nArticle one\nCopyright A.test"),
            page("https://a.test/2", "Home | Docs\nArticle two\nCopyright A.test"),
            page("https://a.test/3", "Home | Docs\nArticle three\nCopyright A.test"),
            // One page of four does not carry the menu: three of four still make it furniture.
            page("https://a.test/4", "Article four\nCopyright A.test"),
        ];
        let shared = furniture_lines(&pages);
        assert!(shared.contains("Home | Docs"), "{shared:?}");
        assert!(shared.contains("Copyright A.test"), "{shared:?}");
        assert!(!shared.contains("Article one"), "{shared:?}");
        let trimmed = without_furniture(&pages[0].text, &shared);
        assert_eq!(trimmed, "Article one");

        // Two pages of four is not most of them: what they share stays.
        let half = vec![
            page("https://a.test/1", "Menu\nOne\nShared line"),
            page("https://a.test/2", "Menu\nTwo\nShared line"),
            page("https://a.test/3", "Menu\nThree\nElsewhere"),
            page("https://a.test/4", "Menu\nFour\nElsewhere"),
        ];
        let shared = furniture_lines(&half);
        assert_eq!(shared.iter().collect::<Vec<_>>(), vec!["Menu"], "{shared:?}");
    }

    #[test]
    fn only_the_ends_of_a_page_are_cut() {
        let shared: std::collections::HashSet<String> = ["Menu".to_owned(), "Footer".to_owned()].into_iter().collect();
        // A shared line in the middle is the page's own (a section title, a table's header).
        assert_eq!(
            without_furniture("\nMenu\n\nTitle\nTable | Header\n\nFooter\n", &shared),
            "Title\nTable | Header"
        );
        assert_eq!(without_furniture("Menu\nFooter", &shared), "");
        assert_eq!(without_furniture("Only text", &shared), "Only text");
        // A crawl too small to tell furniture from text cuts nothing.
        let two = vec![
            page("https://a.test/1", "Menu\nOne"),
            page("https://a.test/2", "Menu\nTwo"),
        ];
        assert!(furniture_lines(&two).is_empty());
    }

    #[test]
    fn a_plan_is_bounded() {
        let plan = Plan {
            max_pages: 5,
            max_depth: 1,
            same_site: true,
            per_page: 4_000,
            include: Vec::new(),
            exclude: Vec::new(),
        };
        assert!(plan.max_pages <= super::MAX_CRAWL_PAGES && plan.max_depth <= super::MAX_CRAWL_DEPTH);
        assert_eq!(key(&address("https://a.test/x#y").unwrap()), "https://a.test/x");
    }
}
