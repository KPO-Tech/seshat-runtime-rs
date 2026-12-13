//! Web search without a key: a meta-search over independent indexes.
//!
//! Six sources are asked at once, each for what it is good at: three general engines read from their own result pages
//! (`DuckDuckGo`, `Bing`, `Mojeek`, `Brave`, the last two with a crawler of their own), `Wikipedia` (definitions, people, places), `Stack
//! Exchange` (code) and `Hacker News` through `Algolia` (technology news). Their answers are then made one list:
//!
//! 1. every result is canonicalised (fragment, `www.`, trailing slash, campaign parameters) so that the same page found
//!    twice is one result, with its provenance kept;
//! 2. the orders are fused by reciprocal rank, **per index family**: `DuckDuckGo` answers mostly from `Bing`'s index, so
//!    a page both return was found once, not twice — the agreement of one index with itself is not a confirmation;
//! 3. each result is scored against the query's own words, on its title and snippet (see [`seshat_web_fetch::shared::query`](seshat_web_fetch::shared::query)),
//!    and the ones that talk about something else are dropped instead of being shown;
//! 4. the answer is capped per domain, so one site cannot fill the list;
//! 5. the report says what each engine did, and the answer says when it holds fewer relevant results than were asked —
//!    a search that found nothing relevant is a failure to report, not a list to pad.
//!
//! A source that refuses, challenges or is slow rests (an hour for a quota, ten minutes for a timeout), so it does not
//! slow every later search. Nothing here writes a cookie, keeps a session or retries a block: a site that says no is
//! left alone.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Read as _;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use seshat_core_egress::EgressClient;
use seshat_core_types::{Error, ErrorKind};

use crate::search::{
    EngineOutcome, EngineReport, Freshness, HitSource, SearchAnswer, SearchFuture, SearchHit, SearchProvider,
    SearchQuery, SearchReport, Vertical, canonical, domain_of,
};
use crate::serp::{self, Endpoints, Engine, Locale, Refusal};
use seshat_web_fetch::shared::query::{Analyzed, RELEVANT_ENOUGH, analyze};
use seshat_web_fetch::shared::text::{field as text, plain};

/// How long a source that did not answer in time is left out, so it does not slow every search.
const SLOW_REST: Duration = Duration::from_mins(10);
/// How long a source that refused (a quota, `429`) or challenged is left out.
const REFUSED_REST: Duration = Duration::from_hours(1);
/// The least time between two requests to one source, where the source asks for it: GDELT answers `429` after
/// "one request every 5 seconds" and then takes a dozen seconds to say so (measured 2026-12-02).
fn min_gap(engine: Engine) -> Option<Duration> {
    match engine {
        Engine::Gdelt => Some(Duration::from_secs(6)),
        _ => None,
    }
}

/// How long a source that refused (a quota, `429`) is left out: GDELT's limit is per few seconds, the others' per hour.
fn refused_rest(engine: Engine) -> Duration {
    match engine {
        Engine::Gdelt => Duration::from_mins(2),
        _ => REFUSED_REST,
    }
}

/// Reciprocal rank fusion's constant: a link at rank `r` of a source weighs `1 / (K + r)`.
const RRF_K: f64 = 60.0;
/// The most results one domain may take, so that a list is not one site's pages.
const PER_DOMAIN: usize = 2;
/// The results an engine must return before its answer can be called degraded: one or two pages are a thin answer,
/// not a pattern.
const DEGRADED_MIN: usize = 3;

/// How much a family's best rank is worth in the fusion. A general index is what a question about the web needs; a
/// vertical one (`Wikipedia`, `Hacker News`) is a good answer only for the questions it covers.
fn family_weight(engine: Engine) -> f64 {
    match engine {
        Engine::DuckDuckGo | Engine::Bing | Engine::Brave | Engine::OpenAlex => 1.0,
        Engine::Mojeek | Engine::Arxiv | Engine::EuropePmc => 0.9,
        Engine::Gdelt | Engine::BingNews | Engine::Hal => 0.8,
        Engine::StackExchange | Engine::CratesIo => 0.7,
        Engine::Crossref
        | Engine::Npm
        | Engine::Mdn
        | Engine::GitHub
        | Engine::HuggingFace
        | Engine::OpenLibrary
        | Engine::Doaj => 0.6,
        Engine::Wikipedia => 0.55,
        Engine::HackerNews => 0.5,
    }
}

/// How the keyless sources stand: which ones refused or were slow lately, until when, and why.
///
/// It is a value of its own rather than a field read from the provider, because a host builds its providers again on
/// every turn (measured 2026-12-01: `seshat-host`'s `base_tools` calls `providers()` per turn, so a table kept inside
/// [`KeylessSearch`] was new each time and an engine that had just served a challenge was asked again straight away —
/// the one thing the rest exists to avoid). Given to every provider the host builds, it lasts the host.
#[derive(Clone, Debug, Default)]
pub struct SearchHealth {
    /// Until when each resting engine is left out, and why it rested.
    resting: Arc<Mutex<HashMap<Engine, (Instant, Refusal)>>>,
    /// When each engine with a minimum gap was last asked.
    asked: Arc<Mutex<HashMap<Engine, Instant>>>,
}

impl SearchHealth {
    /// Nothing resting.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many engines are resting now (an expired rest does not count).
    #[must_use]
    pub fn resting(&self) -> usize {
        let resting = self.resting.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        resting.values().filter(|(until, _)| *until > now).count()
    }

    /// Forgets every rest: after a change of providers, so the engines are asked again.
    pub fn clear(&self) {
        self.resting.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// Whether `engine` is resting now.
    fn rests(&self, engine: Engine) -> bool {
        let resting = self.resting.lock().unwrap_or_else(PoisonError::into_inner);
        if resting.get(&engine).is_some_and(|(until, _)| Instant::now() < *until) {
            return true;
        }
        // Not resting, but asked too lately for a source that wants its gap kept: left out this time, not reported.
        let Some(gap) = min_gap(engine) else { return false };
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.get(&engine).is_some_and(|last| last.elapsed() < gap)
    }

    /// Notes that `engine` is being asked now, for the sources with a minimum gap.
    fn note_asked(&self, engine: Engine) {
        if min_gap(engine).is_some() {
            self.asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(engine, Instant::now());
        }
    }

    /// The engines resting now, with the reason they were left out.
    fn waiting(&self) -> Vec<(Engine, Refusal)> {
        let resting = self.resting.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        Engine::ALL
            .into_iter()
            .filter_map(|engine| {
                resting
                    .get(&engine)
                    .filter(|(until, _)| *until > now)
                    .map(|(_, refusal)| (engine, refusal.clone()))
            })
            .collect()
    }

    fn rest(&self, engine: Engine, how_long: Duration, refusal: Refusal) {
        self.resting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(engine, (Instant::now() + how_long, refusal));
    }
}

/// The keyless sources, asked at once; one that refused or was slow rests a while. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct KeylessSearch {
    endpoints: Endpoints,
    /// Which sources are resting, and until when; shared when the host gives one.
    health: SearchHealth,
    /// The score under which a result is taken for another subject.
    threshold: Option<f32>,
    /// The engines asked, when a caller narrows them.
    engines: Option<Vec<Engine>>,
}

impl KeylessSearch {
    /// The sources at their official addresses.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Every source asked under `base` instead (a test server): `/ddg-html`, `/bing`, `/mojeek`, `/wiki/{lang}`,
    /// `/se/search/advanced` and `/se/similar`, `/hn`.
    #[must_use]
    pub fn with_base(base: &str) -> Self {
        Self {
            endpoints: Endpoints::under(base),
            ..Self::default()
        }
    }

