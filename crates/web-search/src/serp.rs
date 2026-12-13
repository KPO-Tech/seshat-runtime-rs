//! The keyless general engines: their result pages, read over HTTP.
//!
//! Three engines publish their results as HTML a machine can read without a key: `DuckDuckGo` (`html.duckduckgo.com`,
//! its no-JavaScript page), `Bing` and `Mojeek` (an independent index, unlike the first two, which share `Bing`'s).
//! Each is asked with the query, the language and the region; each answer is read into the same [`SearchHit`] shape.
//!
//! What `OpenSERP` (MIT, `karust/openserp`) taught, and what is kept here:
//!
//! - one ordered list of selectors per field, the newest markup first and older ones kept as fallbacks, so an engine
//!   rewriting its page costs coverage rather than the whole engine ([`duckduckgo_selectors`] and its siblings);
//! - the link may be wrapped in the engine's own redirect (`/l/?uddg=…`, `/ck/a?…&u=a1…`, `/url?q=…`); the destination
//!   is what a result is, so it is unwrapped before anything else ([`unwrap`]);
//! - ads are not results: they are recognised by their badge or their click-tracking address and dropped;
//! - a challenge page (captcha, "unusual traffic") is not an empty answer: it is a refusal, and the engine rests;
//! - the rank kept is the engine's own organic rank, ads not counted, so that two engines' orders can be fused.
//!
//! Selectors and structure were read from that project's Go adapters; the parsing itself is written here, with our own
//! fixtures, and no code is copied. See the French working note `openserp-analysis.md` (not versioned; `docs/research/web-infrastructure/README.md`).

use std::fmt::Write as _;
use std::time::Duration;

use crate::search::domain_of;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderValue, USER_AGENT};
use reqwest::{StatusCode, Url};
use seshat_core_egress::{EgressClient, SendError};

use crate::keyless::gunzip;
use crate::search::{HitSource, SearchHit, SearchQuery};
use seshat_web_fetch::shared::query::Language;

/// How long one engine may take. An engine is one of several: a slow one is left out of this answer, not waited on.
pub(crate) const ENGINE_TIME: Duration = Duration::from_secs(6);
/// How long the slow scholarly archives are waited for: Europe PMC took 3 s to 8 s and HAL 0.2 s to 9 s on the same day.
const SLOW_ARCHIVE_TIME: Duration = Duration::from_secs(15);
/// Who asks. It names the tool, as `Wikipedia`'s policy wants, and reads as a browser to the engines that refuse
/// unknown agents.
const AGENT: &str = "Mozilla/5.0 (compatible; Seshat/0.1; +https://github.com/KPO-Tech)";
/// The most bytes of a result page that are read: a SERP is a few hundred kilobytes; more is not a result page.
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;

/// The index a result ultimately comes from. Two engines of one family are not independent agreement: `DuckDuckGo`
/// answers mostly from `Bing`'s index, so a page both return was found once, not twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Family {
    /// `Bing`, and the engines that read its index (`DuckDuckGo`).
    Bing,
    /// `Mojeek`'s own crawler.
    Mojeek,
    /// `Brave`'s own index.
    Brave,
    /// `Wikipedia`.
    Wikipedia,
    /// `Stack Exchange`.
    StackExchange,
    /// `Hacker News`, through `Algolia`.
    HackerNews,
    /// `GDELT`'s index of the news.
    Gdelt,
    /// `Bing`'s news index, read from its RSS feed.
    BingNews,
    /// `OpenAlex`'s catalogue of scholarly work.
    OpenAlex,
    /// `Crossref`'s registry of the works that have a DOI.
    Crossref,
    /// `crates.io` (Rust crates).
    CratesIo,
    /// `npm` (JavaScript packages).
    Npm,
    /// `MDN` (web platform documentation).
    Mdn,
    /// `GitHub` (repositories).
    GitHub,
    /// `Hugging Face` (machine-learning models).
    HuggingFace,
    /// `Open Library` (books).
    OpenLibrary,
    /// `arXiv` (preprints, read from its search page).
    Arxiv,
    /// `Europe PMC` (life sciences: `PubMed`, preprints, open full texts).
    EuropePmc,
    /// `HAL` (the French open archive, many full texts).
    Hal,
    /// `DOAJ` (articles of open-access journals).
    Doaj,
}

impl Family {
    /// Its name, said to the model when it explains where results came from.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Bing => "Bing's index",
            Self::Mojeek => "Mojeek's index",
            Self::Brave => "Brave's index",
            Self::Wikipedia => "Wikipedia",
            Self::StackExchange => "Stack Exchange",
            Self::HackerNews => "Hacker News",
            Self::Gdelt => "GDELT's news index",
            Self::BingNews => "Bing News",
            Self::OpenAlex => "OpenAlex",
            Self::Crossref => "Crossref",
            Self::CratesIo => "crates.io's registry of Rust crates",
            Self::Npm => "npm's registry",
            Self::Mdn => "MDN Web Docs",
            Self::GitHub => "GitHub's repositories",
            Self::HuggingFace => "Hugging Face's model hub",
            Self::OpenLibrary => "Open Library",
            Self::Arxiv => "arXiv's preprints",
            Self::EuropePmc => "Europe PMC",
            Self::Hal => "HAL, the French open archive",
            Self::Doaj => "DOAJ's open-access journals",
        }
    }
}

/// One keyless engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Engine {
    /// `DuckDuckGo`'s no-JavaScript result page.
    DuckDuckGo,
    /// `Bing`'s result page.
    Bing,
    /// `Mojeek`'s result page.
    Mojeek,
    /// `Brave Search`'s result page: an index of its own, whose links go through a page of Brave's.
    Brave,
    /// `Wikipedia`'s search API (definitions, people, places).
    Wikipedia,
    /// `Stack Exchange`'s search API (code).
    StackExchange,
    /// `Hacker News` through `Algolia` (technology news).
    HackerNews,
    /// `GDELT`'s document API (news articles from the world's press).
    Gdelt,
    /// `Bing News`' RSS feed: fast and keyless, the news of the last days.
    BingNews,
    /// `OpenAlex` (papers, books, authors, citations).
    OpenAlex,
    /// `Crossref` (every work with a DOI).
    Crossref,
    /// `crates.io` (Rust crates).
    CratesIo,
    /// `npm` (JavaScript packages).
    Npm,
    /// `MDN` (web platform documentation).
    Mdn,
    /// `GitHub` (repositories).
    GitHub,
    /// `Hugging Face` (machine-learning models).
    HuggingFace,
    /// `Open Library` (books).
    OpenLibrary,
    /// `arXiv` (preprints, read from its search page).
    Arxiv,
    /// `Europe PMC` (life sciences: `PubMed`, preprints, open full texts).
    EuropePmc,
    /// `HAL` (the French open archive, many full texts).
    Hal,
    /// `DOAJ` (articles of open-access journals).
    Doaj,
}

impl Engine {
    /// Every engine, the general ones first: an answer that has them does not need the vertical ones as much.
    pub(crate) const ALL: [Self; 21] = [
        Self::DuckDuckGo,
        Self::Bing,
        Self::Mojeek,
        Self::Brave,
        Self::Wikipedia,
        Self::StackExchange,
        Self::HackerNews,
        Self::Gdelt,
        Self::BingNews,
        Self::OpenAlex,
        Self::Crossref,
        Self::CratesIo,
        Self::Npm,
        Self::Mdn,
        Self::GitHub,
        Self::HuggingFace,
        Self::OpenLibrary,
        Self::Arxiv,
        Self::EuropePmc,
        Self::Hal,
        Self::Doaj,
    ];

    /// The general engines, whose result pages are read here.
    pub(crate) const GENERAL: [Self; 4] = [Self::DuckDuckGo, Self::Bing, Self::Mojeek, Self::Brave];

