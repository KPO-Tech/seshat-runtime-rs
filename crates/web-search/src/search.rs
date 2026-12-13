//! `web_search`: providers tried in order, the first with results wins.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use tokio::time::Instant;

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue};
use reqwest::{StatusCode, Url};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use seshat_core_egress::{EgressClient, EgressPolicy, EgressRequest, SendError};
use seshat_core_types::{Error, ErrorKind};

use seshat_web_fetch::shared::mark;
use seshat_web_fetch::shared::text::{field as text, plain};

/// One result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SearchHit {
    /// The page's title.
    pub title: String,
    /// Its address, as the engine gave it (its redirects unwrapped).
    pub url: String,
    /// What the provider says of it.
    pub snippet: String,
    /// When it was published, as the provider writes it.
    pub date: Option<String>,
    /// The one address this page stands for, so that two engines' links to it are one result.
    pub canonical: Option<String>,
    /// The host it lives on, without `www.`.
    pub domain: Option<String>,
    /// Each engine that returned it, with the rank it gave it there (1 is that engine's first).
    pub sources: Vec<HitSource>,
    /// The fused score, in per-mille (1000 is the best result of this search). A rank among the results, not a
    /// probability: it is what the fusion computed, and it is only comparable within one answer.
    pub score: Option<u16>,
}

/// One engine's placement of a result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct HitSource {
    /// The engine's name (`duckduckgo`, `bing`, `mojeek`, `wikipedia`, `stackexchange`, `hackernews`, or a provider's).
    pub engine: String,
    /// Its rank there, from 1, ads not counted.
    pub rank: u32,
}

impl HitSource {
    /// `engine` placed the page at `rank`.
    #[must_use]
    pub fn new(engine: impl Into<String>, rank: u32) -> Self {
        Self {
            engine: engine.into(),
            rank,
        }
    }
}

impl SearchHit {
    /// A hit, with nothing known of its provenance yet.
    #[must_use]
    pub fn new(title: impl Into<String>, url: impl Into<String>, snippet: impl Into<String>) -> Self {
        let url = url.into();
        Self {
            title: title.into(),
            canonical: canonical(&url),
            domain: domain_of(&url),
            url,
            snippet: snippet.into(),
            date: None,
            sources: Vec::new(),
            score: None,
        }
    }
}

/// What one engine did in a search, for the answer's report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct EngineReport {
    /// The engine's name.
    pub engine: String,
    /// The index it answers from, when the provider knows: two engines of one family are not independent.
    pub family: Option<String>,
    /// How it ended.
    pub outcome: EngineOutcome,
    /// How many results it gave.
    pub results: usize,
}

impl EngineReport {
    /// A report line: `engine` ended `outcome`, with `results`.
    #[must_use]
    pub fn new(engine: &str, outcome: EngineOutcome, results: usize) -> Self {
        Self {
            engine: engine.to_owned(),
            family: None,
            outcome,
            results,
        }
    }

    /// A report line; the family is left to the provider.
    #[must_use]
    pub fn answered(engine: &str, results: usize) -> Self {
        Self {
            engine: engine.to_owned(),
            family: None,
            outcome: if results == 0 {
                EngineOutcome::NoResults
            } else {
                EngineOutcome::Answered
            },
            results,
        }
    }

    /// The same, with the index family named.
    #[must_use]
    pub fn in_family(mut self, family: &str) -> Self {
        self.family = Some(family.to_owned());
        self
    }
}

/// How one engine ended a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EngineOutcome {
    /// It answered with results.
    Answered,
    /// It answered that it has nothing.
    NoResults,
    /// It answered a challenge page, or refused the address.
    Blocked,
    /// It answered with results that talk about another subject than the query (a degraded page for this address).
    Degraded,
    /// It refused (a quota).
    Refused,
    /// It did not answer in time.
    Slow,
    /// It failed this once (a network error, a page that could not be read).
    Failed,
    /// It was left out because it refused or timed out recently.
    Rested,
    /// It was not asked, by configuration.
    NotAsked,
}

impl EngineOutcome {
    /// How the report says it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::NoResults => "no results",
            Self::Blocked => "blocked",
            Self::Degraded => "degraded",
            Self::Refused => "refused",
            Self::Slow => "slow",
            Self::Failed => "failed",
            Self::Rested => "resting",
            Self::NotAsked => "not asked",
        }
    }
}

/// What a search cost and produced, engine by engine: what lets the answer say it found little, or nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SearchReport {
    /// One line per engine of the provider.
    pub engines: Vec<EngineReport>,
    /// How many results were dropped because they talked about another subject (or were excluded).
    pub dropped: usize,
    /// Whether fewer relevant results were found than were asked for: the answer must say so rather than pad.
    pub insufficient: bool,
    /// What went wrong, engine by engine, in the order it happened.
    pub notes: Vec<String>,
}

impl SearchReport {
    /// A report with nothing in it.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a line.
    pub fn push(&mut self, report: EngineReport) {
        self.engines.push(report);
    }

    /// Adds a note the model reads (an engine that refused, a quota, a timeout).
    pub fn note(&mut self, note: impl Into<String>) {
        self.notes.push(note.into());
    }

    /// The report of one provider that knows nothing of its engines (its own answer, as a whole).
    #[must_use]
    pub fn of_one(name: &str, results: usize) -> Self {
        let mut report = Self::default();
        report.push(EngineReport::answered(name, results));
        report
    }
}