    /// Asks only `engines` (a host that wants, say, no general engine): the ones not listed are never asked.
    #[must_use]
    pub fn with_engines(mut self, engines: impl IntoIterator<Item = &'static str>) -> Self {
        let wanted: HashSet<&str> = engines.into_iter().collect();
        self.engines = Some(
            Engine::ALL
                .into_iter()
                .filter(|engine| wanted.contains(engine.name()))
                .collect(),
        );
        self
    }

    /// Uses `score` instead of the default as the cut below which a result is another subject (0 keeps every
    /// candidate an engine returned, except a list the report says a degraded engine answered).
    #[must_use]
    pub fn with_relevance(mut self, score: f32) -> Self {
        self.threshold = Some(score);
        self
    }

    fn threshold(&self) -> f32 {
        self.threshold.unwrap_or(RELEVANT_ENOUGH)
    }

    /// Uses `health` instead of a table of its own: what a host gives every provider it builds, so a source that
    /// refused rests across the turns of every conversation rather than alone in one tool.
    #[must_use]
    pub fn with_health(mut self, health: SearchHealth) -> Self {
        self.health = health;
        self
    }

    /// The health it rests its sources in (a clone of the shared table, when it was given one).
    #[must_use]
    pub fn health(&self) -> SearchHealth {
        self.health.clone()
    }

    /// The engines asked now: those of [`Engine::ALL`] that are not resting, narrowed to the chosen ones.
    fn asked(&self) -> Vec<Engine> {
        let chosen = self.engines.clone().unwrap_or_else(|| Engine::ALL.to_vec());
        let asked: Vec<Engine> = chosen
            .into_iter()
            .filter(|engine| !self.health.rests(*engine))
            .collect();
        for engine in &asked {
            self.health.note_asked(*engine);
        }
        asked
    }

    fn rest(&self, engine: Engine, how_long: Duration, refusal: Refusal) {
        self.health.rest(engine, how_long, refusal);
    }

    /// Asks one engine and reads its answer.
    async fn ask(
        &self,
        http: &EgressClient,
        engine: Engine,
        query: &SearchQuery,
        analyzed: &Analyzed,
        locale: &Locale,
    ) -> Result<Vec<SearchHit>, Refusal> {
        if engine == Engine::Arxiv {
            return serp::ask_arxiv(http, &self.endpoints, query, locale).await;
        }
        if engine.reads_rss() {
            return serp::ask_rss(http, &self.endpoints, engine, query, locale).await;
        }
        if engine.reads_html() {
            let mut asked = query.clone();
            // The general engines understand the operators the JSON APIs do not; the analysed text already holds them
            // out, so they are added back here, for the engine to apply.
            if let Some(site) = &analyzed.site {
                asked.query = format!("{} site:{site}", analyzed.text);
            }
            if let Some(kind) = &analyzed.filetype {
                asked.query = format!("{} filetype:{kind}", asked.query);
            }
            if engine == Engine::Brave {
                return serp::ask_brave(http, &self.endpoints, &asked, locale).await;
            }
            return serp::ask_html(http, &self.endpoints, engine, &asked, locale).await;
        }
        let asked = SearchQuery {
            query: engine.distill(&analyzed.text),
            ..query.clone()
        };
        let Some(url) = self.endpoints.url(engine, &asked, locale) else {
            return Err(Refusal::Failed("its address is not valid".to_owned()));
        };
        let value = serp::ask_json(http, &url, engine, locale).await?;
        let hits = read(engine, &value, analyzed);
        // Stack Exchange's search wants every word: a long precise question finds nothing there and some in its
        // similar titles.
        if engine == Engine::StackExchange
            && hits.is_empty()
            && let Some(similar) = self.endpoints.similar(query)
        {
            let value = serp::ask_json(http, &similar, engine, locale).await?;
            return Ok(read(engine, &value, analyzed));
        }
        Ok(hits)
    }
}

/// `body`, decompressed when it is gzip (`Stack Exchange` compresses every answer, asked or not).
pub(crate) fn gunzip(body: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if body.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        if flate2::read::GzDecoder::new(body)
            .take(8 * 1024 * 1024)
            .read_to_end(&mut out)
            .is_ok()
        {
            return std::borrow::Cow::Owned(out);
        }
    }
    std::borrow::Cow::Borrowed(body)
}