    /// Its identifier, in the results' provenance and the report.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "duckduckgo",
            Self::Bing => "bing",
            Self::Mojeek => "mojeek",
            Self::Brave => "brave",
            Self::Wikipedia => "wikipedia",
            Self::StackExchange => "stackexchange",
            Self::HackerNews => "hackernews",
            Self::Gdelt => "gdelt",
            Self::BingNews => "bingnews",
            Self::OpenAlex => "openalex",
            Self::Crossref => "crossref",
            Self::CratesIo => "cratesio",
            Self::Npm => "npm",
            Self::Mdn => "mdn",
            Self::GitHub => "github",
            Self::HuggingFace => "huggingface",
            Self::OpenLibrary => "openlibrary",
            Self::Arxiv => "arxiv",
            Self::EuropePmc => "europepmc",
            Self::Hal => "hal",
            Self::Doaj => "doaj",
        }
    }

    /// How it is shown to the model.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Bing => "Bing",
            Self::Mojeek => "Mojeek",
            Self::Brave => "Brave",
            Self::Wikipedia => "Wikipedia",
            Self::StackExchange => "Stack Overflow",
            Self::HackerNews => "Hacker News",
            Self::Gdelt => "GDELT",
            Self::BingNews => "Bing News",
            Self::OpenAlex => "OpenAlex",
            Self::Crossref => "Crossref",
            Self::CratesIo => "crates.io",
            Self::Npm => "npm",
            Self::Mdn => "MDN",
            Self::GitHub => "GitHub",
            Self::HuggingFace => "Hugging Face",
            Self::OpenLibrary => "Open Library",
            Self::Arxiv => "arXiv",
            Self::EuropePmc => "Europe PMC",
            Self::Hal => "HAL",
            Self::Doaj => "DOAJ",
        }
    }

    /// The index it answers from.
    pub(crate) fn family(self) -> Family {
        match self {
            Self::DuckDuckGo | Self::Bing => Family::Bing,
            Self::Mojeek => Family::Mojeek,
            Self::Brave => Family::Brave,
            Self::Wikipedia => Family::Wikipedia,
            Self::StackExchange => Family::StackExchange,
            Self::HackerNews => Family::HackerNews,
            Self::Gdelt => Family::Gdelt,
            Self::BingNews => Family::BingNews,
            Self::OpenAlex => Family::OpenAlex,
            Self::Crossref => Family::Crossref,
            Self::CratesIo => Family::CratesIo,
            Self::Npm => Family::Npm,
            Self::Mdn => Family::Mdn,
            Self::GitHub => Family::GitHub,
            Self::HuggingFace => Family::HuggingFace,
            Self::OpenLibrary => Family::OpenLibrary,
            Self::Arxiv => Family::Arxiv,
            Self::EuropePmc => Family::EuropePmc,
            Self::Hal => Family::Hal,
            Self::Doaj => Family::Doaj,
        }
    }

    /// Whether its result pages are read from HTML here (the others answer JSON from an official API, or RSS).
    pub(crate) fn reads_html(self) -> bool {
        Self::GENERAL.contains(&self)
    }

    /// The words of a question that make this specialist worth asking: `None` for a source asked whatever the words
    /// (the general engines and the encyclopaedia), a list for one that answers one kind of question only. Asking a
    /// package registry about a recipe is how its results would come back as noise.
    pub(crate) fn cues(self) -> Option<&'static [&'static str]> {
        match self {
            Self::CratesIo => Some(&["rust", "cargo", "crate", "crates"]),
            Self::Npm => Some(&[
                "npm",
                "node",
                "nodejs",
                "javascript",
                "typescript",
                "react",
                "vue",
                "svelte",
                "angular",
                "nextjs",
                "yarn",
                "pnpm",
                "deno",
                "bun",
                "package",
                "packages",
            ]),
            Self::Mdn => Some(&[
                "javascript",
                "css",
                "html",
                "dom",
                "mdn",
                "svg",
                "webassembly",
                "wasm",
                "http",
                "cors",
                "typescript",
                "browser",
                "selector",
            ]),
            Self::GitHub => Some(&[
                "github",
                "repo",
                "repos",
                "repository",
                "repositories",
                "library",
                "libraries",
                "framework",
                "boilerplate",
                "template",
                "awesome",
                "opensource",
            ]),
            Self::HuggingFace => Some(&[
                "model",
                "models",
                "dataset",
                "datasets",
                "huggingface",
                "embedding",
                "embeddings",
                "llm",
                "transformer",
                "transformers",
                "diffusion",
                "checkpoint",
                "gguf",
                "lora",
                "quantized",
            ]),
            Self::OpenLibrary => Some(&[
                "book", "books", "livre", "livres", "isbn", "novel", "novels", "roman", "romans", "author", "authors",
                "auteur", "auteurs",
            ]),
            _ => None,
        }
    }

    /// The engine named `name` (its [`Engine::name`]).
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|engine| engine.name() == name)
    }

    /// Whether it is a specialist, asked only when the words name its subject: its own search selected what it
    /// returned, on the words of the question that are not the subject's name.
    pub(crate) fn specialist(self) -> bool {
        self.cues().is_some()
    }

    /// `text` as this source is asked: the words that name its subject (`rust`, `npm`, `book`) taken out, since a
    /// registry matches the words literally and its own subject is already understood. The whole text when nothing
    /// else is left.
    pub(crate) fn distill(self, text: &str) -> String {
        let Some(cues) = self.cues() else {
            return text.to_owned();
        };
        // A registry matches every word it is given: crates.io found `reqwest` for "http client reqwest" and
        // `llm-http` for "http client reqwest timeout" (measured 2026-12-02), so it gets the first three words.
        let most = if self == Self::CratesIo { 3 } else { usize::MAX };
        let kept: Vec<&str> = text
            .split_whitespace()
            .filter(|word| !cues.contains(&word.to_lowercase().as_str()))
            .take(most)
            .collect();
        if kept.is_empty() {
            text.to_owned()
        } else {
            kept.join(" ")
        }
    }

    /// How long it is waited for before it counts as slow.
    pub(crate) fn patience(self) -> Duration {
        match self {
            Self::EuropePmc | Self::Hal | Self::OpenLibrary => SLOW_ARCHIVE_TIME,
            _ => ENGINE_TIME,
        }
    }

    /// Whether it answers an RSS feed.
    pub(crate) fn reads_rss(self) -> bool {
        self == Self::BingNews
    }
}

/// Why an engine gave nothing, or not what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// It answered a challenge page or refused the address: it rests.
    Blocked(String),
    /// It answered a quota (`429`, or `Stack Exchange`'s spent quota in its body): it rests longer.
    Refused(String),
    /// It did not answer in time: it rests a while.
    Slow,
    /// It failed this once.
    Failed(String),
}

impl Refusal {
    /// What the model is told.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Blocked(why) | Self::Refused(why) | Self::Failed(why) => why.clone(),
            Self::Slow => "no answer in time".to_owned(),
        }
    }
}

/// The language and the country a search is asked in: what the caller asked for, else what the query's words suggest.
/// Its tag is never empty, and there is no default: a request that forgets the locale does not compile (measured
/// 2026-12-01, `ask_json` built one out of thin air and the three API engines were told `en` whatever the question).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Locale {
    /// The language tag (`fr`, `en`, `de`, `pt-br`).
    pub(crate) tag: String,
    /// The country (`FR`, `US`, `CI`) when one is known: the engines take it as their region.
    pub(crate) region: Option<String>,
}

impl Locale {
    /// What `query` asks for, else what `language` says the query reads as.
    pub(crate) fn of(language: Language, query: &SearchQuery) -> Self {
        let tag = query
            .lang
            .as_deref()
            .and_then(language_tag)
            .unwrap_or_else(|| language.tag().to_owned());
        let region = query
            .region
            .as_deref()
            .and_then(country_code)
            .or_else(|| default_region(&tag).map(str::to_owned));
        Self { tag, region }
    }

    /// `DuckDuckGo`'s `kl`: its country followed by its language (`fr-fr`), or the language alone.
    fn duckduckgo(&self) -> String {
        match &self.region {
            Some(region) => format!("{}-{}", region.to_ascii_lowercase(), self.tag),
            None => self.tag.clone(),
        }
    }

    /// The `Accept-Language` header: the language and its country, then English.
    fn accept_language(&self) -> String {
        let tag = &self.tag;
        match &self.region {
            Some(region) => format!("{tag},{tag}-{region};q=0.9,en;q=0.5"),
            None => format!("{tag},en;q=0.5"),
        }
    }
}

/// The country a language is usually asked in, when the query names none.
fn default_region(tag: &str) -> Option<&'static str> {
    match tag {
        "fr" => Some("FR"),
        "en" => Some("US"),
        _ => None,
    }
}

/// The name GDELT gives a language in `sourcelang:`, for the ones it indexes widely.
fn gdelt_language(tag: &str) -> Option<&'static str> {
    match tag.split('-').next().unwrap_or_default() {
        "en" => Some("english"),
        "fr" => Some("french"),
        "es" => Some("spanish"),
        "de" => Some("german"),
        "pt" => Some("portuguese"),
        "it" => Some("italian"),
        "ar" => Some("arabic"),
        _ => None,
    }
}

/// `given` as a language tag an engine takes (`fr`, `pt-br`), when it reads as one.
pub(crate) fn language_tag(given: &str) -> Option<String> {
    let tag = given.trim().to_ascii_lowercase();
    let ok = (2..=9).contains(&tag.len())
        && tag
            .chars()
            .all(|character| character.is_ascii_alphabetic() || character == '-');
    ok.then_some(tag)
}

/// `given` as a country code an engine takes (`FR`), when it reads as one.
pub(crate) fn country_code(given: &str) -> Option<String> {
    let code = given.trim().to_ascii_uppercase();
    (code.len() == 2 && code.chars().all(|character| character.is_ascii_alphabetic())).then_some(code)
}