/// A provider's answer: its hits, and what it took to get them.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SearchAnswer {
    /// The results, best first.
    pub hits: Vec<SearchHit>,
    /// What each engine did.
    pub report: SearchReport,
}

impl SearchAnswer {
    /// Hits with the report that says where they came from.
    #[must_use]
    pub fn new(hits: Vec<SearchHit>, report: SearchReport) -> Self {
        Self { hits, report }
    }
}

/// How recent the results must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Freshness {
    /// The last day.
    Day,
    /// The last week.
    Week,
    /// The last month.
    Month,
    /// The last year.
    Year,
}

impl Freshness {
    /// How many days back it reaches.
    #[must_use]
    pub fn days(self) -> u32 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Year => 365,
        }
    }

    /// `DuckDuckGo`'s date filter (`df`).
    pub(crate) fn duckduckgo(self) -> &'static str {
        match self {
            Self::Day => "d",
            Self::Week => "w",
            Self::Month => "m",
            Self::Year => "y",
        }
    }

    /// `Bing`'s freshness filter (`filters=ex1:"ez1"`), when it has one: it stops at the month.
    pub(crate) fn bing(self) -> Option<&'static str> {
        match self {
            Self::Day => Some("ez1"),
            Self::Week => Some("ez2"),
            Self::Month => Some("ez3"),
            Self::Year => None,
        }
    }

    /// `SearXNG`'s `time_range`.
    pub(crate) fn searx(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

/// Which part of the web a search is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Vertical {
    /// Pages of any kind (the default).
    #[default]
    Web,
    /// Recent news articles: newspapers, agencies, the week's stories.
    News,
    /// Scholarly work: papers, articles, books with their authors and how often they are cited.
    Academic,
}

impl Vertical {
    /// Its name, in the answer and the cache.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::News => "news",
            Self::Academic => "academic",
        }
    }
}

/// What is asked of a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchQuery {
    /// The query.
    pub query: String,
    /// The most hits wanted.
    pub max_results: usize,
    /// Only these domains, when not empty.
    pub allowed_domains: Vec<String>,
    /// Never these domains.
    pub blocked_domains: Vec<String>,
    /// How recent the results must be, when the caller says; `None` lets the engines decide.
    pub freshness: Option<Freshness>,
    /// The language asked for (a tag such as `fr`), instead of the one the query's words suggest.
    pub lang: Option<String>,
    /// The country asked for (two letters such as `FR`), instead of the default for the language.
    pub region: Option<String>,
    /// Which part of the web: pages, news or scholarly work.
    pub vertical: Vertical,
}

impl SearchQuery {
    /// `query`, eight results at most, no domain rule, no freshness or locale of its own.
    #[must_use]
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            max_results: 8,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            freshness: None,
            lang: None,
            region: None,
            vertical: Vertical::Web,
        }
    }
}

/// A future a provider returns.
pub type SearchFuture<'a> = Pin<Box<dyn Future<Output = seshat_core_types::Result<Vec<SearchHit>>> + Send + 'a>>;

/// A future returning an answer with its report.
pub type ReportFuture<'a> = Pin<Box<dyn Future<Output = seshat_core_types::Result<SearchAnswer>> + Send + 'a>>;

/// A search service.
pub trait SearchProvider: Send + Sync {
    /// Its name, shown with its results.
    fn name(&self) -> &str;

    /// Searches `query` with `http`.
    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a>;

    /// The same search, with what it cost: the engines asked, what each did, and what was dropped. A provider that
    /// does not tell (most of them answer as one service) reports itself as one engine.
    fn search_report<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> ReportFuture<'a> {
        let name = self.name();
        Box::pin(async move {
            let hits = self.search(http, query).await?;
            let report = SearchReport::of_one(name, hits.len());
            Ok(SearchAnswer::new(hits, report))
        })
    }

    /// What the answer should say of where the results come from, when it is not the usual (the keyless sources say
    /// they are not the whole web).
    fn note(&self) -> Option<String> {
        None
    }

    /// Whether it can search `vertical`: a provider that cannot tell news or scholarly work from the rest is not asked
    /// for them, since its pages would be given as what they are not. Only the web by default.
    fn covers(&self, vertical: Vertical) -> bool {
        vertical == Vertical::Web
    }
}

fn secret(value: &str) -> seshat_core_types::Result<HeaderValue> {
    let mut value = HeaderValue::from_str(value)
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "the search key is not a valid header value"))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Sends `request` and reads its JSON, with the provider's name in the errors.
async fn answer(name: &str, request: EgressRequest) -> seshat_core_types::Result<Value> {
    let response = request
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|error| match error {
            SendError::Denied(error) => error,
            other => Error::new(ErrorKind::Unavailable, format!("{name} could not be reached: {other}")),
        })?;
    let status = response.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(Error::new(
            ErrorKind::Auth,
            format!("{name} refused the key ({status})"),
        ));
    }
    if !status.is_success() {
        return Err(Error::new(ErrorKind::Unavailable, format!("{name} answered {status}")));
    }
    let body = response
        .bytes()
        .await
        .map_err(|error| Error::new(ErrorKind::Unavailable, format!("{name}'s answer was cut: {error}")))?;
    serde_json::from_slice(&body)
        .map_err(|_| Error::new(ErrorKind::Provider, format!("{name} sent an answer that is not JSON")))
}