/// The hits of `engine`'s JSON answer, best first, each with its provenance.
// One arm per source: each is a short reading of that source's own JSON, and splitting them would only scatter them.
#[allow(clippy::too_many_lines)]
fn read(engine: Engine, value: &Value, analyzed: &Analyzed) -> Vec<SearchHit> {
    let items = |field: &str| value.get(field).and_then(Value::as_array).cloned().unwrap_or_default();
    let named = |rank: usize, mut hit: SearchHit| {
        #[allow(clippy::cast_possible_truncation)] // a rank below 100
        let rank = (rank + 1) as u32;
        hit.sources = vec![HitSource {
            engine: engine.name().to_owned(),
            rank,
        }];
        hit.domain = domain_of(&hit.url);
        hit.canonical = canonical(&hit.url);
        hit
    };
    match engine {
        Engine::Wikipedia => {
            let lang = analyzed.language.tag();
            value["query"]["search"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(rank, hit)| {
                    let title = text(hit, "title");
                    let url = format!("https://{lang}.wikipedia.org/wiki/{}", title.replace(' ', "_"));
                    named(rank, SearchHit::new(title, url, plain(&text(hit, "snippet"))))
                })
                .collect()
        }
        Engine::StackExchange => items("items")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let tags: Vec<&str> = item["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let answered = if item["is_answered"].as_bool() == Some(true) {
                    "answered"
                } else {
                    "not answered yet"
                };
                let about = format!(
                    "A Stack Overflow question, {answered}, score {}; tags: {}.",
                    item["score"].as_i64().unwrap_or(0),
                    tags.join(", ")
                );
                named(
                    rank,
                    SearchHit::new(plain(&text(item, "title")), text(item, "link"), about),
                )
            })
            .collect(),
        Engine::HackerNews => items("hits")
            .iter()
            .enumerate()
            .map(|(rank, hit)| {
                let id = text(hit, "objectID");
                let url = Some(text(hit, "url"))
                    .filter(|url| !url.is_empty())
                    .unwrap_or_else(|| format!("https://news.ycombinator.com/item?id={id}"));
                let date = text(hit, "created_at").chars().take(10).collect::<String>();
                let about = format!(
                    "On Hacker News: {} points, {} comments.",
                    hit["points"].as_i64().unwrap_or(0),
                    hit["num_comments"].as_i64().unwrap_or(0)
                );
                let mut result = SearchHit::new(plain(&text(hit, "title")), url, about);
                result.date = (!date.is_empty()).then_some(date);
                named(rank, result)
            })
            .collect(),
        Engine::Gdelt => items("articles")
            .iter()
            .enumerate()
            .map(|(rank, article)| {
                // `20261201T223000Z`: its date is what the page is dated by.
                let seen = text(article, "seendate");
                let date = (seen.len() >= 8 && seen.is_char_boundary(8))
                    .then(|| format!("{}-{}-{}", &seen[..4], &seen[4..6], &seen[6..8]));
                let about = format!(
                    "News from {} ({}, {}).",
                    text(article, "domain"),
                    Some(text(article, "sourcecountry"))
                        .filter(|c| !c.is_empty())
                        .unwrap_or_else(|| "country unknown".to_owned()),
                    Some(text(article, "language"))
                        .filter(|l| !l.is_empty())
                        .unwrap_or_else(|| "language unknown".to_owned()),
                );
                let mut result = SearchHit::new(plain(&text(article, "title")), text(article, "url"), about);
                result.date = date;
                named(rank, result)
            })
            .collect(),
        Engine::OpenAlex => items("results")
            .iter()
            .enumerate()
            .map(|(rank, work)| {
                let url = [
                    text(work, "doi"),
                    text(&work["primary_location"], "landing_page_url"),
                    text(work, "id"),
                ]
                .into_iter()
                .find(|url| !url.is_empty())
                .unwrap_or_default();
                let authors: Vec<String> = work["authorships"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|authorship| authorship["author"]["display_name"].as_str())
                    .take(4)
                    .map(str::to_owned)
                    .collect();
                let venue = text(&work["primary_location"]["source"], "display_name");
                let mut about = String::new();
                if !authors.is_empty() {
                    about.push_str(&authors.join(", "));
                    about.push_str(". ");
                }
                if !venue.is_empty() {
                    about.push_str(&venue);
                    about.push_str(". ");
                }
                let _ = write!(about, "Cited {} times. ", work["cited_by_count"].as_u64().unwrap_or(0));
                about.push_str(&abstract_of(&work["abstract_inverted_index"]));
                // Where the full text is free to read: the PDF when OpenAlex knows one, else the open copy's page.
                let full_text = [
                    text(&work["best_oa_location"], "pdf_url"),
                    text(&work["open_access"], "oa_url"),
                ]
                .into_iter()
                .find(|url| !url.is_empty());
                if let Some(full_text) = full_text {
                    let _ = write!(about, " Full text: {full_text}");
                }
                let date = text(work, "publication_date");
                let mut result = SearchHit::new(plain(&text(work, "title")), url, about.trim().to_owned());
                result.date = (!date.is_empty()).then_some(date);
                named(rank, result)
            })
            .collect(),
        Engine::Crossref => value["message"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(rank, work)| {
                let first = |field: &str| {
                    work[field]
                        .as_array()
                        .and_then(|list| list.first())
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                };
                let authors: Vec<String> = work["author"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(4)
                    .map(|author| {
                        format!("{} {}", text(author, "given"), text(author, "family"))
                            .trim()
                            .to_owned()
                    })
                    .filter(|name| !name.is_empty())
                    .collect();
                let mut about = String::new();
                if !authors.is_empty() {
                    about.push_str(&authors.join(", "));
                    about.push_str(". ");
                }
                if !first("container-title").is_empty() {
                    about.push_str(first("container-title"));
                    about.push_str(". ");
                }
                let _ = write!(
                    about,
                    "Cited {} times. ",
                    work["is-referenced-by-count"].as_u64().unwrap_or(0)
                );
                about.push_str(&plain(&text(work, "abstract")));
                let parts: Vec<u64> = work["issued"]["date-parts"][0]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .collect();
                let date = match parts.as_slice() {
                    [year, month, day, ..] => Some(format!("{year:04}-{month:02}-{day:02}")),
                    [year, month] => Some(format!("{year:04}-{month:02}")),
                    [year] => Some(format!("{year:04}")),
                    [] => None,
                };
                let url = Some(text(work, "URL"))
                    .filter(|url| !url.is_empty())
                    .unwrap_or_else(|| format!("https://doi.org/{}", text(work, "DOI")));
                let mut result = SearchHit::new(plain(first("title")), url, about.trim().to_owned());
                result.date = date;
                named(rank, result)
            })
            .collect(),
        Engine::CratesIo => items("crates")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let name = text(item, "name");
                let about = format!(
                    "A Rust crate, version {}, {} downloads. {}",
                    text(item, "max_version"),
                    item["downloads"].as_u64().unwrap_or(0),
                    plain(&text(item, "description"))
                );
                named(
                    rank,
                    SearchHit::new(
                        name.clone(),
                        format!("https://crates.io/crates/{name}"),
                        about.trim().to_owned(),
                    ),
                )
            })
            .collect(),
        Engine::Npm => items("objects")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let package = &item["package"];
                let name = text(package, "name");
                let url = Some(text(&package["links"], "npm"))
                    .filter(|url| !url.is_empty())
                    .unwrap_or_else(|| format!("https://www.npmjs.com/package/{name}"));
                let about = format!(
                    "An npm package, version {}, {} downloads a month. {}",
                    text(package, "version"),
                    item["downloads"]["monthly"].as_u64().unwrap_or(0),
                    plain(&text(package, "description"))
                );
                named(rank, SearchHit::new(name, url, about.trim().to_owned()))
            })
            .collect(),
        Engine::Mdn => items("documents")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let url = format!("https://developer.mozilla.org{}", text(item, "mdn_url"));
                named(
                    rank,
                    SearchHit::new(plain(&text(item, "title")), url, plain(&text(item, "summary"))),
                )
            })
            .collect(),
        Engine::GitHub => items("items")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let language = text(item, "language");
                let about = format!(
                    "A GitHub repository, {} stars{}. {}",
                    item["stargazers_count"].as_u64().unwrap_or(0),
                    if language.is_empty() {
                        String::new()
                    } else {
                        format!(", {language}")
                    },
                    plain(&text(item, "description"))
                );
                let date = text(item, "pushed_at").chars().take(10).collect::<String>();
                let mut result =
                    SearchHit::new(text(item, "full_name"), text(item, "html_url"), about.trim().to_owned());
                result.date = (!date.is_empty()).then_some(date);
                named(rank, result)
            })
            .collect(),
        Engine::HuggingFace => value
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(rank, item)| {
                let id = text(item, "id");
                let task = text(item, "pipeline_tag");
                let about = format!(
                    "A Hugging Face model{}, {} downloads, {} likes.",
                    if task.is_empty() {
                        String::new()
                    } else {
                        format!(" for {task}")
                    },
                    item["downloads"].as_u64().unwrap_or(0),
                    item["likes"].as_u64().unwrap_or(0)
                );
                named(
                    rank,
                    SearchHit::new(id.clone(), format!("https://huggingface.co/{id}"), about),
                )
            })
            .collect(),
        Engine::OpenLibrary => items("docs")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let authors: Vec<&str> = item["author_name"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .take(3)
                    .collect();
                let year = item["first_publish_year"].as_u64();
                let mut about = String::from("A book");
                if !authors.is_empty() {
                    let _ = write!(about, " by {}", authors.join(", "));
                }
                if let Some(year) = year {
                    let _ = write!(about, ", first published in {year}");
                }
                about.push('.');
                let url = format!("https://openlibrary.org{}", text(item, "key"));
                named(rank, SearchHit::new(plain(&text(item, "title")), url, about))
            })
            .collect(),
        Engine::EuropePmc => value["resultList"]["result"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(rank, item)| {
                let doi = text(item, "doi");
                let url = if doi.is_empty() {
                    format!(
                        "https://europepmc.org/article/{}/{}",
                        text(item, "source"),
                        text(item, "id")
                    )
                } else {
                    format!("https://doi.org/{doi}")
                };
                let pdf = item["fullTextUrlList"]["fullTextUrl"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|entry| text(entry, "documentStyle") == "pdf" && text(entry, "availabilityCode") != "S")
                    .map(|entry| text(entry, "url"));
                let mut about = format!("{}. ", text(item, "authorString").trim_end_matches('.'));
                let journal = text(item, "journalTitle");
                if !journal.is_empty() {
                    about.push_str(&journal);
                    about.push_str(". ");
                }
                let _ = write!(about, "Cited {} times. ", item["citedByCount"].as_u64().unwrap_or(0));
                // Its section headings are `<h4>` elements with no space after them: "BackgroundRetrieval ...".
                about.push_str(&plain(&text(item, "abstractText").replace("</h4>", ": ")));
                if let Some(pdf) = pdf {
                    let _ = write!(about, " Full text (PDF): {pdf}");
                }
                let date = text(item, "firstPublicationDate");
                let mut result = SearchHit::new(plain(&text(item, "title")), url, about.trim().to_owned());
                result.date = (!date.is_empty()).then_some(date);
                named(rank, result)
            })
            .collect(),
        Engine::Hal => value["response"]["docs"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(rank, item)| {
                let first = |field: &str| {
                    item[field]
                        .as_array()
                        .and_then(|list| list.first())
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let authors: Vec<&str> = item["authFullName_s"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .take(4)
                    .collect();
                let mut about = String::new();
                if !authors.is_empty() {
                    about.push_str(&authors.join(", "));
                    about.push_str(". ");
                }
                let journal = text(item, "journalTitle_s");
                if !journal.is_empty() {
                    about.push_str(&journal);
                    about.push_str(". ");
                }
                about.push_str(&plain(&first("abstract_s")));
                let file = text(item, "fileMain_s");
                if !file.is_empty() {
                    let _ = write!(about, " Full text (PDF): {file}");
                }
                let date = text(item, "producedDate_s");
                let mut result = SearchHit::new(plain(&first("title_s")), text(item, "uri_s"), about.trim().to_owned());
                result.date = (!date.is_empty()).then_some(date);
                named(rank, result)
            })
            .collect(),
        Engine::Doaj => items("results")
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let work = &item["bibjson"];
                let link = work["link"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|link| text(link, "type") == "fulltext")
                    .map(|link| text(link, "url"))
                    .or_else(|| {
                        work["identifier"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|id| text(id, "type") == "doi")
                            .map(|id| format!("https://doi.org/{}", text(id, "id")))
                    })
                    .unwrap_or_default();
                let authors: Vec<String> = work["author"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(4)
                    .map(|author| text(author, "name"))
                    .filter(|name| !name.is_empty())
                    .collect();
                let mut about = String::new();
                if !authors.is_empty() {
                    about.push_str(&authors.join(", "));
                    about.push_str(". ");
                }
                let journal = text(&work["journal"], "title");
                if !journal.is_empty() {
                    about.push_str(&journal);
                    about.push_str(". ");
                }
                about.push_str(&plain(&text(work, "abstract")));
                let year = text(work, "year");
                let mut result = SearchHit::new(plain(&text(work, "title")), link, about.trim().to_owned());
                result.date = (!year.is_empty()).then_some(year);
                named(rank, result)
            })
            .collect(),
        // The general engines are read from their result pages, never from JSON.
        Engine::DuckDuckGo | Engine::Bing | Engine::Mojeek | Engine::Brave | Engine::BingNews | Engine::Arxiv => {
            Vec::new()
        }
    }
}