/// Where each engine is asked (the official addresses; a test server in tests).
#[derive(Clone, Debug)]
pub(crate) struct Endpoints {
    pub(crate) duckduckgo: String,
    pub(crate) bing: String,
    pub(crate) mojeek: String,
    pub(crate) brave: String,
    /// With `{lang}` for the wiki's language.
    pub(crate) wikipedia: String,
    /// `Stack Exchange`'s API root: `/search/advanced` and `/similar` below it.
    pub(crate) stackexchange: String,
    pub(crate) hackernews: String,
    /// `GDELT`'s document API.
    pub(crate) gdelt: String,
    /// `Bing News`' RSS feed.
    pub(crate) bingnews: String,
    /// `OpenAlex`'s works.
    pub(crate) openalex: String,
    /// `Crossref`'s works.
    pub(crate) crossref: String,
    /// `crates.io`'s crates.
    pub(crate) cratesio: String,
    /// `npm`'s search.
    pub(crate) npm: String,
    /// `MDN`'s search.
    pub(crate) mdn: String,
    /// `GitHub`'s repository search.
    pub(crate) github: String,
    /// `Hugging Face`'s models.
    pub(crate) huggingface: String,
    /// `Open Library`'s search.
    pub(crate) openlibrary: String,
    /// `arXiv`'s search page.
    pub(crate) arxiv: String,
    /// `Europe PMC`'s search.
    pub(crate) europepmc: String,
    /// `HAL`'s search.
    pub(crate) hal: String,
    /// `DOAJ`'s article search (the query is a path segment).
    pub(crate) doaj: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            duckduckgo: "https://html.duckduckgo.com/html/".to_owned(),
            bing: "https://www.bing.com/search".to_owned(),
            mojeek: "https://www.mojeek.com/search".to_owned(),
            brave: "https://search.brave.com/search".to_owned(),
            wikipedia: "https://{lang}.wikipedia.org/w/api.php".to_owned(),
            stackexchange: "https://api.stackexchange.com/2.3".to_owned(),
            hackernews: "https://hn.algolia.com/api/v1/search".to_owned(),
            gdelt: "https://api.gdeltproject.org/api/v2/doc/doc".to_owned(),
            bingnews: "https://www.bing.com/news/search".to_owned(),
            openalex: "https://api.openalex.org/works".to_owned(),
            crossref: "https://api.crossref.org/works".to_owned(),
            cratesio: "https://crates.io/api/v1/crates".to_owned(),
            npm: "https://registry.npmjs.org/-/v1/search".to_owned(),
            mdn: "https://developer.mozilla.org/api/v1/search".to_owned(),
            github: "https://api.github.com/search/repositories".to_owned(),
            huggingface: "https://huggingface.co/api/models".to_owned(),
            openlibrary: "https://openlibrary.org/search.json".to_owned(),
            arxiv: "https://arxiv.org/search/".to_owned(),
            europepmc: "https://www.ebi.ac.uk/europepmc/webservices/rest/search".to_owned(),
            hal: "https://api.archives-ouvertes.fr/search/".to_owned(),
            doaj: "https://doaj.org/api/search/articles".to_owned(),
        }
    }
}

impl Endpoints {
    /// Every engine under `base`, for a test server: `/ddg-html`, `/bing`, `/mojeek`, `/wiki/{lang}`, `/se`,
    /// `/hn`.
    pub(crate) fn under(base: &str) -> Self {
        Self {
            duckduckgo: format!("{base}/ddg-html"),
            bing: format!("{base}/bing"),
            mojeek: format!("{base}/mojeek"),
            brave: format!("{base}/brave"),
            wikipedia: format!("{base}/wiki/{{lang}}"),
            stackexchange: format!("{base}/se"),
            hackernews: format!("{base}/hn"),
            gdelt: format!("{base}/gdelt"),
            bingnews: format!("{base}/bingnews"),
            openalex: format!("{base}/openalex"),
            crossref: format!("{base}/crossref"),
            cratesio: format!("{base}/cratesio"),
            npm: format!("{base}/npm"),
            mdn: format!("{base}/mdn"),
            github: format!("{base}/github"),
            huggingface: format!("{base}/huggingface"),
            openlibrary: format!("{base}/openlibrary"),
            arxiv: format!("{base}/arxiv"),
            europepmc: format!("{base}/europepmc"),
            hal: format!("{base}/hal"),
            doaj: format!("{base}/doaj"),
        }
    }