/// The first of `fields` of `value` that holds text.
fn first_text(value: &Value, fields: &[&str]) -> String {
    fields
        .iter()
        .map(|field| text(value, field))
        .find(|found| !found.is_empty())
        .unwrap_or_default()
}

/// The longest snippet kept: a provider that sends whole pages (Jina) must not fill the model's context.
const SNIPPET_CHARS: usize = 500;

/// `snippet` cut to [`SNIPPET_CHARS`] on a character boundary, with an ellipsis when cut, its blank runs made one space.
fn clip(snippet: &str) -> String {
    let flat = snippet.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(SNIPPET_CHARS) {
        Some((end, _)) => format!("{}…", flat[..end].trim_end()),
        None => flat,
    }
}

/// Tavily (`https://api.tavily.com/search`), with a key.
pub struct Tavily {
    key: String,
    url: String,
}

impl Tavily {
    /// The service with `key`.
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            url: "https://api.tavily.com/search".to_owned(),
        }
    }

    /// Sets the address (a test server).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }
}

impl SearchProvider for Tavily {
    fn name(&self) -> &'static str {
        "tavily"
    }

    fn covers(&self, vertical: Vertical) -> bool {
        vertical != Vertical::Academic
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move {
            let mut body = json!({
                "query": query.query,
                "max_results": query.max_results,
                "search_depth": "basic",
                "include_answer": false,
            });
            if !query.allowed_domains.is_empty() {
                body["include_domains"] = json!(query.allowed_domains);
            }
            if !query.blocked_domains.is_empty() {
                body["exclude_domains"] = json!(query.blocked_domains);
            }
            if let Some(freshness) = query.freshness {
                body["days"] = json!(freshness.days());
            }
            if query.vertical == Vertical::News {
                body["topic"] = json!("news");
            }
            let request = http
                .post(&self.url)
                .header(AUTHORIZATION, secret(&format!("Bearer {}", self.key))?)
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string());
            let answer = answer("tavily", request).await?;
            Ok(answer["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| {
                    let date = [text(hit, "published_date"), text(hit, "published_on")]
                        .into_iter()
                        .find(|date| !date.is_empty());
                    SearchHit {
                        date,
                        ..SearchHit::new(text(hit, "title"), text(hit, "url"), text(hit, "content"))
                    }
                })
                .collect())
        })
    }
}

/// Brave Search (`https://api.search.brave.com`), with a key.
pub struct Brave {
    key: String,
    url: String,
}

impl Brave {
    /// The service with `key`.
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            url: "https://api.search.brave.com/res/v1/web/search".to_owned(),
        }
    }

    /// Sets the address (a test server).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }
}

impl SearchProvider for Brave {
    fn name(&self) -> &'static str {
        "brave"
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move {
            let count = query.max_results.min(20).to_string();
            let url = Url::parse_with_params(&self.url, [("q", query.query.as_str()), ("count", count.as_str())])
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "the Brave address is not valid"))?;
            let request = http
                .get(url.as_str())
                .header(ACCEPT, HeaderValue::from_static("application/json"))
                .header(HeaderName::from_static("x-subscription-token"), secret(&self.key)?);
            let answer = answer("brave", request).await?;
            Ok(answer["web"]["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| {
                    let age = text(hit, "age");
                    SearchHit {
                        date: (!age.is_empty()).then_some(age),
                        ..SearchHit::new(
                            plain(&text(hit, "title")),
                            text(hit, "url"),
                            plain(&text(hit, "description")),
                        )
                    }
                })
                .collect())
        })
    }
}

/// A `SearXNG` instance, no key; its JSON format must be enabled. An instance behind a login takes a user name and a
/// password (HTTP Basic), one open to its network takes none.
pub struct SearXng {
    base: String,
    login: Option<(String, String)>,
}

impl SearXng {
    /// The instance at `base` (for example `https://searx.example.org`).
    #[must_use]
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_owned(),
            login: None,
        }
    }

    /// Signs in with `user` and `password` (HTTP Basic), for an instance deployed behind a login.
    #[must_use]
    pub fn with_login(mut self, user: impl Into<String>, password: impl Into<String>) -> Self {
        self.login = Some((user.into(), password.into()));
        self
    }
}

impl SearchProvider for SearXng {
    fn name(&self) -> &'static str {
        "searxng"
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move {
            let mut params: Vec<(&str, String)> = vec![("q", query.query.clone()), ("format", "json".to_owned())];
            if let Some(freshness) = query.freshness {
                params.push(("time_range", freshness.searx().to_owned()));
            }
            let url = Url::parse_with_params(&format!("{}/search", self.base), params)
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "the SearXNG address is not valid"))?;
            let mut request = http
                .get(url.as_str())
                .header(ACCEPT, HeaderValue::from_static("application/json"));
            if let Some((user, password)) = &self.login {
                let pair = BASE64.encode(format!("{user}:{password}"));
                request = request.header(AUTHORIZATION, secret(&format!("Basic {pair}"))?);
            }
            let answer = answer("searxng", request).await?;
            Ok(answer["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| {
                    let date = text(hit, "publishedDate");
                    SearchHit {
                        date: (!date.is_empty()).then_some(date),
                        ..SearchHit::new(text(hit, "title"), text(hit, "url"), text(hit, "content"))
                    }
                })
                .collect())
        })
    }
}