/// The abstract `OpenAlex` keeps as an inverted index (each word with the places it stands at), written out again. At most
/// two thousand words are placed: an abstract is a paragraph, and a malformed position must not allocate a gigabyte.
fn abstract_of(index: &Value) -> String {
    let Some(words) = index.as_object() else {
        return String::new();
    };
    let mut placed: Vec<Option<&str>> = Vec::new();
    for (word, places) in words {
        for place in places.as_array().into_iter().flatten().filter_map(Value::as_u64) {
            let Ok(place) = usize::try_from(place) else { continue };
            if place >= 2000 {
                continue;
            }
            if placed.len() <= place {
                placed.resize(place + 1, None);
            }
            placed[place] = Some(word);
        }
    }
    placed.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// Whether `engine` is one of the sources of `vertical`: the scholarly and news indexes answer their own kind of
/// question only, Wikipedia and Stack Overflow are no news, and the general engines are asked for the web and the news
/// (for the last week) but not for papers.
fn serves(vertical: Vertical, engine: Engine) -> bool {
    match vertical {
        Vertical::Web => !matches!(
            engine,
            Engine::Gdelt
                | Engine::BingNews
                | Engine::OpenAlex
                | Engine::Crossref
                | Engine::Arxiv
                | Engine::EuropePmc
                | Engine::Hal
                | Engine::Doaj
        ),
        Vertical::News => matches!(
            engine,
            Engine::DuckDuckGo
                | Engine::Bing
                | Engine::Mojeek
                | Engine::Brave
                | Engine::Gdelt
                | Engine::BingNews
                | Engine::HackerNews
        ),
        Vertical::Academic => matches!(
            engine,
            Engine::OpenAlex | Engine::Crossref | Engine::Arxiv | Engine::EuropePmc | Engine::Hal | Engine::Doaj
        ),
    }
}

/// How much the question's words weigh as a voice of the fusion: one engine's, so that two engines at the same rank
/// settle on the words and not on their index order, without letting a short snippet outvote what two indexes agree on.
const LEXICAL_WEIGHT: f64 = 1.0;

/// What each result gains from the question's words: `weight` over `RRF_K` plus its rank by `scores` (best first, equal
/// scores share a rank), nothing for a result with a score of 0.
fn lexical_voice(scores: &[f32], weight: f64) -> Vec<f64> {
    scores
        .iter()
        .map(|score| {
            if *score <= 0.0 {
                return 0.0;
            }
            let rank = 1 + scores.iter().filter(|other| **other > *score).count();
            #[allow(clippy::cast_precision_loss)] // a rank below a hundred
            let rank = rank as f64;
            weight / (RRF_K + rank)
        })
        .collect()
}

/// `base` (each result's fusion score) with the question's words added as a voice of `weight` (0 adds none): what the
/// search does to a pool, for a frozen one measured without the web (`examples/real_qrels.rs`). `docs` are
/// `(title, snippet)`.
#[must_use]
pub fn rerank_lexically(query: &str, docs: &[(&str, &str)], base: &[f64], weight: f64) -> Vec<f64> {
    let voices = lexical_voice(&seshat_web_fetch::shared::query::analyze(query).bm25(docs), weight);
    base.iter().zip(voices).map(|(base, voice)| base + voice).collect()
}

/// One result while the answers are fused.
struct Candidate {
    hit: SearchHit,
    /// Per index family, the best rank weight any of its engines gave this page.
    by_family: HashMap<&'static str, f64>,
    score: f64,
    relevance: f32,
    /// BM25 of its title and snippet against the question, within this answer's results.
    lexical: f32,
}

/// Fuses the answers: one row per canonical page, the families' orders summed, the off-topic rows dropped, the domains
/// capped. Returns the rows and how many were dropped as off-topic.
#[allow(clippy::too_many_lines)] // one pass over the results: group, weigh, judge, cap
fn fuse(
    analyzed: &Analyzed,
    lists: Vec<(Engine, Vec<SearchHit>)>,
    threshold: f32,
    allowed: &[String],
    blocked: &[String],
    limit: usize,
) -> (Vec<SearchHit>, usize) {
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, Candidate> = HashMap::new();
    let mut dropped = 0;
    for (engine, hits) in lists {
        for (at, hit) in hits.into_iter().enumerate() {
            if !serp::usable(&hit.url) {
                continue;
            }
            let key = hit
                .canonical
                .clone()
                .or_else(|| canonical(&hit.url))
                .unwrap_or_else(|| hit.url.clone());
            #[allow(clippy::cast_precision_loss)] // a rank below a hundred
            let weight = family_weight(engine) / (RRF_K + (at + 1) as f64);
            let family = engine.family().label();
            if let Some(candidate) = by_key.get_mut(&key) {
                let best = candidate.by_family.entry(family).or_insert(0.0);
                // Two engines of one index are one voice: the family keeps its best rank only.
                if weight > *best {
                    *best = weight;
                }
                // Provenance: the same page from two engines keeps both ranks.
                if !candidate
                    .hit
                    .sources
                    .iter()
                    .any(|source| source.engine == engine.name())
                {
                    candidate.hit.sources.extend(hit.sources);
                }
                // The longest snippet and the newest date are the useful ones.
                if hit.snippet.len() > candidate.hit.snippet.len() {
                    candidate.hit.snippet = hit.snippet;
                }
                // A dated hit comes from a news feed, whose titles are the article's own: it gives its title with
                // its date (a result page's title can be a site and its breadcrumb).
                if candidate.hit.date.is_none() && hit.date.is_some() {
                    candidate.hit.date = hit.date;
                    candidate.hit.title = hit.title;
                }
                continue;
            }
            let mut by_family = HashMap::new();
            by_family.insert(family, weight);
            order.push(key.clone());
            by_key.insert(
                key,
                Candidate {
                    hit,
                    by_family,
                    score: 0.0,
                    relevance: 0.0,
                    lexical: 0.0,
                },
            );
        }
    }
    // The query's words are weighed against this result set before anything is judged: a word every result shares
    // says little, a rare one (the subject itself) says almost everything.
    let weights = analyzed.weights(
        order
            .iter()
            .filter_map(|key| by_key.get(key))
            .map(|candidate| (candidate.hit.title.as_str(), candidate.hit.snippet.as_str())),
    );
    // BM25 over the whole pool (kept or not: the corpus is what the engines returned), read back per page below.
    let pooled: Vec<&String> = order.iter().filter(|key| by_key.contains_key(*key)).collect();
    let docs: Vec<(&str, &str)> = pooled
        .iter()
        .filter_map(|key| by_key.get(*key))
        .map(|candidate| (candidate.hit.title.as_str(), candidate.hit.snippet.as_str()))
        .collect();
    let lexical: HashMap<String, f32> = pooled
        .iter()
        .map(|key| (*key).clone())
        .zip(analyzed.bm25(&docs))
        .collect();
    let mut kept: Vec<Candidate> = Vec::with_capacity(order.len());
    for key in order {
        let Some(mut candidate) = by_key.remove(&key) else {
            continue;
        };
        let url = candidate.hit.url.clone();
        candidate.lexical = lexical.get(&key).copied().unwrap_or(0.0);
        candidate.relevance = analyzed.relevance_weighted(&candidate.hit.title, &candidate.hit.snippet, &weights);
        if !allowed.is_empty() && !allowed.iter().any(|domain| crate::search::under(&url, domain)) {
            continue;
        }
        if blocked.iter().any(|domain| crate::search::under(&url, domain)) {
            continue;
        }
        // A specialist's own search chose what it returned, on the words that name no subject: the question's words
        // (`rust`, `crate`) are not in a registry entry, and weighing it against them would drop every one.
        let by_specialists = candidate
            .hit
            .sources
            .iter()
            .all(|source| Engine::from_name(&source.engine).is_some_and(Engine::specialist));
        if candidate.relevance < threshold && !by_specialists {
            dropped += 1;
            continue;
        }
        candidate.score = candidate.score.max(candidate.by_family.values().sum());
        kept.push(candidate);
    }
    // The words come in as one more voice, ranked among the pages that stayed: the engines' orders alone left pages holding
    // the same words in whatever order their index gave them.
    let lexical_scores: Vec<f32> = kept.iter().map(|candidate| candidate.lexical).collect();
    for (candidate, voice) in kept.iter_mut().zip(lexical_voice(&lexical_scores, LEXICAL_WEIGHT)) {
        candidate.score += voice;
    }
    kept.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(b.relevance.total_cmp(&a.relevance))
            .then_with(|| best_rank(a).cmp(&best_rank(b)))
            .then_with(|| a.hit.url.cmp(&b.hit.url))
    });
    let best = kept.first().map_or(1.0, |candidate| candidate.score.max(f64::EPSILON));
    let mut per_domain: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    let mut held_back: Vec<Candidate> = Vec::new();
    for mut candidate in kept {
        let domain = candidate
            .hit
            .domain
            .clone()
            .or_else(|| domain_of(&candidate.hit.url))
            .unwrap_or_default();
        let count = per_domain.entry(domain).or_insert(0);
        candidate.hit.sources.sort_by_key(|source| source.rank);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=1, scaled
        {
            candidate.hit.score = Some(((candidate.score / best) * 1000.0).round().clamp(0.0, 1000.0) as u16);
        }
        candidate.hit.canonical = Some(canonical(&candidate.hit.url).unwrap_or_default());
        // `doi.org` is a resolver, not a site: the papers it leads to are as many sites as there are journals.
        if *count < PER_DOMAIN || candidate.hit.url.starts_with("https://doi.org/") {
            *count += 1;
            out.push(candidate.hit);
        } else {
            held_back.push(candidate);
        }
        if out.len() >= limit {
            break;
        }
    }
    // A thin answer takes the pages the cap held back rather than say less than it knows (but a list is not filled
    // with one domain to reach the count asked for: the cap gives in only below four results).
    if out.len() < limit.min(4) {
        for candidate in held_back {
            if out.len() >= limit {
                break;
            }
            out.push(candidate.hit);
        }
    }
    out.truncate(limit);
    (out, dropped)
}