    /// The address `engine` is asked at for `query`.
    // One arm per source: each is a few lines building that source's own address.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn url(&self, engine: Engine, query: &SearchQuery, locale: &Locale) -> Option<Url> {
        let q = query.query.as_str();
        let count = query.max_results.clamp(1, 20).to_string();
        let url = match engine {
            Engine::DuckDuckGo => {
                let region = locale.duckduckgo();
                let mut params: Vec<(&str, &str)> = vec![
                    ("q", q),
                    ("kl", region.as_str()),
                    // The no-JavaScript page: no scripts, no browser.
                    ("kp", "-1"),
                ];
                if let Some(freshness) = query.freshness {
                    params.push(("df", freshness.duckduckgo()));
                }
                Url::parse_with_params(&self.duckduckgo, params)
            }
            Engine::Bing => {
                let mut params: Vec<(&str, String)> = vec![
                    ("q", q.to_owned()),
                    ("setlang", locale.tag.clone()),
                    ("count", count.clone()),
                ];
                if let Some(region) = &locale.region {
                    params.push(("cc", region.clone()));
                }
                // `filters=ex1:"ez2"` is Bing's own freshness filter (it stops at the month).
                if let Some(filter) = query.freshness.and_then(crate::search::Freshness::bing) {
                    params.push(("filters", format!("ex1:\"{filter}\"")));
                }
                Url::parse_with_params(&self.bing, params)
            }
            Engine::Mojeek => Url::parse_with_params(&self.mojeek, [("q", q), ("lb", locale.tag.as_str())]),
            Engine::Brave => {
                let mut params: Vec<(&str, &str)> = vec![("q", q), ("source", "web")];
                // Brave's own freshness filter: past day, week, month, year.
                if let Some(freshness) = query.freshness {
                    params.push((
                        "tf",
                        match freshness {
                            crate::search::Freshness::Day => "pd",
                            crate::search::Freshness::Week => "pw",
                            crate::search::Freshness::Month => "pm",
                            crate::search::Freshness::Year => "py",
                        },
                    ));
                }
                Url::parse_with_params(&self.brave, params)
            }
            Engine::Wikipedia => Url::parse_with_params(
                &self.wikipedia.replace("{lang}", &locale.tag),
                [
                    ("action", "query"),
                    ("list", "search"),
                    ("srsearch", q),
                    ("format", "json"),
                    ("srlimit", count.as_str()),
                ],
            ),
            Engine::StackExchange => Url::parse_with_params(
                &format!("{}/search/advanced", self.stackexchange),
                [
                    ("order", "desc"),
                    ("sort", "relevance"),
                    ("q", q),
                    ("site", "stackoverflow"),
                    ("pagesize", count.as_str()),
                ],
            ),
            Engine::HackerNews => {
                // News is asked newest first; the rest by relevance.
                let base = match self.hackernews.strip_suffix("/search") {
                    Some(root) if query.vertical == crate::search::Vertical::News => format!("{root}/search_by_date"),
                    _ => self.hackernews.clone(),
                };
                Url::parse_with_params(
                    &base,
                    [("query", q), ("tags", "story"), ("hitsPerPage", count.as_str())],
                )
            }
            Engine::Gdelt => {
                // GDELT's window runs from an hour to three months: a year is the three months it keeps.
                let span = match query.freshness {
                    Some(crate::search::Freshness::Day) => "1d",
                    Some(crate::search::Freshness::Month) => "1m",
                    Some(crate::search::Freshness::Year) => "3m",
                    _ => "1w",
                };
                let asked = match gdelt_language(&locale.tag) {
                    Some(language) => format!("{q} sourcelang:{language}"),
                    None => q.to_owned(),
                };
                Url::parse_with_params(
                    &self.gdelt,
                    [
                        ("query", asked.as_str()),
                        ("mode", "artlist"),
                        ("format", "json"),
                        ("sort", "hybridrel"),
                        ("timespan", span),
                        ("maxrecords", count.as_str()),
                    ],
                )
            }
            Engine::BingNews => {
                let market = match &locale.region {
                    Some(region) => format!("{}-{region}", locale.tag),
                    None => locale.tag.clone(),
                };
                let mut params: Vec<(&str, String)> = vec![
                    ("q", q.to_owned()),
                    ("format", "rss".to_owned()),
                    ("setmkt", market),
                    ("count", count.clone()),
                ];
                // Its own filter of the last day (`interval` 7) or week (8); nothing for the rest.
                match query.freshness {
                    Some(crate::search::Freshness::Day) => params.push(("qft", "interval=\"7\"".to_owned())),
                    Some(crate::search::Freshness::Week) => params.push(("qft", "interval=\"8\"".to_owned())),
                    _ => {}
                }
                Url::parse_with_params(&self.bingnews, params)
            }
            Engine::OpenAlex => {
                let mut params: Vec<(&str, String)> = vec![
                    ("search", q.to_owned()),
                    ("per-page", count.clone()),
                    (
                        "select",
                        "id,doi,title,publication_date,cited_by_count,primary_location,authorships,abstract_inverted_index,open_access,best_oa_location"
                            .to_owned(),
                    ),
                ];
                if let Some(freshness) = query.freshness {
                    let since =
                        seshat_web_fetch::shared::text::unix_now().saturating_sub(u64::from(freshness.days()) * 86_400);
                    let date: String = seshat_web_fetch::shared::text::rfc3339(since)
                        .chars()
                        .take(10)
                        .collect();
                    params.push(("filter", format!("from_publication_date:{date}")));
                }
                Url::parse_with_params(&self.openalex, params)
            }
            Engine::Crossref => Url::parse_with_params(
                &self.crossref,
                [
                    ("query", q),
                    ("rows", count.as_str()),
                    (
                        "select",
                        "DOI,title,URL,issued,container-title,author,abstract,is-referenced-by-count",
                    ),
                ],
            ),
            Engine::CratesIo => Url::parse_with_params(
                &self.cratesio,
                // By downloads: the crates people mean when they name a subject, not the ones that repeat its words.
                [("q", q), ("per_page", count.as_str()), ("sort", "downloads")],
            ),
            Engine::Npm => Url::parse_with_params(&self.npm, [("text", q), ("size", count.as_str())]),
            Engine::Mdn => {
                let locale = if locale.tag == "en" {
                    "en-US"
                } else {
                    locale.tag.as_str()
                };
                Url::parse_with_params(&self.mdn, [("q", q), ("locale", locale)])
            }
            // Popular first: a search by best match answers a name with the repositories nobody has starred.
            Engine::GitHub => Url::parse_with_params(
                &self.github,
                [
                    ("q", format!("{q} stars:>50").as_str()),
                    ("sort", "stars"),
                    ("order", "desc"),
                    ("per_page", count.as_str()),
                ],
            ),
            Engine::HuggingFace => Url::parse_with_params(
                &self.huggingface,
                [
                    ("search", q),
                    ("limit", count.as_str()),
                    ("sort", "downloads"),
                    ("direction", "-1"),
                ],
            ),
            Engine::OpenLibrary => Url::parse_with_params(&self.openlibrary, [("q", q), ("limit", count.as_str())]),
            // Its page sorts the newest first unless told `order=` (relevance): measured 2026-12-02, "retrieval augmented
            // generation" gave the papers of the last two days. Newest first stays for a question about the last days.
            Engine::Arxiv => Url::parse_with_params(
                &self.arxiv,
                [
                    ("query", q),
                    ("searchtype", "all"),
                    ("source", "header"),
                    (
                        "order",
                        if query.freshness.is_some() {
                            "-announced_date_first"
                        } else {
                            ""
                        },
                    ),
                ],
            ),
            Engine::EuropePmc => {
                let mut asked = q.to_owned();
                if let Some(freshness) = query.freshness {
                    let since =
                        seshat_web_fetch::shared::text::unix_now().saturating_sub(u64::from(freshness.days()) * 86_400);
                    let date: String = seshat_web_fetch::shared::text::rfc3339(since)
                        .chars()
                        .take(10)
                        .collect();
                    asked = format!("({q}) AND (FIRST_PDATE:[{date} TO 3000-01-01])");
                }
                Url::parse_with_params(
                    &self.europepmc,
                    [
                        ("query", asked.as_str()),
                        ("format", "json"),
                        ("pageSize", count.as_str()),
                        ("resultType", "core"),
                    ],
                )
            }
            Engine::Hal => Url::parse_with_params(
                &self.hal,
                [
                    ("q", q),
                    ("wt", "json"),
                    ("rows", count.as_str()),
                    (
                        "fl",
                        "title_s,uri_s,authFullName_s,abstract_s,producedDate_s,fileMain_s,docType_s,journalTitle_s",
                    ),
                ],
            ),
            Engine::Doaj => Url::parse(&self.doaj).map(|mut url| {
                if let Ok(mut segments) = url.path_segments_mut() {
                    segments.push(q);
                }
                url.query_pairs_mut().append_pair("pageSize", &count);
                url
            }),
        };
        url.ok()
    }

    /// `Stack Exchange`'s questions whose titles are like `query`: its search wants every word, so a long precise query
    /// ("reqwest Rust per-request timeout documentation") finds none there and some here.
    pub(crate) fn similar(&self, query: &SearchQuery) -> Option<Url> {
        let count = query.max_results.clamp(1, 20).to_string();
        Url::parse_with_params(
            &format!("{}/similar", self.stackexchange),
            [
                ("order", "desc"),
                ("sort", "relevance"),
                ("title", query.query.as_str()),
                ("site", "stackoverflow"),
                ("pagesize", count.as_str()),
            ],
        )
        .ok()
    }
}

/// Asks `engine` for its result page and reads it. `Err` when it refused, was slow or failed.
pub(crate) async fn ask_html(
    http: &EgressClient,
    endpoints: &Endpoints,
    engine: Engine,
    query: &SearchQuery,
    locale: &Locale,
) -> Result<Vec<SearchHit>, Refusal> {
    let Some(url) = endpoints.url(engine, query, locale) else {
        return Err(Refusal::Failed("its address is not valid".to_owned()));
    };
    let body = get(http, &url, "text/html,application/xhtml+xml", locale, engine.patience()).await?;
    let html = String::from_utf8_lossy(&body).into_owned();
    if challenged(&html) {
        return Err(Refusal::Blocked(format!(
            "{} answered a challenge page (captcha or rate limit)",
            engine.label()
        )));
    }
    Ok(parse(engine, &html, &url))
}

/// Asks `engine` for its RSS feed and reads the items into hits. `Err` when it refused, was slow or failed.
pub(crate) async fn ask_rss(
    http: &EgressClient,
    endpoints: &Endpoints,
    engine: Engine,
    query: &SearchQuery,
    locale: &Locale,
) -> Result<Vec<SearchHit>, Refusal> {
    let Some(url) = endpoints.url(engine, query, locale) else {
        return Err(Refusal::Failed("its address is not valid".to_owned()));
    };
    let body = get(http, &url, "application/rss+xml,text/xml", locale, engine.patience()).await?;
    let feed = String::from_utf8_lossy(&body).into_owned();
    if !feed.contains("<rss") {
        return Err(Refusal::Failed(format!("{} did not answer a feed", engine.label())));
    }
    Ok(read_rss(engine, &feed))
}

/// The text of the first `<tag>` of `xml`, CDATA and entities removed.
fn rss_tag(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let Some(start) = xml.find(&open).map(|at| at + open.len()) else {
        return String::new();
    };
    let Some(end) = xml[start..].find(&format!("</{tag}>")) else {
        return String::new();
    };
    let inner = xml[start..start + end].trim();
    let inner = inner
        .strip_prefix("<![CDATA[")
        .and_then(|rest| rest.strip_suffix("]]>"))
        .unwrap_or(inner);
    seshat_web_fetch::shared::text::plain(inner)
}

/// `Mon, 23 Nov 2026 00:25:12 GMT` as `2026-11-23`.
fn rss_date(stamp: &str) -> Option<String> {
    let parts: Vec<&str> = stamp.split_whitespace().collect();
    let [_, day, month, year, ..] = parts.as_slice() else {
        return None;
    };
    let number = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|name| month.eq_ignore_ascii_case(name))?
        + 1;
    let (day, year): (u32, u32) = (day.parse().ok()?, year.parse().ok()?);
    Some(format!("{year:04}-{number:02}-{day:02}"))
}

/// The page a Bing News link redirects to: its `url` parameter (the link itself when it has none).
fn rss_target(link: &str) -> String {
    Url::parse(link)
        .ok()
        .and_then(|parsed| {
            parsed
                .query_pairs()
                .find(|(name, _)| name == "url")
                .map(|(_, value)| value.into_owned())
        })
        .filter(|target| target.starts_with("http"))
        .unwrap_or_else(|| link.to_owned())
}

/// The hits of an RSS feed, in its order, each with `engine`'s provenance.
pub(crate) fn read_rss(engine: Engine, feed: &str) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    for (rank, item) in feed.split("<item>").skip(1).enumerate() {
        let title = rss_tag(item, "title");
        let url = rss_target(&rss_tag(item, "link"));
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let source = rss_tag(item, "News:Source");
        let about = rss_tag(item, "description");
        let about = if source.is_empty() {
            about
        } else {
            format!("News from {source}. {about}")
        };
        let mut hit = SearchHit::new(title, url, about);
        hit.date = rss_date(&rss_tag(item, "pubDate"));
        #[allow(clippy::cast_possible_truncation)] // a rank below 100
        let rank = (rank + 1) as u32;
        hit.sources = vec![crate::search::HitSource {
            engine: engine.name().to_owned(),
            rank,
        }];
        hit.domain = crate::search::domain_of(&hit.url);
        hit.canonical = crate::search::canonical(&hit.url);
        hits.push(hit);
    }
    hits
}