/// Exa (`https://api.exa.ai/search`), with a key. Asked as its documentation says (2026-11-17): a JSON `POST` with
/// `numResults`, `includeDomains` and `excludeDomains`, a short text of each page for the snippet.
pub struct Exa {
    key: String,
    url: String,
}

impl Exa {
    /// The service with `key`.
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            url: "https://api.exa.ai/search".to_owned(),
        }
    }

    /// Sets the address (a test server).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }
}

impl SearchProvider for Exa {
    fn name(&self) -> &'static str {
        "exa"
    }

    fn covers(&self, _vertical: Vertical) -> bool {
        true
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move {
            let mut body = json!({
                "query": query.query,
                "numResults": query.max_results.clamp(1, 100),
                "contents": {"text": {"maxCharacters": SNIPPET_CHARS}},
            });
            if !query.allowed_domains.is_empty() {
                body["includeDomains"] = json!(query.allowed_domains);
            }
            if !query.blocked_domains.is_empty() {
                body["excludeDomains"] = json!(query.blocked_domains);
            }
            match query.vertical {
                Vertical::Web => {}
                Vertical::News => body["category"] = json!("news"),
                Vertical::Academic => body["category"] = json!("research paper"),
            }
            let request = http
                .post(&self.url)
                .header(HeaderName::from_static("x-api-key"), secret(&self.key)?)
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string());
            let answer = answer("exa", request).await?;
            Ok(answer["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| {
                    let highlights = hit["highlights"]
                        .as_array()
                        .map(|lines| lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                        .unwrap_or_default();
                    let snippet = if highlights.trim().is_empty() {
                        first_text(hit, &["summary", "text"])
                    } else {
                        highlights
                    };
                    let date = text(hit, "publishedDate");
                    SearchHit {
                        date: (!date.is_empty()).then_some(date),
                        ..SearchHit::new(text(hit, "title"), text(hit, "url"), snippet)
                    }
                })
                .collect())
        })
    }
}

/// `LangSearch` (`https://api.langsearch.com/v1/web-search`), with a key (free). Asked as its documentation says
/// (2026-11-17): a JSON `POST` with `count`, `includeDomains` and `excludeDomains`, snippets only.
pub struct LangSearch {
    key: String,
    url: String,
}

impl LangSearch {
    /// The service with `key`.
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            url: "https://api.langsearch.com/v1/web-search".to_owned(),
        }
    }

    /// Sets the address (a test server).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }
}

impl SearchProvider for LangSearch {
    fn name(&self) -> &'static str {
        "langsearch"
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move {
            let mut body = json!({"query": query.query, "count": query.max_results.clamp(1, 50)});
            if !query.allowed_domains.is_empty() {
                body["includeDomains"] = json!(query.allowed_domains);
            }
            if !query.blocked_domains.is_empty() {
                body["excludeDomains"] = json!(query.blocked_domains);
            }
            let request = http
                .post(&self.url)
                .header(AUTHORIZATION, secret(&format!("Bearer {}", self.key))?)
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body.to_string());
            let answer = answer("langsearch", request).await?;
            Ok(answer["data"]["webPages"]["value"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| {
                    let date = text(hit, "datePublished");
                    SearchHit {
                        date: (!date.is_empty()).then_some(date),
                        ..SearchHit::new(
                            text(hit, "name"),
                            text(hit, "url"),
                            first_text(hit, &["snippet", "summary"]),
                        )
                    }
                })
                .collect())
        })
    }
}

/// Jina search (`https://s.jina.ai`), with a key. Its JSON answer is not described field by field in its documentation;
/// it was read from the real service (2026-11-17): `data`, each result with `title`, `url`, `description`, `date`,
/// `content` and, when the page is read, `publishedTime`. Asked with `X-Respond-With: no-content` so it does not read
/// every page before answering (1.6 s instead of 7 s, and past 20 s once); `web_fetch` reads the page a model wants.
/// Allowed domains go as repeated `site` parameters; it has no way to exclude one.
pub struct Jina {
    key: String,
    url: String,
}

impl Jina {
    /// The service with `key`.
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            url: "https://s.jina.ai/".to_owned(),
        }
    }

    /// Sets the address (a test server).
    #[must_use]
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }
}

impl SearchProvider for Jina {
    fn name(&self) -> &'static str {
        "jina"
    }

    fn search<'a>(&'a self, http: &'a EgressClient, query: &'a SearchQuery) -> SearchFuture<'a> {
        Box::pin(async move {
            let mut params = vec![("q", query.query.as_str())];
            params.extend(query.allowed_domains.iter().map(|domain| ("site", domain.as_str())));
            let url = Url::parse_with_params(&self.url, params)
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "the Jina address is not valid"))?;
            let request = http
                .get(url.as_str())
                .header(ACCEPT, HeaderValue::from_static("application/json"))
                .header(
                    HeaderName::from_static("x-respond-with"),
                    HeaderValue::from_static("no-content"),
                )
                .header(AUTHORIZATION, secret(&format!("Bearer {}", self.key))?);
            let answer = answer("jina", request).await?;
            Ok(answer["data"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|hit| {
                    let date = first_text(hit, &["publishedTime", "date"]);
                    SearchHit {
                        date: (!date.is_empty()).then_some(date),
                        ..SearchHit::new(
                            text(hit, "title"),
                            text(hit, "url"),
                            first_text(hit, &["description", "content"]),
                        )
                    }
                })
                .collect())
        })
    }
}

