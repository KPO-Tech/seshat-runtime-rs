//! Reading an HTML page: its main content, its metadata and its links.
//!
//! The ideas come from what a reader does with a page (the Readability family, and the Apache-2.0 `vakra-dev/reader`
//! whose cleaning rules and metadata list were read as a reference); the code here is ours and uses one parser, `tl`,
//! the one already in the crate.
//!
//! Three jobs, in one pass over the DOM:
//!
//! 1. **Main content.** A page that marks its content (`<main>`, `<article>`, `role="main"`, a `#content`-like id or a
//!    content-like class) is read there. A page that marks nothing (most news sites, `WordPress` blogs, forums) is read
//!    in the block whose text is long and whose links are few: text length minus twice the link text, the score
//!    Readability made popular. Without that, `web_fetch` returned the whole page — menus, cookie banner, sidebar,
//!    comments — and the model paid for it in context.
//! 2. **Metadata**, only what the page states: title, description, canonical address, language, publication date, site
//!    name. Nothing is invented: a page that says nothing gives `None`.
//! 3. **Links**, resolved against the page's own address, deduplicated, `http`/`https` only. They are what a crawl or
//!    a `web_map` walks on, and what an agent follows next.

use std::collections::HashSet;

use tl::{HTMLTag, ParserOptions};

/// What a page says about itself, when it says it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    /// `<title>`, else `og:title`.
    pub title: Option<String>,
    /// `<meta name="description">`, else `og:description`.
    pub description: Option<String>,
    /// `<link rel="canonical">`, resolved against the page's address.
    pub canonical: Option<String>,
    /// `<html lang="…">`, as written.
    pub language: Option<String>,
    /// `article:published_time`, else the first `<time datetime>`.
    pub published: Option<String>,
    /// `og:site_name`, else the structured data's publisher.
    pub site: Option<String>,
    /// Who wrote it, when the page says: JSON-LD's `author`, as a name or a list of names.
    pub author: Option<String>,
}

impl Metadata {
    /// Whether it says nothing at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.canonical.is_none()
            && self.language.is_none()
            && self.published.is_none()
            && self.site.is_none()
            && self.author.is_none()
    }
}

/// A link of the page, as text and absolute address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Where it goes, absolute and without its fragment.
    pub url: String,
    /// What the reader sees of it, whitespace flattened.
    pub text: String,
}

/// A page read: its main part as HTML (to convert), its metadata and its links.
#[derive(Clone, Debug)]
pub struct Reading {
    /// The main part of the page, as HTML.
    pub main: String,
    /// What the page says about itself.
    pub metadata: Metadata,
    /// Where it points, in the page's order.
    pub links: Vec<Link>,
}

/// The most links kept: enough for a map or a crawl frontier, few enough for a context.
pub const MAX_LINKS: usize = 200;

/// The stack the reader runs on: `tl` walks and serializes a page's tree recursively, and a page can be deep (Wikipedia
/// measured 548 levels). The memory is reserved, not committed, so a page's depth costs nothing in memory; what every
/// page pays is the thread that carries the stack, 93 to 165 µs measured on Windows.
const READER_STACK: usize = 32 * 1024 * 1024;

/// Reads `html`, a page whose address is `page`.
///
/// The reading happens on a thread of its own, with a large stack reserved: a page is as deep as its markup, and
/// `tl`'s recursion follows that depth, not the caller's stack budget. The thread costs 93 to 165 µs per page
/// (measured), 0.01 to 0.13 % of a fetch that takes 99 to 1492 ms over the network, so it is taken for every page
/// rather than after a depth scan whose mistake would overflow the caller's stack.
///
/// # Panics
///
/// When the reading thread panics: the panic is passed on rather than hidden.
#[must_use]
pub fn read_page(html: &str, page: &str) -> Reading {
    // On a stack of its own, because the parser's recursion follows the page depth, not the caller's stack budget.
    on_reader_stack(|| read_page_in(html, page))
}

/// Runs `work` on a thread with the reader's stack ([`READER_STACK`]), for anything that walks a page's tree recursively:
/// the reading, and the conversion to Markdown, whose recursion follows the page's depth too.
///
/// # Panics
///
/// When `work` panics: the panic is passed on rather than hidden.
pub(crate) fn on_reader_stack<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    // The work waits in a slot both sides can reach: the thread takes it, or, when no thread can be made, the caller does.
    let slot = std::sync::Mutex::new(Some(work));
    let take = || slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    std::thread::scope(|scope| {
        let reader = std::thread::Builder::new()
            .name("page-reader".to_owned())
            .stack_size(READER_STACK)
            .spawn_scoped(scope, || take().map(|work| work()));
        let done = match reader {
            Ok(reader) => match reader.join() {
                Ok(done) => done,
                Err(panic) => std::panic::resume_unwind(panic),
            },
            // No thread could be made: the work runs here, as it did before.
            Err(_) => take().map(|work| work()),
        };
        done.unwrap_or_else(|| unreachable!("the work is taken once, by the thread or by the caller"))
    })
}