/// Asks Brave for its result page, then follows each link out of Brave's own check page to the address it names.
///
/// Brave's results link to `/go/v1/<token>` (an encrypted token, no address): that page says "The link you followed is
/// sending you to <address>" and holds the address in its "Continue" link (read 2026-12-02). One request per result,
/// at once, for the first `limit` only; a link that does not resolve is left out rather than guessed from the
/// breadcrumb under the title (it is cut short when long).
pub(crate) async fn ask_brave(
    http: &EgressClient,
    endpoints: &Endpoints,
    query: &SearchQuery,
    locale: &Locale,
) -> Result<Vec<SearchHit>, Refusal> {
    let engine = Engine::Brave;
    let Some(url) = endpoints.url(engine, query, locale) else {
        return Err(Refusal::Failed("its address is not valid".to_owned()));
    };
    let body = get(http, &url, "text/html,application/xhtml+xml", locale, engine.patience()).await?;
    let html = String::from_utf8_lossy(&body).into_owned();
    if challenged(&html) {
        return Err(Refusal::Blocked(
            "Brave answered a challenge page (captcha or rate limit)".to_owned(),
        ));
    }
    let mut cards = read_brave(&html);
    cards.truncate(query.max_results.clamp(1, 8));
    let resolved = futures_util::future::join_all(cards.iter().map(|(_, go, _)| async {
        let target = url.join(go).ok()?;
        let page = get(
            http,
            &target,
            "text/html,application/xhtml+xml",
            locale,
            engine.patience(),
        )
        .await
        .ok()?;
        brave_target(&String::from_utf8_lossy(&page))
    }))
    .await;
    let mut hits = Vec::new();
    for (rank, ((title, _, snippet), target)) in cards.into_iter().zip(resolved).enumerate() {
        let Some(target) = target else { continue };
        let mut hit = SearchHit::new(title, target.clone(), snippet);
        hit.domain = domain_of(&target);
        hit.canonical = crate::search::canonical(&target);
        #[allow(clippy::cast_possible_truncation)] // a rank below 100
        let rank = (rank + 1) as u32;
        hit.sources = vec![HitSource {
            engine: engine.name().to_owned(),
            rank,
        }];
        hits.push(hit);
    }
    Ok(hits)
}

/// The page without its comments: Brave's markup is full of `<!--[-1--><!--]-->` marks, which the parser takes badly.
fn without_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The web results of a Brave page, in order: title, the `/go/v1/...` link, snippet.
pub(crate) fn read_brave(html: &str) -> Vec<(String, String, String)> {
    let html = without_comments(html);
    let Ok(dom) = tl::parse(&html, tl::ParserOptions::default()) else {
        return Vec::new();
    };
    let parser = dom.parser();
    let Some(cards) = dom.query_selector("div.snippet") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for card in cards.filter_map(|handle| handle.get(parser)) {
        let Some(tag) = card.as_tag() else { continue };
        let is_web = tag
            .attributes()
            .get("data-type")
            .flatten()
            .is_some_and(|kind| kind.as_utf8_str() == "web");
        if !is_web {
            continue;
        }
        let (mut title, mut link, mut snippet) = (String::new(), String::new(), String::new());
        walk_depth(tag, parser, &mut |node, entering| {
            let Some(inner) = node.as_tag() else { return };
            if !entering {
                return;
            }
            match tag_name(inner).as_str() {
                "a" if link.is_empty() => {
                    let href = inner
                        .attributes()
                        .get("href")
                        .flatten()
                        .map(|href| href.as_utf8_str().into_owned())
                        .unwrap_or_default();
                    if href.starts_with("/go/v1/") {
                        link = href;
                    }
                }
                "div" if inner.attributes().is_class_member("title") && title.is_empty() => {
                    title = seshat_web_fetch::shared::text::decode_entities(&collapse(&node.inner_text(parser)));
                }
                "div" if inner.attributes().is_class_member("content") && snippet.is_empty() => {
                    snippet = seshat_web_fetch::shared::text::decode_entities(&collapse(&node.inner_text(parser)));
                }
                _ => {}
            }
        });
        if !title.is_empty() && !link.is_empty() {
            out.push((title, link, snippet));
        }
    }
    out
}

/// The address Brave's check page says it is sending the reader to: the "Continue to this site" link.
pub(crate) fn brave_target(html: &str) -> Option<String> {
    let html = without_comments(html);
    let dom = tl::parse(&html, tl::ParserOptions::default()).ok()?;
    let parser = dom.parser();
    let anchors = dom.query_selector("a")?;
    for node in anchors.filter_map(|handle| handle.get(parser)) {
        let tag = node.as_tag()?;
        if !collapse(&node.inner_text(parser)).to_lowercase().contains("continue") {
            continue;
        }
        let href = seshat_web_fetch::shared::text::plain(&tag.attributes().get("href").flatten()?.as_utf8_str());
        let parsed = Url::parse(&href).ok()?;
        let host = parsed.host_str()?.to_ascii_lowercase();
        if matches!(parsed.scheme(), "http" | "https") && !host.ends_with("brave.com") {
            return Some(href);
        }
    }
    None
}

/// Asks arXiv for its search page and reads the preprints (its API answers `403` from some addresses; the page does not).
pub(crate) async fn ask_arxiv(
    http: &EgressClient,
    endpoints: &Endpoints,
    query: &SearchQuery,
    locale: &Locale,
) -> Result<Vec<SearchHit>, Refusal> {
    let engine = Engine::Arxiv;
    let Some(url) = endpoints.url(engine, query, locale) else {
        return Err(Refusal::Failed("its address is not valid".to_owned()));
    };
    let body = get(http, &url, "text/html,application/xhtml+xml", locale, engine.patience()).await?;
    let html = String::from_utf8_lossy(&body).into_owned();
    if challenged(&html) {
        return Err(Refusal::Blocked("arXiv answered a challenge page".to_owned()));
    }
    let mut hits = read_arxiv(&html);
    hits.truncate(query.max_results.clamp(1, 20));
    Ok(hits)
}

/// `Submitted 12 May, 2020; originally announced May 2020` as `2020-05-12`.
fn arxiv_date(text: &str) -> Option<String> {
    let after = text.split("Submitted").nth(1)?.trim_start();
    let mut words = after
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|word| !word.is_empty());
    let day: u32 = words.next()?.parse().ok()?;
    let month = words.next()?;
    let year: u32 = words.next()?.parse().ok()?;
    let number = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|name| month.get(..3).is_some_and(|short| short.eq_ignore_ascii_case(name)))?
        + 1;
    Some(format!("{year:04}-{number:02}-{day:02}"))
}

/// The preprints of an arXiv search page: title, authors, abstract, submission date, and the PDF's address.
pub(crate) fn read_arxiv(html: &str) -> Vec<SearchHit> {
    let Ok(dom) = tl::parse(html, tl::ParserOptions::default()) else {
        return Vec::new();
    };
    let parser = dom.parser();
    let Some(cards) = dom.query_selector("li.arxiv-result") else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for card in cards.filter_map(|handle| handle.get(parser)) {
        let Some(tag) = card.as_tag() else { continue };
        let (mut title, mut authors, mut summary, mut dated) =
            (String::new(), String::new(), String::new(), String::new());
        let (mut page, mut pdf) = (String::new(), String::new());
        walk_depth(tag, parser, &mut |node, entering| {
            let Some(inner) = node.as_tag() else { return };
            if !entering {
                return;
            }
            let class = |name: &str| inner.attributes().is_class_member(name);
            match tag_name(inner).as_str() {
                "p" if class("title") => title = collapse(&node.inner_text(parser)),
                "p" if class("authors") => authors = collapse(&node.inner_text(parser)),
                "p" if class("is-size-7") && dated.is_empty() => dated = collapse(&node.inner_text(parser)),
                "span" if class("abstract-full") => summary = collapse(&node.inner_text(parser)),
                "a" => {
                    let href = inner
                        .attributes()
                        .get("href")
                        .flatten()
                        .map(|href| href.as_utf8_str().into_owned())
                        .unwrap_or_default();
                    if page.is_empty() && href.contains("/abs/") {
                        page = href;
                    } else if pdf.is_empty() && href.contains("/pdf/") {
                        pdf = href;
                    }
                }
                _ => {}
            }
        });
        if title.is_empty() || page.is_empty() {
            continue;
        }
        let authors = seshat_web_fetch::shared::text::decode_entities(authors.trim_start_matches("Authors:").trim());
        let summary = seshat_web_fetch::shared::text::decode_entities(
            summary
                .trim()
                .trim_end_matches("Less")
                .trim_end_matches('\u{25b3}')
                .trim(),
        );
        let mut about = String::new();
        if !authors.is_empty() {
            about.push_str(&authors);
            about.push_str(". ");
        }
        about.push_str(&summary);
        if !pdf.is_empty() {
            let _ = write!(about, " Full text (PDF): {pdf}");
        }
        let mut hit = SearchHit::new(
            seshat_web_fetch::shared::text::decode_entities(&title),
            page,
            about.trim().to_owned(),
        );
        hit.date = arxiv_date(&dated);
        #[allow(clippy::cast_possible_truncation)] // a rank below 100
        let rank = (hits.len() + 1) as u32;
        hit.sources = vec![HitSource {
            engine: Engine::Arxiv.name().to_owned(),
            rank,
        }];
        hit.domain = domain_of(&hit.url);
        hit.canonical = crate::search::canonical(&hit.url);
        hits.push(hit);
    }
    hits
}