/// The address `url` stands for, to find the same page twice: no fragment, the host in lower case, no `www.`, no slash
/// at the end of the path, and none of the campaign parameters search engines add (`utm_*`, `gclid`, `fbclid`, ...),
/// which say how a link was followed, not which page it is. `None` for what is not an address.
#[must_use]
pub fn canonical(url: &str) -> Option<String> {
    let mut parsed = Url::parse(url.trim()).ok()?;
    parsed.set_fragment(None);
    let host = parsed.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            !(key.starts_with("utm_")
                || matches!(
                    key.as_str(),
                    "gclid" | "fbclid" | "msclkid" | "yclid" | "mc_cid" | "mc_eid" | "ref_src" | "ref_url"
                ))
        })
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let query = if kept.is_empty() {
        String::new()
    } else {
        let pairs: Vec<String> = kept.into_iter().map(|(key, value)| format!("{key}={value}")).collect();
        format!("?{}", pairs.join("&"))
    };
    let path = parsed.path().trim_end_matches('/').to_owned();
    // A preprint has one address whoever names it: arXiv's page, its PDF, and the DOI arXiv gives it (OpenAlex's).
    if let Some(id) = arxiv_id(&host, &path) {
        return Some(format!("doi.org/10.48550/arxiv.{id}"));
    }
    let port = parsed.port().map(|port| format!(":{port}")).unwrap_or_default();
    Some(format!("{host}{port}{path}{query}"))
}

/// The arXiv identifier (`2005.11401`, no version) that `path` of `host` names: an abstract page, a PDF, or arXiv's DOI.
fn arxiv_id(host: &str, path: &str) -> Option<String> {
    let rest = match host {
        "arxiv.org" => path
            .strip_prefix("/abs/")
            .or_else(|| path.strip_prefix("/pdf/"))?
            .to_owned(),
        "doi.org" => path.to_ascii_lowercase().strip_prefix("/10.48550/arxiv.")?.to_owned(),
        _ => return None,
    };
    let rest = rest.strip_suffix(".pdf").unwrap_or(&rest);
    let id = match rest.rsplit_once('v') {
        Some((id, version)) if !version.is_empty() && version.chars().all(|c| c.is_ascii_digit()) => id,
        _ => rest,
    };
    let (year_month, number) = id.split_once('.')?;
    let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    (year_month.len() == 4 && digits(year_month) && digits(number)).then(|| id.to_owned())
}

/// How well a page answers `query`, from 0 (another subject) to 1 (the page the question names), judged on its title
/// and snippet by the same rule `web_search` filters with — no model, no download, the same answer every time.
///
/// The query's words are weighed against `pool` — the results the search is choosing from, as `(title, snippet)`
/// pairs. A word every result holds says little, a rare one (the subject itself) says almost everything; an empty
/// pool weighs every word the same. A page scoring 0 is one the search would not show.
///
/// It exists for the two callers that need the judgement without a search: a host that re-reads a list it already has
/// (a stored answer, a result set from another provider), and the measurements in `examples/real_qrels.rs`, where a
/// frozen pool is replayed through the rule as the code now reads it.
///
/// This is the decision `web_search` makes when it fuses its answers, so a caller that holds a list already (a stored
/// answer, another provider's results) can judge it again without asking the web: `examples/real_qrels.rs` replays a
/// frozen pool through it, and a score at or above [`RELEVANT_ENOUGH`](crate::RELEVANT_ENOUGH) is what the search would have shown.
#[must_use]
pub fn relevance_in(query: &str, pool: &[(&str, &str)], title: &str, snippet: &str) -> f32 {
    let analyzed = seshat_web_fetch::shared::query::analyze(query);
    let weights = analyzed.weights(pool.iter().copied());
    analyzed.relevance_weighted(title, snippet, &weights)
}

/// The host `url` lives on, without `www.`; `None` for what is not an address.
#[must_use]
pub fn domain_of(url: &str) -> Option<String> {
    let host = Url::parse(url.trim()).ok()?.host_str()?.to_ascii_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_owned())
}

/// Whether `url`'s host is `domain` or under it.
pub(crate) fn under(url: &str, domain: &str) -> bool {
    let domain = domain
        .trim()
        .trim_start_matches("*.")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| host == domain || host.ends_with(&format!(".{domain}")))
}

/// The arguments of `web_search`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebSearchArgs {
    /// What to search for. Add the year for recent topics.
    pub query: String,
    /// The most results. Default: 8; at most 20.
    pub max_results: Option<usize>,
    /// Only results from these domains.
    pub allowed_domains: Option<Vec<String>>,
    /// No results from these domains.
    pub blocked_domains: Option<Vec<String>>,
    /// Only what was published recently: `day`, `week`, `month` or `year`. For news and prices; the engines that do not
    /// take it are still asked.
    pub freshness: Option<Freshness>,
    /// The language of the results wanted (a tag such as `fr`, `en`, `de`), when the words do not say it: a French
    /// question written in English, or `de` for a German page. Without it, the language the query reads as.
    pub lang: Option<String>,
    /// The country wanted (two letters such as `FR`, `CI`, `US`), which engines use as their region.
    pub region: Option<String>,
    /// What to search: `web` (default, pages of any kind), `news` (recent articles, from the last week unless `freshness`
    /// says otherwise) or `academic` (papers and books, with authors and citation counts).
    pub kind: Option<Vertical>,
}