/// The engines that answered with results none of which looks like an answer to this question, while another engine
/// did produce one. Nothing else tells a degraded answer from a good one: the status is 200 and the page is long.
///
/// Measured on the real web (2026-11-29, `docs/research/web-infrastructure/`): Bing answered "prix immobilier Abidjan 2026" with fuel
/// prices and "rust reqwest timeout configuration" with the Rust language, the game and the metal — pages that share
/// one word with the question. When the whole pool is like that, no engine is called degraded: judging one would be
/// judging them all on no evidence, and the answer already says nothing relevant was found.
///
/// It cannot take out a useful engine: one page of the list holding more than half the question keeps the whole list,
/// and a list where no page does is one whose every page the per-hit rule scores 0 and drops on its own. What leaves
/// with a degraded list is only what it duplicated from another engine's answer, which is the false corroboration this
/// exists to stop.
fn degraded_engines(analyzed: &Analyzed, lists: &[(Engine, Vec<SearchHit>)]) -> Vec<Engine> {
    let credible = |hits: &[SearchHit]| hits.iter().any(|hit| analyzed.covers_most(&hit.title, &hit.snippet));
    if !lists.iter().any(|(_, hits)| credible(hits)) {
        return Vec::new();
    }
    lists
        .iter()
        .filter(|(_, hits)| hits.len() >= DEGRADED_MIN && !credible(hits))
        .map(|(engine, _)| *engine)
        .collect()
}

/// A report line for `engine`, with the index family it answers from.
fn engine_report(engine: Engine, outcome: EngineOutcome, results: usize) -> EngineReport {
    EngineReport::new(engine.name(), outcome, results).in_family(engine.family().label())
}

/// The best (smallest) rank any engine gave `candidate`.
fn best_rank(candidate: &Candidate) -> u32 {
    candidate
        .hit
        .sources
        .iter()
        .map(|source| source.rank)
        .min()
        .unwrap_or(u32::MAX)
}