/// Reads a JSON answer from `engine` (the three API engines), told the query's language as the pages are.
pub(crate) async fn ask_json(
    http: &EgressClient,
    url: &Url,
    engine: Engine,
    locale: &Locale,
) -> Result<serde_json::Value, Refusal> {
    let body = get(http, url, "application/json", locale, engine.patience()).await?;
    let value: serde_json::Value =
        serde_json::from_slice(&gunzip(&body)).map_err(|_| Refusal::Failed("its answer is not JSON".to_owned()))?;
    // Stack Exchange says a spent quota in its body (`error_id` 502, "throttle violation").
    if value.get("error_id").is_some() || value["quota_remaining"].as_u64() == Some(0) {
        return Err(Refusal::Refused(format!(
            "{} refused: its quota is spent",
            engine.label()
        )));
    }
    Ok(value)
}

/// The body at `url`, or why not.
async fn get(
    http: &EgressClient,
    url: &Url,
    accept: &'static str,
    locale: &Locale,
    patience: Duration,
) -> Result<Vec<u8>, Refusal> {
    // The language asked for, said to the engine as well as in its own parameters: a French query used to announce
    // `fr` even when it was English (measured on the parameters only before this).
    let language = HeaderValue::from_str(&locale.accept_language()).unwrap_or_else(|_| HeaderValue::from_static("en"));
    let response = http
        .get(url.as_str())
        .header(USER_AGENT, HeaderValue::from_static(AGENT))
        .header(ACCEPT, HeaderValue::from_static(accept))
        .header(ACCEPT_LANGUAGE, language)
        .timeout(patience)
        .send()
        .await
        .map_err(|error| match error {
            SendError::Denied(error) => Refusal::Failed(error.message().to_owned()),
            SendError::Http(error) if error.is_timeout() => Refusal::Slow,
            other => Refusal::Failed(other.to_string()),
        })?;
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(Refusal::Refused(format!("answered {status}")));
    }
    if matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED) {
        return Err(Refusal::Blocked(format!("answered {status}")));
    }
    if !status.is_success() {
        return Err(Refusal::Failed(format!("answered {status}")));
    }
    let body = response
        .bytes()
        .await
        .map_err(|error| Refusal::Failed(format!("its answer was cut: {error}")))?;
    if body.len() > MAX_PAGE_BYTES {
        return Err(Refusal::Failed(format!(
            "its answer is larger than {} MiB",
            MAX_PAGE_BYTES / (1024 * 1024)
        )));
    }
    Ok(gunzip(&body).into_owned())
}

/// The marks of a challenge or of a quota page, in lower case. A page carrying one gave no results on purpose: asking
/// it again at once is what turns a soft limit into a block.
const CHALLENGE_MARKERS: &[&str] = &[
    "unusual traffic",
    "are you a robot",
    "verify you are human",
    "verify that you are not a robot",
    "human verification",
    "bots use duckduckgo",
    "our systems have detected",
    "access denied",
    "too many requests",
];

/// Whether `html` is a challenge page rather than a result page.
///
/// A result page can talk about captchas, and a page can say "rate limit" in a result: the bare word is not enough. A
/// challenge asks for something (`<input>`, `<form>`) or says "captcha challenge", and only a short page is a challenge
/// at all — a result page is long.
fn challenged(html: &str) -> bool {
    let lower = html.to_lowercase();
    // A challenge is a short page (DuckDuckGo's 15 KB, Mojeek's 5 KB); a result page of 290 KB (Brave's) can hold the
    // phrase "too many requests" in a string of its own scripts, and was refused for it on 2026-12-02.
    if lower.len() < 60_000 && CHALLENGE_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return true;
    }
    lower.len() < 20_000
        && (lower.contains("captcha") || lower.contains("challenge"))
        && (lower.contains("<input") || lower.contains("<form"))
}

/// The ordered selector lists of one engine.
struct Selectors {
    /// Result containers, bound to their own markup.
    containers: &'static [&'static str],
    /// The title's anchor, as a class or attribute to find inside the container.
    anchors: &'static [&'static str],
    /// A marker of a result that is an advertisement.
    ads: &'static [&'static str],
}

/// `DuckDuckGo`'s no-JavaScript page, then its newer card markup (the selectors `OpenSERP` keeps, newest first).
fn duckduckgo_selectors() -> Selectors {
    Selectors {
        containers: &["div.web-result", "div.result"],
        anchors: &["a.result__a", "a.result__url", "h2 a"],
        ads: &["result--ad", "badge--ad"],
    }
}

/// `Bing`'s main column: `li.b_algo` only, so carousels and "related searches" cards stay out.
fn bing_selectors() -> Selectors {
    Selectors {
        containers: &["li.b_algo"],
        anchors: &["h2 a", "a"],
        ads: &["b_ad", "b_adBottom"],
    }
}

/// `Mojeek`'s result list: the list itself, whose `li` children are the cards.
fn mojeek_selectors() -> Selectors {
    Selectors {
        containers: &["ul.results-standard", "ul.results", "ol.results-standard"],
        anchors: &["a.title", "h2 a", "a"],
        ads: &["ad", "ob"],
    }
}

fn selectors(engine: Engine) -> Selectors {
    match engine {
        Engine::Bing | Engine::Brave => bing_selectors(),
        Engine::Mojeek => mojeek_selectors(),
        // Brave is read by `read_brave`, never by the selectors.
        // The JSON engines are never read as pages; the general ones above are.
        Engine::DuckDuckGo
        | Engine::Wikipedia
        | Engine::StackExchange
        | Engine::HackerNews
        | Engine::Gdelt
        | Engine::BingNews
        | Engine::OpenAlex
        | Engine::Crossref
        | Engine::CratesIo
        | Engine::Npm
        | Engine::Mdn
        | Engine::GitHub
        | Engine::HuggingFace
        | Engine::OpenLibrary
        | Engine::Arxiv
        | Engine::EuropePmc
        | Engine::Hal
        | Engine::Doaj => duckduckgo_selectors(),
    }
}

/// Reads `html`, a result page of `engine`, into hits with `engine`'s own organic ranks. `page` is the address it was
/// read from, to resolve relative links.
pub(crate) fn parse(engine: Engine, html: &str, page: &Url) -> Vec<SearchHit> {
    let Ok(dom) = tl::parse(html, tl::ParserOptions::default()) else {
        return Vec::new();
    };
    let parser = dom.parser();
    let rules = selectors(engine);
    // The first selector that matches wins; it may name the cards themselves or the list holding them (`Mojeek`
    // lists its results in a `ul`).
    let mut cards: Vec<&tl::Node<'_>> = Vec::new();
    for selector in rules.containers {
        let Some(found) = dom.query_selector(selector) else {
            continue;
        };
        for node in found.filter_map(|handle| handle.get(parser)) {
            let Some(tag) = node.as_tag() else { continue };
            let name = tag_name(tag);
            if name == "ul" || name == "ol" {
                cards.extend(
                    tag.children()
                        .all(parser)
                        .iter()
                        .filter(|child| child.as_tag().is_some_and(|tag| tag_name(tag) == "li")),
                );
            } else {
                cards.push(node);
            }
        }
        if !cards.is_empty() {
            break;
        }
    }
    let mut hits = Vec::new();
    let mut organic_rank = 0_u32;
    for node in cards {
        let Some(tag) = node.as_tag() else { continue };
        if rules.ads.iter().any(|class| tag.attributes().is_class_member(*class)) {
            continue;
        }
        let text = node.inner_text(parser);
        let Some((anchor_text, href)) = find_anchor(tag, parser, rules.anchors) else {
            continue;
        };
        // `inner_text` keeps the entities of the markup (`&#233;`): decoded, so a French title reads as one.
        let title = seshat_web_fetch::shared::text::decode_entities(&collapse(&anchor_text));
        if title.is_empty() {
            continue;
        }
        let Some(url) = unwrap(href.trim(), page) else { continue };
        // The snippet is what the card says after the title (Bing puts a site header, with its breadcrumb, before it).
        let snippet = seshat_web_fetch::shared::text::decode_entities(&collapse(
            text.split_once(anchor_text.as_ref())
                .map_or(text.as_ref(), |(_, after)| after),
        ));
        organic_rank += 1;
        let mut hit = SearchHit::new(title, url.clone(), snippet);
        hit.domain = domain_of(&url);
        hit.canonical = crate::search::canonical(&url);
        hit.sources = vec![HitSource {
            engine: engine.name().to_owned(),
            rank: organic_rank,
        }];
        hits.push(hit);
    }
    hits
}