/// Searches the web with the first provider that answers.
#[derive(Clone)]
pub struct WebSearch {
    http: EgressClient,
    providers: Vec<Arc<dyn SearchProvider>>,
    cache: SearchCache,
    guard: Option<Arc<dyn SearchGuard>>,
}

/// How long the results of a query are reused: a model often asks the same thing twice, and a provider bills each call.
pub const CACHE_FOR: Duration = Duration::from_mins(5);
/// The most queries the cache keeps; the oldest goes first.
const CACHE_ENTRIES: usize = 64;

/// What a search found, as the cache keeps it.
#[derive(Clone)]
struct Found {
    provider: String,
    hits: Vec<SearchHit>,
    /// What the provider took to get them: its engines, what was dropped.
    report: SearchReport,
    failures: Vec<String>,
    /// The provider's note on its results.
    note: Option<String>,
}

/// The query, its limit, its domains, its freshness and its locale: two searches with the same key give the same
/// results.
type CacheKey = (
    String,
    usize,
    Vec<String>,
    Vec<String>,
    Option<u32>,
    Option<String>,
    Option<String>,
    Vertical,
);

/// The results of recent searches. Each [`WebSearch`] has its own unless it is given one with
/// [`WebSearch::with_cache`]: a host that builds the tool for every turn keeps one cache for all of them. Its clock is
/// tokio's, so a test can move it.
#[derive(Clone, Default)]
pub struct SearchCache {
    entries: Arc<Mutex<HashMap<CacheKey, (Instant, Found)>>>,
}

impl std::fmt::Debug for SearchCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchCache").field("entries", &self.len()).finish()
    }
}

impl SearchCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many searches it holds, the expired ones included until the next lookup.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Forgets every search (after a change of providers, for example).
    pub fn clear(&self) {
        self.lock().clear();
    }

    // Never held across an await. A poisoned lock only means another call panicked; the map stays valid.
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<CacheKey, (Instant, Found)>> {
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn get(&self, key: &CacheKey) -> Option<Found> {
        let now = Instant::now();
        let mut entries = self.lock();
        entries.retain(|_, (at, _)| now.duration_since(*at) < CACHE_FOR);
        entries.get(key).map(|(_, found)| found.clone())
    }

    fn put(&self, key: CacheKey, found: Found) {
        let mut entries = self.lock();
        if entries.len() >= CACHE_ENTRIES
            && let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone())
        {
            entries.remove(&oldest);
        }
        entries.insert(key, (Instant::now(), found));
    }
}

/// How a search ended, as a [`SearchGuard`] is told.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchEnd {
    /// A provider answered with results.
    Found {
        /// The provider that answered.
        provider: String,
        /// How many results were shown.
        results: usize,
    },
    /// The results came from the cache; no provider was asked.
    Cached {
        /// The provider that answered the first time.
        provider: String,
        /// How many results were shown.
        results: usize,
    },
    /// The guard refused the search, for this reason; no provider was asked.
    Refused(String),
    /// Providers were asked and none gave results, or the search was cancelled.
    Failed(String),
}

impl SearchEnd {
    /// Whether a provider was asked: what a quota counts.
    #[must_use]
    pub fn asked_a_provider(&self) -> bool {
        matches!(self, Self::Found { .. } | Self::Failed(_))
    }
}

/// One search, as a [`SearchGuard`] records it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SearchOutcome {
    /// The search as it was run: the domains are the guard's when it narrowed them.
    pub query: SearchQuery,
    /// How it ended.
    pub end: SearchEnd,
    /// The time the providers took (zero when none was asked).
    pub duration: Duration,
}

/// What a host checks around each search of the model: a policy of domains, a quota, a log. Every method has a default
/// that lets the search through and keeps nothing.
pub trait SearchGuard: Send + Sync {
    /// Before anything: the search to run, with the domains narrowed to the host's policy, or why it may not run (the
    /// model reads the reason).
    ///
    /// # Errors
    ///
    /// The reason the search is refused.
    fn narrow(&self, query: SearchQuery) -> Result<SearchQuery, String> {
        Ok(query)
    }

    /// Before a provider is asked (not for an answer from the cache): whether one may be, a quota for example.
    ///
    /// # Errors
    ///
    /// The reason no provider may be asked.
    fn before_providers(&self) -> Result<(), String> {
        Ok(())
    }

    /// After the search, however it ended.
    fn record(&self, outcome: &SearchOutcome) {
        let _ = outcome;
    }
}

fn cache_key(query: &SearchQuery) -> CacheKey {
    let norm = |domains: &[String]| {
        let mut domains: Vec<String> = domains
            .iter()
            .map(|domain| domain.trim().to_ascii_lowercase())
            .collect();
        domains.sort();
        domains.dedup();
        domains
    };
    (
        query
            .query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        query.max_results,
        norm(&query.allowed_domains),
        norm(&query.blocked_domains),
        query.freshness.map(Freshness::days),
        query.lang.as_deref().map(str::trim).map(str::to_ascii_lowercase),
        query.region.as_deref().map(str::trim).map(str::to_ascii_uppercase),
        query.vertical,
    )
}