fn read_page_in(html: &str, page: &str) -> Reading {
    // Scripts, styles and other code blocks are gone before the parser sees them: an unquoted attribute inside one
    // comes back as text otherwise, and would be read as the page's content.
    let structured = read_json_ld(html);
    let cleaned = without_hidden(html);
    let html = cleaned.as_str();
    let Ok(dom) = tl::parse(html, ParserOptions::default()) else {
        // Not HTML at all (a text page served as HTML): the caller keeps it whole.
        return Reading {
            main: html.to_owned(),
            metadata: Metadata::default(),
            links: Vec::new(),
        };
    };
    let parser = dom.parser();
    let mut reading = Reading {
        main: html.to_owned(),
        metadata: Metadata::default(),
        links: Vec::new(),
    };
    let mut seen = HashSet::new();
    let mut canonical = None;
    let mut published_time = None;
    let mut first_time = None;

    for node in dom.nodes() {
        let Some(tag) = node.as_tag() else { continue };
        match tag_name(tag).as_str() {
            "html" => reading.metadata.language = attribute(tag, "lang"),
            "title" => {
                let title = flatten(&node.inner_text(parser));
                if !title.is_empty() {
                    reading.metadata.title = Some(title);
                }
            }
            "meta" => {
                let key = attribute(tag, "property").or_else(|| attribute(tag, "name"));
                let Some(content) = attribute(tag, "content") else {
                    continue;
                };
                let Some(key) = key.map(|key| key.to_ascii_lowercase()) else {
                    continue;
                };
                let content = flatten(&content);
                if content.is_empty() {
                    continue;
                }
                // The first statement of a field wins: a page that gives both `description` and `og:description` is
                // quoted once, as it wrote it first.
                let slot = match key.as_str() {
                    "description" | "og:description" => Some(&mut reading.metadata.description),
                    "og:title" => Some(&mut reading.metadata.title),
                    "og:site_name" => Some(&mut reading.metadata.site),
                    "author" => Some(&mut reading.metadata.author),
                    "article:published_time" => Some(&mut published_time),
                    _ => None,
                };
                if let Some(slot) = slot {
                    slot.get_or_insert(content);
                }
            }
            "link" => {
                if attribute(tag, "rel").is_some_and(|rel| rel.eq_ignore_ascii_case("canonical"))
                    && let Some(href) = attribute(tag, "href")
                {
                    canonical = resolve(page, &href);
                }
            }
            "time" => {
                if first_time.is_none() {
                    first_time = attribute(tag, "datetime").map(|value| flatten(&value));
                }
            }
            "a" => {
                let Some(href) = attribute(tag, "href") else { continue };
                if reading.links.len() >= MAX_LINKS {
                    continue;
                }
                let Some(url) = resolve(page, &href) else { continue };
                if !seen.insert(url.clone()) {
                    continue;
                }
                let text = flatten(&node.inner_text(parser));
                reading.links.push(Link {
                    url,
                    text: text.chars().take(160).collect(),
                });
            }
            _ => {}
        }
    }
    reading.metadata.canonical = canonical;
    reading.metadata.published = published_time.or(first_time).filter(|date| !date.is_empty());
    // What the page states in its markup wins; structured data only fills what it left unsaid.
    merge(&mut reading.metadata, structured);
    reading.main = main_html(&dom);
    reading
}

/// What a page's JSON-LD (`<script type="application/ld+json">`) states, when it states anything.
///
/// The values a page gives its search engines are the ones it stands by: headline, description, author, date and
/// publisher. Nothing is inferred: a field the data does not state stays `None`, and a block that is not JSON is
/// skipped. `@graph` and arrays of objects are walked, since a page may describe an article and its publisher apart.
fn read_json_ld(html: &str) -> Metadata {
    let mut metadata = Metadata::default();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(start) = lower[from..].find("<script") {
        let start = from + start;
        let Some(end) = lower[start..].find('>').map(|end| start + end) else {
            break;
        };
        let opening = &lower[start..end];
        let Some(close) = lower[end..].find("</script>").map(|close| end + close) else {
            break;
        };
        from = close + "</script>".len();
        if !opening.contains("application/ld+json") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&html[end + 1..close]) else {
            continue;
        };
        fill_json_ld(&mut metadata, &value);
    }
    metadata
}

/// Fills `metadata`'s empty fields from one JSON-LD value.
fn fill_json_ld(metadata: &mut Metadata, value: &serde_json::Value) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                fill_json_ld(metadata, item);
            }
        }
        serde_json::Value::Object(map) => {
            if let Some(graph) = map.get("@graph") {
                fill_json_ld(metadata, graph);
            }
            let text = |key: &str| {
                map.get(key)
                    .and_then(serde_json::Value::as_str)
                    .map(flatten)
                    .filter(|text| !text.is_empty())
            };
            metadata.title = metadata.title.take().or_else(|| text("headline"));
            metadata.description = metadata.description.take().or_else(|| text("description"));
            metadata.published = metadata
                .published
                .take()
                .or_else(|| text("datePublished").or_else(|| text("dateCreated")));
            metadata.site = metadata.site.take().or_else(|| map.get("publisher").and_then(names));
            metadata.author = metadata.author.take().or_else(|| map.get("author").and_then(names));
        }
        _ => {}
    }
}

/// The names a JSON-LD value gives: a string, an object with a `name`, or a list of either.
fn names(value: &serde_json::Value) -> Option<String> {
    fn one(value: &serde_json::Value) -> Option<String> {
        match value {
            serde_json::Value::String(name) => {
                let name = flatten(name);
                (!name.is_empty()).then_some(name)
            }
            serde_json::Value::Object(map) => map
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(flatten)
                .filter(|name| !name.is_empty()),
            _ => None,
        }
    }
    match value {
        serde_json::Value::Array(items) => {
            let names: Vec<String> = items.iter().filter_map(one).take(3).collect();
            (!names.is_empty()).then(|| names.join(", "))
        }
        other => one(other),
    }
}