/// The tag's name (`a`, `li`, `ul`), as text.
fn tag_name(tag: &tl::HTMLTag<'_>) -> String {
    tag.name().as_utf8_str().into_owned()
}

/// The title anchor of `tag`, with its text and address. In order of preference: the first anchor inside a heading
/// named by a `h2 a` selector (Bing's card opens with a site header that has an anchor of its own, whose text is the
/// site and its breadcrumb); the last anchor of a class named by an `a.class` selector; the first anchor with text.
fn find_anchor<'a>(
    tag: &'a tl::HTMLTag<'a>,
    parser: &'a tl::Parser<'a>,
    selectors: &[&str],
) -> Option<(std::borrow::Cow<'a, str>, String)> {
    type Pick<'a> = Option<(std::borrow::Cow<'a, str>, String)>;
    let (mut in_heading, mut by_class, mut first): (Pick<'a>, Pick<'a>, Pick<'a>) = (None, None, None);
    let headings: Vec<&str> = selectors
        .iter()
        .filter_map(|selector| selector.strip_suffix(" a"))
        .collect();
    let mut depth = 0_usize;
    walk_depth(tag, parser, &mut |node, entering| {
        let Some(anchor) = node.as_tag() else { return };
        let name = tag_name(anchor);
        if headings.contains(&name.as_str()) {
            depth = if entering { depth + 1 } else { depth.saturating_sub(1) };
            return;
        }
        if !entering || name != "a" {
            return;
        }
        let Some(href) = anchor.attributes().get("href").flatten() else {
            return;
        };
        // An attribute read from HTML keeps its entities: `&amp;` in a Bing click link would hide its `u=` token.
        let href = seshat_web_fetch::shared::text::plain(&href.as_utf8_str());
        if href.trim().is_empty() || href.trim_start().starts_with('#') {
            return;
        }
        if collapse(&node.inner_text(parser)).is_empty() {
            return;
        }
        let pick = || (node.inner_text(parser), href.clone());
        let wanted = selectors.iter().any(|selector| {
            selector
                .strip_prefix("a.")
                .is_some_and(|class| anchor.attributes().is_class_member(class))
        });
        if depth > 0 && in_heading.is_none() {
            in_heading = Some(pick());
        }
        if wanted {
            by_class = Some(pick());
        }
        if first.is_none() {
            first = Some(pick());
        }
    });
    in_heading.or(by_class).or(first)
}

/// Visits `tag` and everything under it, saying for each node whether the visit enters it or leaves it.
fn walk_depth<'a>(
    tag: &'a tl::HTMLTag<'a>,
    parser: &'a tl::Parser<'a>,
    visit: &mut impl FnMut(&'a tl::Node<'a>, bool),
) {
    // The direct children only: `all` already lists every descendant, and recursing into each of those as well
    // visited a node once per ancestor (a Brave result card, fifteen levels deep, took an hour).
    for node in tag.children().top().iter().filter_map(|handle| handle.get(parser)) {
        visit(node, true);
        if let Some(child_tag) = node.as_tag() {
            walk_depth(child_tag, parser, visit);
        }
        visit(node, false);
    }
}

/// `text` with its runs of white space made one space, trimmed.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The destination of `href`: the engine's redirect unwrapped, a relative link resolved against `page`. `None` for
/// anything that is not a web page (`javascript:`, a bare fragment, an ad click).
pub(crate) fn unwrap(href: &str, page: &Url) -> Option<String> {
    // A bare fragment or a script link is not a page.
    if href.starts_with('#') {
        return None;
    }
    let absolute = if href.starts_with("//") {
        format!("https:{href}")
    } else {
        page.join(href).ok()?.to_string()
    };
    let url = Url::parse(&absolute).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let target = if is_duckduckgo_redirect(&host, url.path()) {
        url.query_pairs()
            .find(|(key, _)| key == "uddg")
            .map(|(_, value)| value.into_owned())
    } else if is_bing_click(&host, url.path()) {
        url.query_pairs()
            .find(|(key, _)| key == "u")
            .and_then(|(_, value)| decode_bing(&value))
    } else if is_google_redirect(&host, url.path()) {
        url.query_pairs()
            .find(|(key, _)| key == "q" || key == "url")
            .map(|(_, value)| value.into_owned())
    } else {
        None
    };
    let destination = match target {
        Some(target) => target,
        None => absolute,
    };
    let parsed = Url::parse(&destination).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(destination)
}

fn is_duckduckgo_redirect(host: &str, path: &str) -> bool {
    let duck = host == "duckduckgo.com" || host.ends_with(".duckduckgo.com");
    duck && (path == "/l/" || path == "/l")
}

fn is_bing_click(host: &str, path: &str) -> bool {
    let bing = host == "bing.com" || host.ends_with(".bing.com");
    bing && path == "/ck/a"
}

fn is_google_redirect(host: &str, path: &str) -> bool {
    let google = host == "google.com" || host.starts_with("www.google.") || host.ends_with(".google.com");
    google && matches!(path, "/url" | "/goto")
}

/// `Bing`'s click token: `a1` followed by the destination in URL-safe base64 without padding.
fn decode_bing(token: &str) -> Option<String> {
    use base64::Engine as _;
    let encoded = token.strip_prefix("a1")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(encoded))
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let url = Url::parse(text.trim()).ok()?;
    url.host_str()?;
    Some(text.trim().to_owned())
}