/// The hits a provider gave that can be shown: an address, within the domains, each page once (the provider's order
/// kept: it ranks by meaning, better than counting the query's words), the snippets cut to a readable length.
fn keep(hits: Vec<SearchHit>, query: &SearchQuery) -> Vec<SearchHit> {
    let mut seen = HashSet::new();
    hits.into_iter()
        .filter(|hit| query.allowed_domains.is_empty() || query.allowed_domains.iter().any(|d| under(&hit.url, d)))
        .filter(|hit| !query.blocked_domains.iter().any(|d| under(&hit.url, d)))
        // What is not an address is not a result, and two links to one page are one result.
        .filter(|hit| canonical(&hit.url).is_some_and(|key| seen.insert(key)))
        .map(|hit| SearchHit {
            snippet: clip(&hit.snippet),
            ..hit
        })
        .take(query.max_results)
        .collect()
}

impl std::fmt::Debug for WebSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.providers.iter().map(|provider| provider.name()).collect();
        f.debug_struct("WebSearch")
            .field("providers", &names)
            .field("guard", &self.guard.is_some())
            .finish_non_exhaustive()
    }
}

impl WebSearch {
    /// The tool, trying `providers` in order, its requests checked against `egress`.
    ///
    /// # Errors
    ///
    /// When no HTTP client can be built, or there is no provider.
    pub fn new(egress: Arc<EgressPolicy>, providers: Vec<Arc<dyn SearchProvider>>) -> seshat_core_types::Result<Self> {
        if providers.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "web_search needs at least one provider",
            ));
        }
        Ok(Self {
            http: EgressClient::new(egress, Duration::from_secs(10))?,
            providers,
            cache: SearchCache::default(),
            guard: None,
        })
    }

    /// Uses `cache` instead of a cache of its own, to share it with other tools (a host keeps one for every turn).
    #[must_use]
    pub fn with_cache(mut self, cache: SearchCache) -> Self {
        self.cache = cache;
        self
    }

    /// Checks every search with `guard`: its policy, its quota, its log.
    #[must_use]
    pub fn with_guard(mut self, guard: Arc<dyn SearchGuard>) -> Self {
        self.guard = Some(guard);
        self
    }

    fn record(&self, query: &SearchQuery, end: SearchEnd, duration: Duration) {
        if let Some(guard) = &self.guard {
            guard.record(&SearchOutcome {
                query: query.clone(),
                end,
                duration,
            });
        }
    }

    /// Asks the providers in order; the first with relevant results wins. `Err` when none has any (the reasons
    /// joined). A provider that answers with fewer relevant results than were asked still wins: its report says so,
    /// and the answer shows it, rather than falling through to a provider that would pad the list.
    async fn ask(&self, query: &SearchQuery, ctx: &ToolContext) -> Result<Found, String> {
        let mut failures = Vec::new();
        for provider in &self.providers {
            if !provider.covers(query.vertical) {
                failures.push(format!(
                    "{}: does not search {}",
                    provider.name(),
                    query.vertical.name()
                ));
                continue;
            }
            let answer = tokio::select! {
                () = ctx.cancel.cancelled() => return Err("the search was cancelled".to_owned()),
                answer = provider.search_report(&self.http, query) => answer,
            };
            let (hits, report) = match answer {
                Ok(answer) => (keep(answer.hits, query), answer.report),
                Err(error) => {
                    failures.push(format!("{}: {}", provider.name(), error.message()));
                    continue;
                }
            };
            if hits.is_empty() {
                failures.push(format!("{}: no results", provider.name()));
                continue;
            }
            return Ok(Found {
                provider: provider.name().to_owned(),
                hits,
                report,
                failures,
                note: provider.note(),
            });
        }
        Err(format!(
            "no search results for “{}”: {}",
            query.query,
            failures.join("; ")
        ))
    }
}

impl TypedTool for WebSearch {
    type Args = WebSearchArgs;