/// Sets `slot` to `value` when it says nothing yet: what the page states first wins.
fn fill(slot: &mut Option<String>, value: Option<String>) {
    if slot.is_none() {
        *slot = value;
    }
}

/// Takes from `from` what `into` does not have.
fn merge(into: &mut Metadata, from: Metadata) {
    fill(&mut into.title, from.title);
    fill(&mut into.description, from.description);
    fill(&mut into.canonical, from.canonical);
    fill(&mut into.language, from.language);
    fill(&mut into.published, from.published);
    fill(&mut into.site, from.site);
    fill(&mut into.author, from.author);
}

/// The main part of the page as HTML: what the page marks, or the block that reads as an article.
fn main_html(dom: &tl::VDom<'_>) -> String {
    let parser = dom.parser();
    let mut sizes = Sizes::default();
    let chrome = chrome_mask(dom, parser);
    if let Some(marked) = marked_html(dom, parser, &mut sizes) {
        return marked;
    }
    unmarked_html(dom, parser, &mut sizes, &chrome)
}

/// Which nodes the page marks as chrome (`nav`, `sidebar`, `cookie`…), and everything inside them: the marked block is
/// chrome all the way down, whatever the names inside it (docs.rs' menu is a `div.container` inside a
/// `div.nav-container`, and its own class says nothing).
fn chrome_mask(dom: &tl::VDom<'_>, parser: &tl::Parser<'_>) -> Vec<bool> {
    let nodes = dom.nodes();
    let mut chrome = vec![false; nodes.len()];
    for node in nodes {
        let Some(tag) = node.as_tag() else { continue };
        if !is_chrome(tag) {
            continue;
        }
        if let Some((start, end)) = tag.children().boundaries(parser) {
            let start = usize::try_from(start).unwrap_or(0).min(nodes.len().saturating_sub(1));
            let end = usize::try_from(end).unwrap_or(start).min(nodes.len().saturating_sub(1));
            for slot in &mut chrome[start.min(end)..=end] {
                *slot = true;
            }
        }
    }
    chrome
}