/// A Web address that a result may point to: `http`/`https`, with a host.
pub(crate) fn usable(url: &str) -> bool {
    Url::parse(url).is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(path: &str) -> Url {
        Url::parse(&format!("https://www.bing.com{path}")).unwrap()
    }

    #[test]
    fn brave_pages_full_of_comment_marks_are_read() {
        let result = |n: u8| {
            format!(
                "<div class=\"snippet svelte-x\" data-type=\"web\"><!--[-1--><!--]--><a href=\"/go/v1/tok{n}\"><div class=\"title\">Result {n}</div></a><div class=\"content\">About {n}</div></div>"
            )
        };
        let html = format!("<html><body>{}{}{}</body></html>", result(1), result(2), result(3));
        let cards = read_brave(&html);
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[2].1, "/go/v1/tok3");
        let check = "<a class=\"destination\" href=\"https://a.example/x\">a.example</a><a href=\"https://a.example/x\"><!--[-1--><!--]--> <span>Continue to this site</span></a><a href=\"/\">Back</a>";
        assert_eq!(brave_target(check).as_deref(), Some("https://a.example/x"));
    }

    #[test]
    fn a_long_result_page_that_mentions_a_limit_is_not_a_challenge() {
        let long = format!(
            "<html><body>{}<script>var e = \"Too many requests\";</script></body></html>",
            "<p>result</p>".repeat(8000)
        );
        assert!(!challenged(&long));
        assert!(challenged(
            "<html><body>Our systems have detected unusual traffic from your network.</body></html>"
        ));
    }

    #[test]
    fn a_result_card_nested_deep_is_read_at_once() {
        // Measured 2026-12-02: the walk over a card visited each node once per ancestor, so a card fifteen levels deep
        // took an hour. Forty levels here would never end if it came back.
        let depth = 40;
        let html = format!(
            r#"<html><body><div class="snippet" data-type="web"><a href="/go/v1/TOKEN" class="l1">{}<div class="title" title="A deep result">A deep result</div>{}</a>
               <div class="content">What the page says.</div></div></body></html>"#,
            "<div>".repeat(depth),
            "</div>".repeat(depth)
        );
        let started = std::time::Instant::now();
        let cards = read_brave(&html);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(cards.len(), 1, "{cards:?}");
        assert_eq!(cards[0].0, "A deep result");
        assert_eq!(cards[0].1, "/go/v1/TOKEN");
        assert_eq!(cards[0].2, "What the page says.");
    }

    #[test]
    fn brave_check_page_gives_the_address_it_sends_to() {
        let page = r#"<html><body><h1>Check this link before continuing</h1>
            <p>The link you followed is sending you to webscraping.ai : https://webscraping.ai/faq/reqwest/timeout</p>
            <a href="https://search.brave.com/search?q=x">Return to Brave Search</a>
            <a href="https://webscraping.ai/faq/reqwest/timeout">Continue to this site</a></body></html>"#;
        assert_eq!(
            brave_target(page).as_deref(),
            Some("https://webscraping.ai/faq/reqwest/timeout")
        );
        assert_eq!(brave_target("<html><body>nothing</body></html>"), None);
    }

    #[test]
    fn a_duckduckgo_redirect_gives_its_destination() {
        let href = "//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.rs%2Freqwest&rut=abc";
        assert_eq!(unwrap(href, &page("/search")).unwrap(), "https://docs.rs/reqwest");
    }

    #[test]
    fn a_bing_click_gives_its_destination() {
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("https://docs.rs/tokio");
        let href = format!("https://www.bing.com/ck/a?!&&p=1&u=a1{encoded}&ntb=1");
        assert_eq!(unwrap(&href, &page("/search")).unwrap(), "https://docs.rs/tokio");
    }

    #[test]
    fn a_google_redirect_gives_its_destination() {
        let href = "https://www.google.com/url?q=https://fr.wikipedia.org/wiki/Photosynth%C3%A8se&sa=U";
        // `query_pairs` decodes the percent-encoding: the destination is the address, not its escaped form.
        assert_eq!(
            unwrap(href, &page("/search")).unwrap(),
            "https://fr.wikipedia.org/wiki/Photosynthèse"
        );
    }

    #[test]
    fn a_relative_link_is_resolved_and_odd_schemes_refused() {
        assert_eq!(
            unwrap("/docs/x", &page("/search")).unwrap(),
            "https://www.bing.com/docs/x"
        );
        assert!(unwrap("javascript:void(0)", &page("/search")).is_none());
        assert!(unwrap("#top", &page("/search")).is_none());
        assert!(unwrap("mailto:a@b.test", &page("/search")).is_none());
    }

    #[test]
    fn a_duckduckgo_result_page_is_read_in_order() {
        let html = r#"
        <html><body>
          <div class="result results_links web-result">
            <h2 class="result__title"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.rs%2Ftokio">Tokio <b>timeout</b></a></h2>
            <a class="result__snippet">Timeouts in <b>Tokio</b> are built on timers.</a>
          </div>
          <div class="result results_links web-result result--ad">
            <h2><a class="result__a" href="https://ads.test/x">Buy now</a></h2>
          </div>
          <div class="result results_links web-result">
            <h2><a class="result__a" href="https://example.test/page">An example</a></h2>
            <a class="result__snippet">An example page.</a>
          </div>
        </body></html>"#;
        let hits = parse(Engine::DuckDuckGo, html, &page("/search"));
        assert_eq!(hits.len(), 2, "{hits:#?}");
        assert_eq!(hits[0].url, "https://docs.rs/tokio");
        assert_eq!(hits[0].title, "Tokio timeout");
        assert_eq!(hits[0].sources[0].rank, 1, "ads do not take a rank");
        assert_eq!(hits[1].sources[0].rank, 2, "the second organic result");
        assert!(hits[0].snippet.contains("built on timers"), "{:?}", hits[0].snippet);
    }

    #[test]
    fn a_bing_result_page_is_read_in_order() {
        let html = r#"
        <html><body><ol id="b_results">
          <li class="b_algo"><h2><a href="https://doc.rust-lang.org/book/">The Rust Book</a></h2>
            <div class="b_caption"><p>The official book, free to read.</p></div></li>
          <li class="b_ad"><h2><a href="https://ads.test/x">An ad</a></h2></li>
          <li class="b_algo"><h2><a href="https://example.test/rust">Rust examples</a></h2>
            <div class="b_caption"><p>Examples of Rust code.</p></div></li>
        </ol></body></html>"#;
        let hits = parse(Engine::Bing, html, &page("/search"));
        assert_eq!(hits.len(), 2, "{hits:#?}");
        assert_eq!(hits[0].url, "https://doc.rust-lang.org/book/");
        assert_eq!(hits[1].sources[0].rank, 2);
    }

    #[test]
    fn a_bing_card_that_opens_with_a_site_header_is_titled_by_its_heading() {
        // Measured 2026-12-02: the card opens with an anchor of its own whose text is the site and its breadcrumb; the
        // title used to be that text and the snippet began with it.
        let html = r#"
        <html><body><ol id="b_results">
          <li class="b_algo"><div class="b_tpcn"><a class="tilk" href="https://www.bing.com/ck/a?u=a1aHR0cHM6Ly9wbHVzLmxpZ3VlMS5jb20v">
              <div class="tptxt"><div class="tptt">ligue1.com</div><cite>https://plus.ligue1.com › section › home</cite></div></a></div>
            <h2><a href="https://www.bing.com/ck/a?u=a1aHR0cHM6Ly9wbHVzLmxpZ3VlMS5jb20v"><strong>Ligue</strong> 1+</a></h2>
            <div class="b_caption"><p>Tous les matchs sur une seule plateforme.</p></div></li>
        </ol></body></html>"#;
        let hits = parse(Engine::Bing, html, &page("/search"));
        assert_eq!(hits.len(), 1, "{hits:#?}");
        assert_eq!(hits[0].title, "Ligue 1+");
        assert_eq!(hits[0].url, "https://plus.ligue1.com/");
        assert_eq!(hits[0].snippet, "Tous les matchs sur une seule plateforme.");
    }

    #[test]
    fn a_mojeek_result_page_is_read_in_order() {
        let html = r#"
        <html><body><ul class="results-standard">
          <li><a class="title" href="https://example.test/a">An independent index</a>
              <p class="s">Mojeek crawls the web itself.</p></li>
          <li><a class="title" href="https://example.test/b">Another page</a>
              <p class="s">Another snippet.</p></li>
        </ul></body></html>"#;
        let hits = parse(Engine::Mojeek, html, &page("/search"));
        assert_eq!(hits.len(), 2, "{hits:#?}");
        assert_eq!(hits[0].url, "https://example.test/a");
        // The card's text without its title: the snippet, not the title twice.
        assert_eq!(hits[0].snippet, "Mojeek crawls the web itself.");
    }

    #[test]
    fn the_language_and_country_asked_follow_the_query() {
        let mut query = SearchQuery::new("photosynthèse");
        let locale = Locale::of(Language::Fr, &query);
        assert_eq!(locale.tag, "fr");
        assert_eq!(locale.region.as_deref(), Some("FR"));
        assert_eq!(locale.duckduckgo(), "fr-fr");
        query.lang = Some("DE".to_owned());
        query.region = Some("ci".to_owned());
        let locale = Locale::of(Language::Fr, &query);
        assert_eq!(locale.tag, "de", "what was asked wins over what the words suggest");
        assert_eq!(locale.region.as_deref(), Some("CI"));
        assert_eq!(locale.duckduckgo(), "ci-de");
        assert!(locale.accept_language().starts_with("de,de-CI"));
        let endpoints = Endpoints::default();
        let bing = endpoints.url(Engine::Bing, &query, &locale).unwrap();
        assert!(bing.as_str().contains("setlang=de"), "{bing}");
        assert!(bing.as_str().contains("cc=CI"), "{bing}");
        let wikipedia = endpoints.url(Engine::Wikipedia, &query, &locale).unwrap();
        assert!(
            wikipedia.as_str().starts_with("https://de.wikipedia.org/"),
            "{wikipedia}"
        );
    }

    #[test]
    fn a_date_filter_reaches_the_engines_that_take_one() {
        let mut query = SearchQuery::new("prix immobilier Abidjan");
        query.freshness = Some(crate::search::Freshness::Week);
        let locale = Locale::of(Language::Fr, &query);
        let endpoints = Endpoints::default();
        let duck = endpoints.url(Engine::DuckDuckGo, &query, &locale).unwrap();
        assert!(duck.as_str().contains("df=w"), "{duck}");
        let bing = endpoints.url(Engine::Bing, &query, &locale).unwrap();
        assert!(bing.as_str().contains("filters=ex1"), "{bing}");
        // What is not a language or a country is ignored rather than sent.
        assert_eq!(language_tag("../../etc"), None);
        assert_eq!(country_code("France"), None);
        assert_eq!(language_tag("PT-br"), Some("pt-br".to_owned()));
    }

    #[test]
    fn a_challenge_page_is_told_from_an_empty_one() {
        assert!(challenged("<html><body>Please verify you are human</body></html>"));
        assert!(challenged(
            "<html><body>Our systems have detected unusual traffic from your computer network.</body></html>"
        ));
        assert!(challenged(
            "<html><body><form action=\"/anomaly\"><input name=\"challenge\"></form></body></html>"
        ));
        // A result that merely talks about captchas is not a challenge.
        assert!(!challenged(
            "<html><body><div class=\"result\"><a href=\"https://example.test\">A page about captchas</a></div></body></html>"
        ));
    }

    #[test]
    fn a_page_that_is_not_html_gives_no_hits_instead_of_panicking() {
        assert!(parse(Engine::Bing, "", &page("/search")).is_empty());
        assert!(parse(Engine::Bing, "<html><body>nothing</body></html>", &page("/search")).is_empty());
    }
}