    fn name(&self) -> &'static str {
        "web_search"
    }

    fn description(&self) -> &'static str {
        "Search the web for current or outside information: returns titles, addresses, snippets and dates. Start with \
         one precise query; read an important page with web_fetch before relying on it, and list the addresses used \
         as sources in the answer. `kind` narrows it: `news` for recent articles, `academic` for papers and books."
    }

    async fn run(&self, args: WebSearchArgs, ctx: &ToolContext) -> ToolOutput {
        if args.query.trim().is_empty() {
            return ToolOutput::error("`query` is empty");
        }
        let asked = SearchQuery {
            query: args.query.trim().to_owned(),
            max_results: args.max_results.unwrap_or(8).clamp(1, 20),
            allowed_domains: args.allowed_domains.unwrap_or_default(),
            blocked_domains: args.blocked_domains.unwrap_or_default(),
            freshness: args.freshness,
            lang: args.lang.as_deref().and_then(crate::serp::language_tag),
            region: args.region.as_deref().and_then(crate::serp::country_code),
            vertical: args.kind.unwrap_or_default(),
        };
        let query = match &self.guard {
            Some(guard) => match guard.narrow(asked.clone()) {
                Ok(query) => query,
                Err(reason) => {
                    self.record(&asked, SearchEnd::Refused(reason.clone()), Duration::ZERO);
                    return ToolOutput::error(reason);
                }
            },
            None => asked,
        };
        let key = cache_key(&query);
        if let Some(found) = self.cache.get(&key) {
            let end = SearchEnd::Cached {
                provider: found.provider.clone(),
                results: found.hits.len(),
            };
            self.record(&query, end, Duration::ZERO);
            return render(&found, &query.query, true);
        }
        if let Some(guard) = &self.guard
            && let Err(reason) = guard.before_providers()
        {
            self.record(&query, SearchEnd::Refused(reason.clone()), Duration::ZERO);
            return ToolOutput::error(reason);
        }
        let started = Instant::now();
        let found = self.ask(&query, ctx).await;
        let took = started.elapsed();
        match found {
            Ok(found) => {
                let end = SearchEnd::Found {
                    provider: found.provider.clone(),
                    results: found.hits.len(),
                };
                self.record(&query, end, took);
                self.cache.put(key, found.clone());
                render(&found, &query.query, false)
            }
            Err(reason) => {
                self.record(&query, SearchEnd::Failed(reason.clone()), took);
                // What the providers answered is said in it.
                mark(ToolOutput::error(reason))
            }
        }
    }

    fn read_only(&self) -> bool {
        true
    }
}

fn render(found: &Found, query: &str, cached: bool) -> ToolOutput {
    let Found {
        provider,
        hits,
        report,
        failures,
        note,
    } = found;
    let mut text = format!("Results from {provider} for “{query}”:\n");
    for (n, hit) in hits.iter().enumerate() {
        let _ = write!(text, "\n{}. {}\n   {}\n", n + 1, hit.title, hit.url);
        if let Some(date) = &hit.date {
            let _ = writeln!(text, "   {date}");
        }
        if !hit.snippet.is_empty() {
            let _ = writeln!(text, "   {}", hit.snippet);
        }
        // Where the result came from, and how strongly: what lets the model weigh two answers, and say a page was
        // found by one engine rather than by several.
        let mut line = String::new();
        let mut sources = hit.sources.iter().peekable();
        while let Some(source) = sources.next() {
            let _ = write!(line, "{} #{}", source.engine, source.rank);
            if sources.peek().is_some() {
                line.push_str(", ");
            }
        }
        if let Some(score) = hit.score {
            if !line.is_empty() {
                line.push_str("; ");
            }
            let _ = write!(line, "score {:.2}", f64::from(score) / 1000.0);
        }
        if !line.is_empty() {
            let _ = writeln!(text, "   ({line})");
        }
    }
    let engines: Vec<String> = report
        .engines
        .iter()
        .map(|engine| format!("{} {} ({})", engine.engine, engine.outcome.label(), engine.results))
        .collect();
    if !engines.is_empty() {
        let _ = write!(text, "\nEngines: {}.", engines.join(", "));
    }
    if report.dropped > 0 {
        let _ = write!(
            text,
            "\n{} results were dropped: they talked about another subject than the query.",
            report.dropped
        );
    }
    if report.insufficient {
        let _ = write!(
            text,
            "\nOnly {} relevant result{} found: do not read this as everything there is, and say so if it is not \
             enough.",
            hits.len(),
            if hits.len() == 1 { " was" } else { "s were" }
        );
    }
    if !failures.is_empty() {
        let _ = write!(text, "\n(before {provider}: {})", failures.join("; "));
    }
    if !report.notes.is_empty() {
        let _ = write!(text, "\n{}", report.notes.join("; "));
    }
    if let Some(note) = note {
        let _ = write!(text, "\n\n{note}");
    }
    let mut output = ToolOutput::text(text);
    output.structured = Some(json!({
        "provider": provider,
        "query": query,
        "results": hits,
        "report": report,
        "failures": failures,
        "cached": cached
    }));
    mark(output)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_preprint_has_one_address_whoever_names_it() {
        let want = Some("doi.org/10.48550/arxiv.2005.11401".to_owned());
        for url in [
            "https://arxiv.org/abs/2005.11401",
            "https://arxiv.org/abs/2005.11401v4",
            "https://arxiv.org/pdf/2005.11401",
            "https://arxiv.org/pdf/2005.11401v2.pdf",
            "https://doi.org/10.48550/arXiv.2005.11401",
        ] {
            assert_eq!(super::canonical(url), want, "{url}");
        }
        // Not an identifier: left as any other page.
        assert_eq!(
            super::canonical("https://arxiv.org/list/cs.IR/recent"),
            Some("arxiv.org/list/cs.IR/recent".to_owned())
        );
        assert_eq!(
            super::canonical("https://doi.org/10.1038/nature12373"),
            Some("doi.org/10.1038/nature12373".to_owned())
        );
    }

    use super::under;
    use seshat_web_fetch::shared::text::plain;

    #[test]
    fn domains_match_themselves_and_below() {
        assert!(under("https://docs.rust-lang.org/x", "rust-lang.org"));
        assert!(under("https://rust-lang.org/", "*.rust-lang.org"));
        assert!(!under("https://notrust-lang.org/", "rust-lang.org"));
        assert!(!under("not a url", "rust-lang.org"));
        assert_eq!(plain("A <strong>bold</strong> word"), "A bold word");
    }
}