/// What the page itself marks as its content. `<main>` and `<article>` win outright; among the containers that name
/// themselves content, the one that reads best (the outer one often holds the sidebars too).
fn marked_html(dom: &tl::VDom<'_>, parser: &tl::Parser<'_>, sizes: &mut Sizes) -> Option<String> {
    let mut article: Option<&tl::Node<'_>> = None;
    let mut marked: Option<(&tl::Node<'_>, f32)> = None;
    for node in dom.nodes() {
        let Some(tag) = node.as_tag() else { continue };
        let name = tag_name(tag);
        if matches!(name.as_str(), "main" | "article") {
            article.get_or_insert(node);
            continue;
        }
        if marks_content(tag) {
            let score = sizes.score(node, parser);
            if sizes.text(node, parser) >= 200 && marked.is_none_or(|(_, top)| score > top) {
                marked = Some((node, score));
            }
        }
    }
    article
        .or_else(|| marked.map(|(node, _)| node))
        .map(|node| html_of(node, parser))
}

/// Nothing is marked: the block whose text is long and whose links are few. `<body>` is not a candidate — it holds the
/// menus with the article, and it always wins on length — it is only the last resort.
fn unmarked_html(dom: &tl::VDom<'_>, parser: &tl::Parser<'_>, sizes: &mut Sizes, chrome: &[bool]) -> String {
    let nodes = dom.nodes();
    let mut best: Option<(f32, usize, usize, &tl::Node<'_>)> = None;
    // A page of listings (a registry index, a news front page) has no prose block: every block is mostly links, so
    // none scores above zero. The largest block outside the chrome is its content, and a menu never is.
    let mut largest: Option<(usize, usize, &tl::Node<'_>)> = None;
    for (index, node) in nodes.iter().enumerate() {
        if chrome[index] {
            continue;
        }
        let Some(tag) = node.as_tag() else { continue };
        let name = tag_name(tag);
        if !matches!(name.as_str(), "div" | "section" | "td") {
            continue;
        }
        let text = sizes.text(node, parser);
        if text < 200 {
            continue;
        }
        if largest.is_none_or(|(size, _, _)| text > size) {
            largest = Some((text, index, node));
        }
        let score = sizes.score(node, parser);
        if score <= 0.0 {
            continue;
        }
        if best.is_none_or(|(top, _, _, _)| score > top) {
            best = Some((score, text, index, node));
        }
    }
    // A block that holds a small part of the page's text is a piece of chrome that slipped through (docs.rs' menu),
    // not its content — unless it sits inside that largest block, where it is the article the page is about.
    let best = best.filter(|(_, text, index, node)| {
        let Some((largest_text, _, largest_node)) = largest else {
            return true;
        };
        let inside = largest_node
            .as_tag()
            .and_then(|tag| tag.children().boundaries(parser))
            .is_some_and(|(start, end)| {
                let start = usize::try_from(start).unwrap_or(0);
                let end = usize::try_from(end).unwrap_or(0);
                *index > start && *index <= end && !std::ptr::eq(*node, largest_node)
            });
        inside || text * 2 >= largest_text
    });
    let Some((score, _, _, node)) = best else {
        if let Some((_, _, node)) = largest {
            return html_of(node, parser);
        }
        return dom
            .nodes()
            .iter()
            .find_map(|node| {
                let tag = node.as_tag()?;
                (tag_name(tag) == "body").then(|| html_of(node, parser))
            })
            // Text that is no markup at all: it is its own content.
            .unwrap_or_else(|| children_html(dom, parser));
    };
    // A container that holds nearly as much text as the best block is the article too: the block was a paragraph
    // group, and its siblings belong to the same text.
    let mut chosen = node;
    for (index, candidate) in nodes.iter().enumerate() {
        if chrome[index] {
            continue;
        }
        let Some(tag) = candidate.as_tag() else { continue };
        let name = tag_name(tag);
        if !matches!(name.as_str(), "div" | "section") {
            continue;
        }
        // A container that reads at least as well as the block holds the same text with its neighbours; one that
        // reads worse only adds what made it worse (a menu, a link list).
        if sizes.score(candidate, parser) >= score && sizes.text(candidate, parser) > sizes.text(chosen, parser) {
            chosen = candidate;
        }
    }
    html_of(chosen, parser)
}

/// The markup of `node`, its attributes in a fixed order and its values quoted.
///
/// `tl`'s own `outer_html` writes an element's attributes in the order of its hash map, and documents that the order "is
/// not guaranteed"; it writes their values raw too, so a value written in single quotes and holding double quotes
/// (Wikipedia's `data-mw` holds JSON) closed the attribute early and the rest of the value was read as markup. The same
/// page then came back with two different Markdowns, 656 414 and 662 105 characters long. What a fetch returns is
/// compared, cached and pasted, so the markup is written here: attributes sorted, `"` escaped, into one buffer rather
/// than a string per element and a copy into its parent's (a 1 MB page reads 2.5 times faster, 246 ms to 97 ms).
///
/// The recursion follows the page depth, as `tl`'s does: both run on the reader's stack, which [`READER_STACK`] sizes
/// for the deepest page.
fn html_of(node: &tl::Node<'_>, parser: &tl::Parser<'_>) -> String {
    let mut markup = String::new();
    write_node(node, parser, &mut markup);
    markup
}

/// What the page's top-level nodes hold, as [`html_of`] writes it.
fn children_html(dom: &tl::VDom<'_>, parser: &tl::Parser<'_>) -> String {
    let mut markup = String::new();
    for handle in dom.children() {
        if let Some(node) = handle.get(parser) {
            write_node(node, parser, &mut markup);
        }
    }
    markup
}

/// Writes `node` and everything it holds into `markup`.
fn write_node(node: &tl::Node<'_>, parser: &tl::Parser<'_>, markup: &mut String) {
    match node {
        tl::Node::Raw(raw) => markup.push_str(&raw.as_utf8_str()),
        // A comment comes with its own `<!--` and `-->`.
        tl::Node::Comment(comment) => markup.push_str(&comment.as_utf8_str()),
        tl::Node::Tag(tag) => write_tag(tag, parser, markup),
    }
}

/// Writes one element: its name, its attributes sorted by name, and what it holds.
fn write_tag(tag: &HTMLTag<'_>, parser: &tl::Parser<'_>, markup: &mut String) {
    // Elements that end at their `>`, as `tl` itself lists them.
    const VOID: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
    ];
    let name = tag.name().as_utf8_str();
    markup.push('<');
    markup.push_str(&name);
    let mut attributes: Vec<(String, Option<String>)> = tag
        .attributes()
        .iter()
        .map(|(key, value)| (key.into_owned(), value.map(std::borrow::Cow::into_owned)))
        .collect();
    attributes.sort();
    for (key, value) in attributes {
        markup.push(' ');
        markup.push_str(&key);
        if let Some(value) = value {
            markup.push_str("=\"");
            // A page may write a value in single quotes and hold double quotes inside it (Wikipedia's `data-mw`
            // holds JSON). Written raw, they close the attribute early and the block that follows reads as markup.
            for character in value.chars() {
                if character == '"' {
                    markup.push_str("&quot;");
                } else {
                    markup.push(character);
                }
            }
            markup.push('"');
        }
    }
    markup.push('>');
    if VOID.contains(&name.to_ascii_lowercase().as_str()) {
        return;
    }
    for handle in tag.children().top().as_slice() {
        if let Some(child) = handle.get(parser) {
            write_node(child, parser, markup);
        }
    }
    markup.push_str("</");
    markup.push_str(&name);
    markup.push('>');
}

/// The size of every block of a page: how many characters of text it holds, and how many of those are inside links.
///
/// Measured once per node and kept, so that judging every candidate costs one walk of the tree, not one per candidate.
#[derive(Default)]
struct Sizes {
    measured: std::collections::HashMap<usize, (usize, usize)>,
}

impl Sizes {
    /// The characters of `node`'s text, and how many of them are inside a link.
    fn measure(&mut self, node: &tl::Node<'_>, parser: &tl::Parser<'_>) -> (usize, usize) {
        let key = std::ptr::from_ref(node) as usize;
        if let Some(measured) = self.measured.get(&key) {
            return *measured;
        }
        let measured = match node {
            tl::Node::Raw(raw) => (raw.as_utf8_str().chars().count(), 0),
            tl::Node::Tag(tag) => {
                let (mut text, mut linked) = (0, 0);
                // `top()` is the direct children; `all()` is every descendant, and summing that counted each
                // subtree once per level of nesting (a 20 KB page measured 149 000 characters).
                for handle in tag.children().top().as_slice() {
                    let Some(child) = handle.get(parser) else {
                        continue;
                    };
                    let (child_text, child_linked) = self.measure(child, parser);
                    text += child_text;
                    linked += child_linked;
                }
                // Everything written inside a link is link text, whatever the nesting.
                if tag_name(tag) == "a" {
                    (text, text)
                } else {
                    (text, linked)
                }
            }
            // A comment is not read by anyone.
            tl::Node::Comment(_) => (0, 0),
        };
        self.measured.insert(key, measured);
        measured
    }

    /// How many characters of text `node` holds.
    fn text(&mut self, node: &tl::Node<'_>, parser: &tl::Parser<'_>) -> usize {
        self.measure(node, parser).0
    }

    /// How much `node` reads as an article: its text, less twice the text inside its links (menus and card grids are
    /// mostly links, an article is not). Readability's score, in its simplest form.
    fn score(&mut self, node: &tl::Node<'_>, parser: &tl::Parser<'_>) -> f32 {
        let (text, linked) = self.measure(node, parser);
        #[allow(clippy::cast_precision_loss)] // a page of text, not a measure
        let score = text as f32 - 2.0 * linked as f32;
        score
    }
}

/// Whether the element is part of the page's chrome rather than its content: a menu, a sidebar, a banner, a cookie
/// notice. A block of text that is only navigation can be long enough to win the density score — docs.rs' menu does —
/// and it says nothing about the page.
fn is_chrome(tag: &HTMLTag<'_>) -> bool {
    if attribute(tag, "role").is_some_and(|role| {
        matches!(
            role.to_ascii_lowercase().as_str(),
            "navigation" | "banner" | "contentinfo" | "complementary" | "search"
        )
    }) {
        return true;
    }
    let named = |value: &str| {
        let value = value.to_ascii_lowercase();
        [
            "nav",
            "navbar",
            "navigation",
            "menu",
            "sidebar",
            "breadcrumb",
            "footer",
            "header",
            "cookie",
            "banner",
            "modal",
            "popup",
            "advert",
            "share",
        ]
        .iter()
        .any(|marker| {
            value == *marker || value.starts_with(&format!("{marker}-")) || value.ends_with(&format!("-{marker}"))
        })
    };
    attribute(tag, "id").is_some_and(|id| named(&id))
        || attribute(tag, "class").is_some_and(|class| class.split_whitespace().any(named))
}

/// Whether the element says it holds the content: `role="main"`, or an id or class that names content.
fn marks_content(tag: &HTMLTag<'_>) -> bool {
    if attribute(tag, "role").is_some_and(|role| role.eq_ignore_ascii_case("main")) {
        return true;
    }
    let named = |value: &str| {
        let value = value.to_ascii_lowercase();
        [
            "content",
            "content-text",
            "bodycontent",
            "main-content",
            "article",
            "post-content",
            "entry-content",
            "markdown-body",
            "article-body",
            "story-body",
            "post-body",
        ]
        .iter()
        .any(|marker| value == *marker || value.ends_with(&format!("-{marker}")))
    };
    attribute(tag, "id").is_some_and(|id| named(&id))
        || attribute(tag, "class").is_some_and(|class| {
            class
                .split_whitespace()
                .any(|name| named(name) || name == "prose" || name == "post")
        })
}

/// `html` without the elements a reader never sees and whose content is code.
///
/// It is done before parsing, not after: `tl` serialises an element with an unquoted attribute badly (a page that
/// writes `example.com`'s `<script src=/s.js>` comes back as the text `s.js>`), so a script has to be gone before the
/// page is read, or it is printed as content.
pub(crate) fn without_hidden(html: &str) -> String {
    const HIDDEN: &[&str] = &["script", "style", "noscript", "template", "svg", "iframe"];
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while at < html.len() {
        let mut earliest: Option<(usize, String)> = None;
        for tag in HIDDEN {
            let open = format!("<{tag}");
            let Some(position) = lower[at..].find(&open).map(|position| at + position) else {
                continue;
            };
            // `<script>` is the element; `<scripted>` is another one, and is left alone.
            let after = position + open.len();
            let boundary = lower[after..].chars().next();
            if boundary.is_some_and(|next| next != '>' && next != '/' && !next.is_ascii_whitespace()) {
                continue;
            }
            if earliest.as_ref().is_none_or(|(seen, _)| position < *seen) {
                earliest = Some((position, format!("</{tag}>")));
            }
        }
        let Some((open, close)) = earliest else {
            out.push_str(&html[at..]);
            break;
        };
        out.push_str(&html[at..open]);
        let Some(body) = lower[open..].find('>') else {
            break;
        };
        let body = open + body + 1;
        match lower[body..].find(&close) {
            Some(end) => at = body + end + close.len(),
            // An unclosed block runs to the end of the page: nothing after it is content either.
            None => break,
        }
    }
    out
}

/// The tag's name, lower case (`a`, `li`, `main`).
fn tag_name(tag: &HTMLTag<'_>) -> String {
    tag.name().as_utf8_str().to_ascii_lowercase()
}

/// The attribute's value, its entities decoded, when it is there and not empty.
fn attribute(tag: &HTMLTag<'_>, name: &str) -> Option<String> {
    let value = tag.attributes().get(name).flatten()?;
    let value = crate::text::plain(&value.as_utf8_str());
    (!value.is_empty()).then_some(value)
}

/// `text` on one line, its whitespace flattened.
fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `href` as an absolute `http`/`https` address from `page`, without its fragment; `None` for anything else (`#top`,
/// `mailto:`, `javascript:`, another scheme).
#[must_use]
pub(crate) fn resolve(page: &str, href: &str) -> Option<String> {
    let href = crate::text::plain(href);
    let href = href.trim();
    if href.is_empty() || href.starts_with('#') {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if ["javascript:", "mailto:", "tel:", "data:", "blob:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        return None;
    }
    let base = reqwest::Url::parse(page).ok()?;
    let mut url = base.join(href).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::{Metadata, read_page, resolve};

    const ARTICLE_PAGE: &str = r#"<!doctype html><html lang="fr"><head>
        <title>Le climat change — Journal</title>
        <meta name="description" content="Ce que disent les rapports.">
        <meta property="og:site_name" content="Journal">
        <meta property="article:published_time" content="2026-05-02T08:00:00Z">
        <link rel="canonical" href="/climat">
        <link rel="stylesheet" href="/style.css">
        </head><body>
        <header><nav><a href="/">Accueil</a><a href="/monde">Monde</a><a href="/sport">Sport</a></nav></header>
        <div class="cookie-banner">Nous utilisons des cookies. <a href="/cookies">En savoir plus</a></div>
        <div class="page">
          <aside class="sidebar"><a href="/pub">Publicité</a><a href="/top">Les plus lus</a></aside>
          <div id="content">
            <h1>Le climat change</h1>
            <p>Les rapports se suivent et se ressemblent : la température moyenne monte, et avec elle le niveau des
            mers. Les scientifiques mesurent, comparent, publient. Rien de nouveau, et pourtant tout change.</p>
            <p>Les villes côtières adaptent leurs digues, les agriculteurs leurs semences. Le coût de l'inaction
            dépasse déjà celui de l'action, disent les économistes du climat dans leurs modèles.</p>
            <p>Reste la question politique : qui paie, et quand. <a href="https://exemple.test/accord">L'accord</a>
            de 2015 fixe un cap, pas un calendrier.</p>
            <p>La suite dépend des émissions des prochaines années, et de rien d'autre.</p>
          </div>
          <aside class="sidebar"><a href="/lien1">Ailleurs</a><a href="/lien2">Ailleurs encore</a></aside>
        </div>
        <footer><a href="/mentions">Mentions légales</a></footer>
        </body></html>"#;

    const UNMARKED_PAGE: &str = r#"<html><body>
        <div class="nav"><a href="/a">Accueil</a> <a href="/b">Produits</a> <a href="/c">Contact</a></div>
        <div class="grid">
          <div class="card"><a href="/p1">Un produit</a></div>
          <div class="card"><a href="/p2">Un autre</a></div>
          <div class="card"><a href="/p3">Encore un</a></div>
        </div>
        <div class="wrap">
          <p>La photosynthèse est le processus par lequel les plantes convertissent la lumière en énergie chimique.
          Elle se déroule dans les chloroplastes, et produit de l'oxygène comme sous-produit.</p>
          <p>Deux phases la composent : la phase claire, qui dépend de la lumière, et le cycle de Calvin, qui fixe le
          carbone. Les deux sont nécessaires, et se déroulent dans des compartiments différents.</p>
          <p>Comprendre ce mécanisme aide à comprendre le climat, l'agriculture et l'énergie.</p>
        </div>
        <div class="comments"><p>Super article, merci !</p></div>
        </body></html>"#;

    #[test]
    fn a_deeply_nested_page_is_read_rather_than_overflowing_the_stack() {
        // 548 levels of markup on Wikipedia, and `tl` serializes a subtree recursively: the reader needs room for it.
        let mut html = String::from("<html><body>");
        for _ in 0..600 {
            html.push_str("<div>");
        }
        html.push_str("<p>Le texte de la page, assez long pour que le bloc soit reconnu comme son contenu, et lu.</p>");
        for _ in 0..600 {
            html.push_str("</div>");
        }
        html.push_str("</body></html>");
        let reading = read_page(&html, "https://deep.test/");
        assert!(reading.main.contains("Le texte de la page"), "{}", reading.main);
    }

    #[test]
    fn a_page_that_marks_its_content_is_read_there() {
        let reading = read_page(ARTICLE_PAGE, "https://journal.test/climat");
        assert!(reading.main.contains("Les rapports se suivent"), "{}", reading.main);
        for chrome in [
            "Nous utilisons des cookies",
            "Les plus lus",
            "Mentions légales",
            "Accueil",
        ] {
            assert!(!reading.main.contains(chrome), "{chrome} left out: {}", reading.main);
        }
        assert_eq!(
            reading.metadata,
            Metadata {
                title: Some("Le climat change — Journal".to_owned()),
                description: Some("Ce que disent les rapports.".to_owned()),
                canonical: Some("https://journal.test/climat".to_owned()),
                language: Some("fr".to_owned()),
                published: Some("2026-05-02T08:00:00Z".to_owned()),
                site: Some("Journal".to_owned()),
                author: None,
            }
        );
    }

    #[test]
    fn structured_data_says_what_the_markup_leaves_unsaid() {
        const PAGE: &str = r#"<html><body><article><p>Le texte de l'article, écrit pour être lu.</p></article>
            <script type="application/ld+json">{"@context":"https://schema.org","@type":"NewsArticle",
            "headline":"Le climat change","author":{"@type":"Person","name":"Aline Écrivain"},
            "datePublished":"2026-05-02","publisher":{"@type":"Organization","name":"Journal"},
            "description":"Ce que disent les rapports."}</script></body></html>"#;
        let metadata = read_page(PAGE, "https://journal.test/climat").metadata;
        assert_eq!(metadata.title.as_deref(), Some("Le climat change"));
        assert_eq!(metadata.author.as_deref(), Some("Aline Écrivain"));
        assert_eq!(metadata.published.as_deref(), Some("2026-05-02"));
        assert_eq!(metadata.site.as_deref(), Some("Journal"));
        assert_eq!(metadata.description.as_deref(), Some("Ce que disent les rapports."));
    }

    #[test]
    fn the_markup_can_name_the_author_too() {
        const PAGE: &str = r#"<html><head><meta name="author" content="Aline Écrivain"></head>
            <body><p>Le texte de la page, écrit pour être lu et assez long pour compter.</p></body></html>"#;
        let metadata = read_page(PAGE, "https://journal.test/page").metadata;
        assert_eq!(metadata.author.as_deref(), Some("Aline Écrivain"));
    }

    #[test]
    fn the_markup_wins_over_structured_data() {
        const PAGE: &str = r#"<html><head><title>Le titre écrit dans la page</title></head><body>
            <article><p>Assez de mots pour que le corps de l'article soit reconnu comme tel.</p></article>
            <script type="application/ld+json">{"@graph":[{"@type":"NewsArticle","headline":"Un autre titre",
            "author":["Aline Écrivain","Bruno Lecteur"],"publisher":{"name":"Journal"}},{"@type":"Organization","name":"Journal"}]}</script>
            </body></html>"#;
        let metadata = read_page(PAGE, "https://journal.test/climat").metadata;
        assert_eq!(metadata.title.as_deref(), Some("Le titre écrit dans la page"));
        assert_eq!(metadata.author.as_deref(), Some("Aline Écrivain, Bruno Lecteur"));
        assert_eq!(metadata.site.as_deref(), Some("Journal"));
    }

    #[test]
    fn broken_structured_data_is_ignored() {
        const PAGE: &str = r#"<html><head><title>Une page</title></head><body><p>Du texte.</p>
            <script type="application/ld+json">{ ceci n'est pas du JSON }</script></body></html>"#;
        let metadata = read_page(PAGE, "https://journal.test/page").metadata;
        assert_eq!(metadata.title.as_deref(), Some("Une page"));
        assert_eq!(metadata.author, None);
    }

    #[test]
    fn the_markup_of_the_content_is_the_same_on_every_read() {
        // `tl` writes an element's attributes in the order of a hash map, and documents that the order is not
        // guaranteed: the same page then came back with two Markdowns (656 414 and 656 746 characters).
        const PAGE: &str = r#"<html><body><article>
            <p role="note" title="t" id="p" class="c" lang="fr" data-x="1">Le texte de la page, assez long pour
            que le lecteur le reconnaisse comme son contenu, et pas autre chose que lui.</p>
            </article></body></html>"#;
        let first = read_page(PAGE, "https://journal.test/x").main;
        assert_eq!(first, read_page(PAGE, "https://journal.test/x").main);
        assert!(
            first.contains(r#"<p class="c" data-x="1" id="p" lang="fr" role="note" title="t">"#),
            "attributes sorted: {first}"
        );
    }

    #[test]
    fn an_attribute_written_in_single_quotes_keeps_its_double_quotes_escaped() {
        // Wikipedia's `data-mw` holds JSON in single quotes: written raw, its double quotes closed the attribute and
        // the Markdown of the same page came out with two different lengths (656 414 and 662 105 characters).
        const PAGE: &str = r#"<html><body><article>
            <p data-mw='{"a":"b"}' title="t">Le texte de la page, assez long pour que le lecteur le prenne pour
            son contenu, et pas pour autre chose que lui.</p></article></body></html>"#;
        let main = read_page(PAGE, "https://journal.test/x").main;
        assert!(
            main.contains(r#"data-mw="{&quot;a&quot;:&quot;b&quot;}""#),
            "the value is one attribute again: {main}"
        );
    }

    #[test]
    fn a_page_that_marks_nothing_is_read_where_the_text_is() {
        // No `<main>`, no `<article>`, no content id: the block that holds the prose wins, the menus and the cards lose.
        let reading = read_page(UNMARKED_PAGE, "https://fleurs.test/photosynthese");
        assert!(
            reading.main.contains("La photosynthèse est le processus"),
            "{}",
            reading.main
        );
        assert!(
            !reading.main.contains("Un produit") && !reading.main.contains("Super article"),
            "menus and comments left out: {}",
            reading.main
        );
    }

    #[test]
    fn a_long_menu_is_not_mistaken_for_the_content() {
        // docs.rs: no `<main>`, and its navigation is longer than the text of the page it introduces.
        let html = r#"<html><body>
            <div class="nav-container"><div class="container"><ul>
              <li><a href="/about">About the service</a></li>
              <li><a href="/about/badges">Badges and shields for a crate</a></li>
              <li><a href="/about/builds">Builds, the queue and its state</a></li>
              <li><a href="/about/metadata">Metadata, the index and the database</a></li>
              <li><a href="/about/download">Download a crate documentation archive</a></li>
              <li><a href="/releases/queue">The build queue of the registry</a></li>
            </ul></div></div>
            <div class="container releases">
              <p>The registry lists the crates its builders published most recently, with the description each
              crate gives and the date of its last successful build, which is what a reader comes here for.</p>
              <p>A second paragraph says the same thing at more length, so that the block holds more text than
              the menu above it and reads as the page's content.</p>
            </div>
            </body></html>"#;
        let reading = read_page(html, "https://docs.test/");
        assert!(
            reading.main.contains("The registry lists the crates"),
            "{}",
            reading.main
        );
        assert!(!reading.main.contains("About the service"), "{}", reading.main);
    }

    #[test]
    fn a_page_of_links_is_read_rather_than_its_menu() {
        // A registry index: its content is a list of links, so it scores below zero, and a long menu would win.
        let html = r#"<html><body>
            <div class="nav-container"><ul>
              <li><a href="/about">About the service, its history and its maintainers</a></li>
              <li><a href="/about/badges">Badges, shields and where to put them</a></li>
              <li><a href="/about/builds">Builds, the queue, its state and its retries</a></li>
              <li><a href="/about/metadata">Metadata, the index and the database behind it</a></li>
              <li><a href="/about/download">Download a documentation archive for offline use</a></li>
            </ul></div>
            <div class="container releases"><h2>Recent releases</h2><ul>
              <li><a href="/a">a-crate-1.0.0</a> A crate that does one thing, described here</li>
              <li><a href="/b">b-crate-2.1.0</a> Another crate, with the sentence its author wrote</li>
              <li><a href="/c">c-crate-0.4.2</a> A third crate, and what it is for in one line</li>
              <li><a href="/d">d-crate-3.0.0</a> A fourth crate, published this week by its author</li>
            </ul></div>
            </body></html>"#;
        let reading = read_page(html, "https://docs.test/");
        assert!(reading.main.contains("a-crate-1.0.0"), "{}", reading.main);
        assert!(!reading.main.contains("Badges, shields"), "{}", reading.main);
    }

    #[test]
    fn an_article_inside_a_large_neutral_container_is_read() {
        // The container is a big, unnamed `div` whose text is mostly a menu: the article inside it is the content,
        // and the container must not be returned in its place (regression: the size test rejected it).
        use std::fmt::Write as _;
        let mut menu = String::new();
        for index in 0..12 {
            write!(
                menu,
                "<li><a href=\"/sujet-{index}\">Sujet {index}, un intitule de menu assez long pour peser lourd</a></li>"
            )
            .unwrap();
        }
        let html = format!(
            r#"<html><body>
            <div class="app">
              <div class="links"><ul>{menu}</ul></div>
              <div class="column">
                <h1>Le sujet</h1>
                <p>ARTICLE-MARKER : ce paragraphe est le contenu de la page, il parle du sujet avec assez de mots
                pour que le lecteur le reconnaisse, et il continue sur plusieurs lignes sans interruption.</p>
                <p>Un second paragraphe prolonge l'article, ajoute un exemple et une conclusion, et porte le texte
                de ce bloc bien au-dela du plancher de deux cents caracteres.</p>
              </div>
            </div>
            </body></html>"#
        );
        let reading = read_page(&html, "https://journal.test/x");
        assert!(reading.main.contains("ARTICLE-MARKER"), "{}", reading.main);
        assert!(
            !reading.main.contains("Sujet 0"),
            "the menu is not part of the article: {}",
            reading.main
        );
    }

    #[test]
    fn links_are_absolute_deduplicated_and_only_web_addresses() {
        let html = r##"<html><body>
            <a href="/suite">La suite</a>
            <a href="/suite#bas">La suite, plus bas</a>
            <a href="#top">Haut</a>
            <a href="mailto:x@y.test">Écrire</a>
            <a href="javascript:alert(1)">Rien</a>
            <a href="//autre.test/page">Ailleurs</a>
            <a href="https://autre.test/page">Ailleurs</a>
            <a>Sans adresse</a>
            </body></html>"##;
        let reading = read_page(html, "https://site.test/dossier/page");
        let urls: Vec<&str> = reading.links.iter().map(|link| link.url.as_str()).collect();
        assert_eq!(
            urls,
            ["https://site.test/suite", "https://autre.test/page",],
            "one entry per address, fragments and other schemes dropped"
        );
        assert_eq!(reading.links[0].text, "La suite");
    }

    #[test]
    fn a_page_with_nothing_to_say_gives_no_metadata() {
        let reading = read_page("<html><body><p>Texte brut.</p></body></html>", "https://x.test/");
        assert!(reading.metadata.is_empty(), "{:?}", reading.metadata);
    }

    #[test]
    fn text_that_is_not_html_is_kept_whole() {
        let reading = read_page("just some text, not markup at all", "https://x.test/a.txt");
        assert_eq!(reading.main, "just some text, not markup at all");
        assert!(reading.links.is_empty() && reading.metadata.is_empty());
    }

    #[test]
    fn an_address_is_resolved_against_the_page() {
        assert_eq!(resolve("https://a.test/x/y", "/z").as_deref(), Some("https://a.test/z"));
        assert_eq!(
            resolve("https://a.test/x/y", "sibling").as_deref(),
            Some("https://a.test/x/sibling")
        );
        assert_eq!(resolve("https://a.test/x", "#frag"), None);
        assert_eq!(resolve("https://a.test/x", "javascript:void(0)"), None);
        assert_eq!(resolve("https://a.test/x", "ftp://a.test/f"), None);
    }
}