impl SearchProvider for KeylessSearch {
    fn name(&self) -> &'static str {
        "keyless"
    }

    fn covers(&self, _vertical: Vertical) -> bool {
        true
    }

    fn note(&self) -> Option<String> {
        Some(
            "Searched without a key, over independent indexes (Bing, through DuckDuckGo and Bing itself; Mojeek's own \
             crawler) plus Wikipedia, Stack Overflow and Hacker News. It covers the open web, not the live one: an \
             engine that is blocked or rate-limited is reported and left out, and the answer says when few relevant \
             results were found. A host's search provider with a key searches further and more reliably; several have \
             a free plan (Tavily, Exa, LangSearch...), set up in Settings, Web search."
                .to_owned(),
        )
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move { self.search_report(http, query).await.map(|answer| answer.hits) })
    }

    #[allow(clippy::too_many_lines)] // the one place where every outcome is turned into a report line
    fn search_report<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> crate::search::ReportFuture<'a> {
        Box::pin(async move {
            let analyzed = analyze(&query.query);
            // What the caller asked for in language and country, else what the words suggest.
            let locale = Locale::of(analyzed.language, query);
            // `site:` narrows the results even where the engine ignored it; `filetype:` is left to the engines.
            let mut asked = query.clone();
            // News is what happened lately: a week unless the caller says otherwise.
            if asked.vertical == Vertical::News && asked.freshness.is_none() {
                asked.freshness = Some(Freshness::Week);
            }
            if let Some(site) = &analyzed.site
                && !asked.allowed_domains.iter().any(|domain| domain == site)
            {
                asked.allowed_domains.push(site.clone());
            }
            // The route: a vertical is asked only when the question is the kind it answers. Stack Overflow holds no
            // encyclopaedia and no news, and asking it anyway is how a French definition question came back with Java
            // questions (measured: `docs/research/web-infrastructure/data/after-live.txt`).
            let available = self.asked();
            let vertical = query.vertical;
            let engines: Vec<Engine> = available
                .iter()
                .copied()
                .filter(|engine| serves(vertical, *engine))
                .filter(|engine| match (vertical, engine) {
                    (Vertical::Web, Engine::StackExchange) => analyzed.code,
                    (Vertical::Web, Engine::HackerNews) => analyzed.code || analyzed.news,
                    (Vertical::Web, specialist) => analyzed.names(specialist.cues()),
                    _ => true,
                })
                .collect();
            let resting: Vec<(Engine, Refusal)> = self.health.waiting();
            let answers = futures_util::future::join_all(
                engines
                    .iter()
                    .map(|&engine| self.ask(http, engine, &asked, &analyzed, &locale)),
            )
            .await;
            let mut report = SearchReport::default();
            let mut lists = Vec::new();
            for (engine, answer) in engines.iter().copied().zip(answers) {
                match answer {
                    Ok(hits) => lists.push((engine, hits)),
                    Err(Refusal::Refused(why)) => {
                        let rest = refused_rest(engine);
                        self.rest(engine, rest, Refusal::Refused(why.clone()));
                        report.push(engine_report(engine, EngineOutcome::Refused, 0));
                        report.note(format!(
                            "{} refused ({why}), left out for {}",
                            engine.label(),
                            if rest >= Duration::from_hours(1) {
                                "an hour"
                            } else {
                                "two minutes"
                            }
                        ));
                    }
                    Err(Refusal::Blocked(why)) => {
                        self.rest(engine, REFUSED_REST, Refusal::Blocked(why.clone()));
                        report.push(engine_report(engine, EngineOutcome::Blocked, 0));
                        report.note(format!(
                            "{} blocked the request ({why}), left out for an hour",
                            engine.label()
                        ));
                    }
                    Err(Refusal::Slow) => {
                        self.rest(engine, SLOW_REST, Refusal::Slow);
                        report.push(engine_report(engine, EngineOutcome::Slow, 0));
                        report.note(format!(
                            "{} did not answer in {} s, left out for ten minutes",
                            engine.label(),
                            engine.patience().as_secs()
                        ));
                    }
                    Err(Refusal::Failed(why)) => {
                        report.push(engine_report(engine, EngineOutcome::Failed, 0));
                        report.note(format!("{}: {why}", engine.label()));
                    }
                }
            }
            // An engine that answered with results none of which even looks like an answer to this question served
            // something else: a degraded page for this address keeps its 200 and its result count, so the only signal
            // is the content. Its list is left out of the fusion, and the report says so — a page of it could
            // otherwise pass for a corroboration of another engine's.
            let degraded = degraded_engines(&analyzed, &lists);
            for (engine, hits) in &lists {
                let outcome = if degraded.contains(engine) {
                    EngineOutcome::Degraded
                } else if hits.is_empty() {
                    EngineOutcome::NoResults
                } else {
                    EngineOutcome::Answered
                };
                report.push(engine_report(*engine, outcome, hits.len()));
            }
            for engine in &degraded {
                report.note(format!(
                    "{} answered with pages about another subject than the query; its results were left out",
                    engine.label()
                ));
            }
            lists.retain(|(engine, _)| !degraded.contains(engine));
            for engine in Engine::ALL {
                if serves(vertical, engine) && available.contains(&engine) && !engines.contains(&engine) {
                    report.push(engine_report(engine, EngineOutcome::NotAsked, 0));
                }
            }
            for (engine, refusal) in resting {
                report.push(engine_report(engine, EngineOutcome::Rested, 0));
                report.note(format!("{} is resting: {}", engine.label(), refusal.reason()));
            }
            let (hits, dropped) = fuse(
                &analyzed,
                lists,
                self.threshold(),
                &query.allowed_domains,
                &query.blocked_domains,
                query.max_results,
            );
            report.dropped = dropped;
            report.insufficient = hits.len() < query.max_results;
            if vertical == Vertical::Web && !analyzed.code && !analyzed.news {
                report.note(
                    "Stack Overflow and Hacker News were not asked: the question names no code and no news".to_owned(),
                );
            }
            if hits.is_empty() {
                let mut reasons: Vec<String> = report.notes.clone();
                if dropped > 0 {
                    reasons.push(format!(
                        "{dropped} results talked about another subject and were dropped"
                    ));
                }
                return Err(Error::new(
                    ErrorKind::Unavailable,
                    format!(
                        "the keyless sources found nothing relevant for “{}”{}",
                        query.query,
                        if reasons.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", reasons.join("; "))
                        }
                    ),
                ));
            }
            Ok(SearchAnswer { hits, report })
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_source_that_wants_a_gap_is_left_out_until_it_has_passed() {
        let health = SearchHealth::new();
        assert!(!health.rests(Engine::Gdelt));
        health.note_asked(Engine::Gdelt);
        assert!(
            health.rests(Engine::Gdelt),
            "asked a moment ago: GDELT wants six seconds"
        );
        assert_eq!(health.resting(), 0, "it is waiting, not resting: nothing is reported");
        // A source with no gap is never held back by one.
        health.note_asked(Engine::Bing);
        assert!(!health.rests(Engine::Bing));
    }

    use std::io::Write as _;

    use super::*;

    #[test]
    fn an_abstract_is_put_back_in_order_and_a_wild_position_allocates_nothing() {
        let index = serde_json::json!({"world": [1], "Hello": [0], "far": [4_000_000_000_u64], "again": [2]});
        assert_eq!(abstract_of(&index), "Hello world again");
        assert_eq!(abstract_of(&serde_json::json!(null)), "");
    }

    #[test]
    fn news_is_asked_newest_first_in_the_language_of_the_question() {
        let endpoints = Endpoints::default();
        let locale = Locale {
            tag: "fr".to_owned(),
            region: None,
        };
        let mut query = SearchQuery::new("sommet climat");
        query.vertical = Vertical::News;
        let hn = endpoints.url(Engine::HackerNews, &query, &locale).unwrap();
        assert!(hn.path().ends_with("/search_by_date"), "{hn}");
        query.vertical = Vertical::Web;
        let hn = endpoints.url(Engine::HackerNews, &query, &locale).unwrap();
        assert!(hn.path().ends_with("/search"), "{hn}");
        let gdelt = endpoints.url(Engine::Gdelt, &query, &locale).unwrap();
        assert!(
            gdelt.query().unwrap().contains("sourcelang%3Afrench")
                || gdelt.query().unwrap().contains("sourcelang:french"),
            "{gdelt}"
        );
    }

    #[test]
    fn the_words_are_a_voice_ranked_among_the_results_and_equal_scores_share_a_rank() {
        let voices = lexical_voice(&[2.0, 5.0, 5.0, 0.0], 1.0);
        assert!(
            (voices[1] - 1.0 / 61.0).abs() < 1e-12 && (voices[1] - voices[2]).abs() < 1e-12,
            "{voices:?}"
        );
        assert!((voices[0] - 1.0 / 63.0).abs() < 1e-12, "{voices:?}");
        assert!(voices[3].abs() < 1e-12);
        assert!(lexical_voice(&[3.0], 0.0).iter().all(|voice| *voice == 0.0));
    }

    #[test]
    fn a_page_holding_the_words_passes_one_the_index_ranked_higher_without_them() {
        // Same engine rank order: the second page says what the question asks, the first only half of it.
        let docs = [
            ("Rust clients", "An overview of clients."),
            ("reqwest timeout", "Set a timeout in reqwest."),
        ];
        let base = [1.0 / 61.0, 1.0 / 62.0];
        let off = rerank_lexically("reqwest timeout", &docs, &base, 0.0);
        let on = rerank_lexically("reqwest timeout", &docs, &base, 1.0);
        assert!(off[0] > off[1], "{off:?}");
        assert!(on[1] > on[0], "{on:?}");
    }

    fn hit(engine: &str, rank: u32, url: &str, title: &str, snippet: &str) -> SearchHit {
        let mut hit = SearchHit::new(title, url, snippet);
        hit.domain = domain_of(url);
        hit.canonical = canonical(url);
        hit.sources = vec![HitSource {
            engine: engine.to_owned(),
            rank,
        }];
        hit
    }

    #[test]
    fn a_gzip_answer_is_read() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(br#"{"items": []}"#).unwrap();
        let packed = encoder.finish().unwrap();
        assert_eq!(&*gunzip(&packed), br#"{"items": []}"#);
        assert_eq!(&*gunzip(b"{}"), b"{}", "plain stays plain");
    }

    #[test]
    fn the_entities_and_tags_a_source_leaves_are_removed() {
        assert_eq!(
            plain("Rust <span class=\"searchmatch\">async</span> &quot;HTTP&quot; &amp; more"),
            "Rust async \"HTTP\" & more"
        );
        assert_eq!(
            plain("d&#039;assimilation l&#x27;eau AT&T"),
            "d'assimilation l'eau AT&T"
        );
    }

    #[test]
    fn a_page_two_engines_of_one_index_give_rises_once() {
        // DuckDuckGo and Bing read the same index: their common page is not two confirmations.
        let analyzed = analyze("rust timeout");
        let ddg = vec![hit(
            "duckduckgo",
            1,
            "https://docs.rs/tokio/timeout",
            "Tokio timeout",
            "rust timeout",
        )];
        let bing = vec![
            hit(
                "bing",
                1,
                "https://docs.rs/tokio/timeout",
                "Tokio timeout",
                "rust timeout",
            ),
            hit("bing", 2, "https://example.test/x", "rust timeout", "a page"),
        ];
        let (hits, _) = fuse(
            &analyzed,
            vec![(Engine::DuckDuckGo, ddg), (Engine::Bing, bing)],
            0.0,
            &[],
            &[],
            10,
        );
        assert_eq!(hits.len(), 2, "{hits:#?}");
        assert_eq!(hits[0].url, "https://docs.rs/tokio/timeout");
        assert_eq!(
            hits[0].sources.len(),
            2,
            "provenance keeps both engines: {:?}",
            hits[0].sources
        );
    }

    #[test]
    fn two_independent_indexes_outrank_one() {
        let analyzed = analyze("rust timeout");
        let mojeek = vec![hit("mojeek", 2, "https://a.test/page", "rust timeout", "rust timeout")];
        let bing = vec![hit("bing", 1, "https://b.test/page", "rust timeout", "rust timeout")];
        let (hits, _) = fuse(
            &analyzed,
            vec![(Engine::Mojeek, mojeek), (Engine::Bing, bing)],
            0.0,
            &[],
            &[],
            10,
        );
        // The Bing page is first (rank 1 of a general index), the Mojeek one second.
        assert_eq!(hits[0].url, "https://b.test/page", "{hits:#?}");
        let agreed = [
            hit("mojeek", 3, "https://c.test/page", "rust timeout", "rust timeout"),
            hit("bing", 3, "https://c.test/page", "rust timeout", "rust timeout"),
        ];
        let single = [hit("bing", 1, "https://d.test/page", "rust timeout", "rust timeout")];
        let (hits, _) = fuse(
            &analyzed,
            vec![
                (Engine::Mojeek, vec![agreed[0].clone()]),
                (Engine::Bing, vec![single[0].clone(), agreed[1].clone()]),
            ],
            0.0,
            &[],
            &[],
            10,
        );
        assert_eq!(hits[0].url, "https://c.test/page", "both indexes agree: {hits:#?}");
    }

    #[test]
    fn an_off_topic_result_is_dropped_and_counted() {
        let analyzed = analyze("prix immobilier Abidjan 2026");
        let wikipedia = vec![hit(
            "wikipedia",
            1,
            "https://fr.wikipedia.org/wiki/Abidjan",
            "Abidjan",
            "Abidjan est la ville la plus peuplée de Côte d'Ivoire.",
        )];
        let bing = vec![hit(
            "bing",
            1,
            "https://example.test/prix",
            "Prix de l'immobilier à Abidjan en 2026",
            "Les prix de l'immobilier à Abidjan en 2026.",
        )];
        let (hits, dropped) = fuse(
            &analyzed,
            vec![(Engine::Wikipedia, wikipedia), (Engine::Bing, bing)],
            RELEVANT_ENOUGH,
            &[],
            &[],
            10,
        );
        assert_eq!(hits.len(), 1, "{hits:#?}");
        assert_eq!(hits[0].url, "https://example.test/prix");
        assert_eq!(dropped, 1);
    }

    #[test]
    fn one_domain_cannot_fill_the_list_unless_nothing_else_is_left() {
        let analyzed = analyze("rust book");
        let mut bing = Vec::new();
        for n in 0..6 {
            bing.push(hit(
                "bing",
                n + 1,
                &format!("https://doc.rust-lang.org/{n}"),
                "The Rust Book",
                "rust book",
            ));
        }
        let (hits, _) = fuse(&analyzed, vec![(Engine::Bing, bing)], 0.0, &[], &[], 6);
        assert_eq!(hits.len(), 6, "the cap gives in when it would empty the list");
        let mut mixed = Vec::new();
        for n in 0..4 {
            mixed.push(hit(
                "bing",
                n + 1,
                &format!("https://doc.rust-lang.org/{n}"),
                "The Rust Book",
                "rust book",
            ));
        }
        mixed.push(hit("bing", 5, "https://other.test/x", "Rust book", "rust book"));
        let (hits, _) = fuse(&analyzed, vec![(Engine::Bing, mixed)], 0.0, &[], &[], 6);
        assert!(hits.len() <= 5, "{hits:#?}");
        assert!(
            hits.iter().take(3).any(|h| h.url.contains("other.test")),
            "another domain is shown while the cap holds: {hits:#?}"
        );
    }

    #[test]
    fn a_canonical_page_is_kept_once() {
        let analyzed = analyze("tokio timeout");
        let a = hit(
            "bing",
            1,
            "https://docs.rs/tokio?utm_source=x",
            "tokio timeout",
            "tokio timeout",
        );
        let b = hit(
            "mojeek",
            1,
            "https://www.docs.rs/tokio/#timeout",
            "tokio timeout",
            "tokio timeout",
        );
        let (hits, _) = fuse(
            &analyzed,
            vec![(Engine::Bing, vec![a]), (Engine::Mojeek, vec![b])],
            0.0,
            &[],
            &[],
            10,
        );
        assert_eq!(hits.len(), 1, "{hits:#?}");
        assert_eq!(hits[0].sources.len(), 2);
    }

    #[test]
    fn the_answer_keeps_the_best_score_in_per_mille() {
        let analyzed = analyze("rust");
        let first = hit("bing", 1, "https://a.test/", "Rust", "rust");
        let second = hit("bing", 5, "https://b.test/", "Rust", "rust");
        let (hits, _) = fuse(&analyzed, vec![(Engine::Bing, vec![first, second])], 0.0, &[], &[], 10);
        assert_eq!(hits[0].score, Some(1000));
        assert!(hits[1].score.unwrap_or(1000) < 1000, "{:?}", hits[1].score);
    }

    #[test]
    fn an_engine_that_answers_another_question_is_left_out() {
        // Measured 2026-11-29: Bing answered "rust reqwest timeout configuration" with the Rust language, the game and
        // the metal, while the question is about a library. Another engine found the library, so the page that answers
        // is not lost by leaving the degraded engine out.
        let analyzed = analyze("rust reqwest timeout configuration");
        let bing = vec![
            hit(
                "bing",
                1,
                "https://www.rust-lang.org/",
                "Rust Programming Language",
                "A language empowering everyone to build reliable software",
            ),
            hit(
                "bing",
                2,
                "https://store.steampowered.com/rust",
                "Rust on Steam",
                "The only aim in Rust is to survive",
            ),
            hit(
                "bing",
                3,
                "https://en.wikipedia.org/wiki/Rust",
                "Rust (programming language)",
                "The first stable release, Rust 1.0, was published in May 2015",
            ),
        ];
        let wikipedia = vec![hit(
            "wikipedia",
            1,
            "https://en.wikipedia.org/wiki/Reqwest",
            "Reqwest",
            "Reqwest is a Rust HTTP client with per-request timeouts",
        )];
        let lists = vec![(Engine::Bing, bing), (Engine::Wikipedia, wikipedia)];
        assert_eq!(degraded_engines(&analyzed, &lists), vec![Engine::Bing]);
        // Two pages are a thin answer, not a pattern.
        let thin = vec![(
            Engine::Mojeek,
            vec![hit("mojeek", 1, "https://a.test/", "Rust", "a language")],
        )];
        assert!(degraded_engines(&analyzed, &thin).is_empty());
    }

    #[test]
    fn an_engine_that_found_the_answer_keeps_its_list_whatever_its_other_pages() {
        // The rule must not cost the engine that answered: a page holding more than half the question is enough, so a
        // list of pages about the Rust language is kept whole when one of them is the reqwest client's timeout.
        let analyzed = analyze("rust reqwest timeout configuration");
        let bing = vec![
            hit(
                "bing",
                1,
                "https://www.rust-lang.org/",
                "Rust Programming Language",
                "A language empowering everyone to build reliable software",
            ),
            hit(
                "bing",
                2,
                "https://store.steampowered.com/rust",
                "Rust on Steam",
                "The only aim in Rust is to survive",
            ),
            hit(
                "bing",
                3,
                "https://en.wikipedia.org/wiki/Rust",
                "Rust (programming language)",
                "The first stable release, Rust 1.0, was published in May 2015",
            ),
            hit(
                "bing",
                4,
                "https://docs.rs/reqwest/latest/reqwest/struct.Client.html",
                "reqwest::Client",
                "Set a timeout on a reqwest client configuration",
            ),
        ];
        let wikipedia = vec![hit(
            "wikipedia",
            1,
            "https://en.wikipedia.org/wiki/Reqwest",
            "Reqwest",
            "Reqwest is a Rust HTTP client with per-request timeouts",
        )];
        let lists = [(Engine::Bing, bing), (Engine::Wikipedia, wikipedia)];
        assert!(degraded_engines(&analyzed, &lists).is_empty(), "Bing found the answer");
    }

    #[test]
    fn nothing_is_degraded_when_no_engine_answers_the_question() {
        // The whole pool talks about something else: no engine is singled out, and the answer already says that nothing
        // relevant was found. Judging one of them would be judging the pool on no evidence.
        let analyzed = analyze("reciprocal rank fusion formula");
        let wikipedia = vec![
            hit("wikipedia", 1, "https://w.test/1", "Rank correlation", "a statistic"),
            hit("wikipedia", 2, "https://w.test/2", "Reciprocal", "an algebraic inverse"),
            hit("wikipedia", 3, "https://w.test/3", "Formula", "an expression"),
        ];
        assert!(degraded_engines(&analyzed, &[(Engine::Wikipedia, wikipedia)]).is_empty());
    }

    #[test]
    fn a_health_given_to_two_providers_is_shared() {
        // The host builds its providers again at every turn (measured 2026-12-01): a table inside the provider was new
        // each time, so a source that had just served a challenge was asked again at the next turn.
        let health = SearchHealth::new();
        let first = KeylessSearch::new().with_health(health.clone());
        let second = KeylessSearch::new().with_health(health.clone());
        assert!(first.asked().contains(&Engine::Bing));
        first.rest(Engine::Bing, REFUSED_REST, Refusal::Blocked("a challenge".to_owned()));
        assert_eq!(health.resting(), 1);
        assert!(
            !second.asked().contains(&Engine::Bing),
            "the next turn would ask it again"
        );
        // A provider built without the health keeps a table of its own; a rest is forgotten on purpose.
        assert!(KeylessSearch::new().asked().contains(&Engine::Bing));
        health.clear();
        assert_eq!(health.resting(), 0);
    }

    /// A search must not be padded: the report says it was insufficient, and it counts what it dropped.
    #[test]
    fn an_insufficient_answer_is_flagged() {
        let analyzed = analyze("tokio select macro");
        let off = vec![hit("wikipedia", 1, "https://w.test/1", "Filip Custic", "an artist")];
        let (hits, dropped) = fuse(&analyzed, vec![(Engine::Wikipedia, off)], RELEVANT_ENOUGH, &[], &[], 8);
        assert!(hits.is_empty(), "{hits:#?}");
        assert_eq!(dropped, 1);
        let report = SearchReport {
            dropped,
            insufficient: true,
            ..SearchReport::default()
        };
        assert!(report.insufficient && report.dropped == 1);
    }
}
