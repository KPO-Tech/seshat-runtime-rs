//! The requests: through the egress client, with GitHub's headers, a bounded answer, an `ETag` cache, the rate limits,
//! and pages followed by the `Link` header. A request with a token goes to the API's own origin only, redirects
//! included.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, ETAG, HeaderMap, HeaderName, HeaderValue, IF_NONE_MATCH, LINK, LOCATION,
    RETRY_AFTER, USER_AGENT,
};
use reqwest::{StatusCode, Url};
use serde::de::DeserializeOwned;
use serde_json::Value;
use seshat_core_egress::{EgressClient, EgressRequest, SendError};
use seshat_model_api::CancellationToken;

use super::{Context, GitHubError, GitHubPage};
use crate::util::now;

/// The version of the REST API the module reads.
const API_VERSION: &str = "2022-11-28";
/// Who asks: GitHub refuses a request that says nothing.
const AGENT: &str = "seshat";
/// The longest a connection may take to open.
const CONNECT: Duration = Duration::from_secs(10);
/// The longest one request may take.
pub(super) const REQUEST: Duration = Duration::from_secs(30);
/// The biggest answer read.
const ANSWER_BYTES: usize = 10 * 1024 * 1024;
/// The most answers the cache keeps, the biggest it takes, and how much it holds in all.
const CACHE_ENTRIES: usize = 200;
const CACHE_ENTRY_BYTES: usize = 1024 * 1024;
const CACHE_BYTES: usize = 16 * 1024 * 1024;
/// The most pages of one list.
const PAGES: usize = 10;
/// The most redirects followed.
const REDIRECTS: usize = 3;
/// How long to wait after a limit GitHub gave no time for.
const UNSAID_WAIT: u64 = 60;
/// The most characters of GitHub's own message kept in an error.
const MESSAGE: usize = 300;
/// What is asked of the API unless said otherwise.
const JSON: &str = "application/vnd.github+json";
/// What an answer over the size read is said to be.
pub(super) const TOO_BIG: &str = "the answer is too big";
/// The most read of a download kept only for its end.
const DOWNLOAD_BYTES: usize = 64 * 1024 * 1024;
/// The most counts of lines kept.
const COUNTS: usize = 16;

/// An answer kept with its `ETag`.
#[derive(Clone)]
pub(super) struct Fetched {
    body: Arc<[u8]>,
    /// The next page's address.
    next: Option<String>,
}

#[derive(Clone)]
struct Entry {
    etag: HeaderValue,
    fetched: Fetched,
}

/// The answers read with their `ETag`s: asked again, an unchanged one costs no rate limit. The oldest leave first.
#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<String, Entry>,
    order: VecDeque<String>,
    bytes: usize,
    /// The lines counted at a commit, which never change.
    counts: VecDeque<(String, Value)>,
}

impl Cache {
    fn get(&self, url: &str) -> Option<Entry> {
        self.entries.get(url).cloned()
    }

    fn put(&mut self, url: String, entry: Entry) {
        self.remove(&url);
        let size = entry.fetched.body.len();
        if size > CACHE_ENTRY_BYTES {
            return;
        }
        while self.entries.len() >= CACHE_ENTRIES || self.bytes + size > CACHE_BYTES {
            let Some(oldest) = self.order.front().cloned() else {
                break;
            };
            self.remove(&oldest);
        }
        self.bytes += size;
        self.order.push_back(url.clone());
        self.entries.insert(url, entry);
    }

    fn remove(&mut self, url: &str) {
        if let Some(entry) = self.entries.remove(url) {
            self.bytes -= entry.fetched.body.len();
            self.order.retain(|kept| kept != url);
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The last `keep` bytes of `body`, and whether some came before.
fn tail(mut body: Vec<u8>, keep: usize) -> (Vec<u8>, bool) {
    let cut = body.len() > keep;
    if cut {
        body.drain(..body.len() - keep);
    }
    (body, cut)
}

impl Fetched {
    /// The answer's own bytes.
    pub(super) fn body(&self) -> Arc<[u8]> {
        Arc::clone(&self.body)
    }
}

/// An answer as it came.
pub(super) struct Raw {
    pub(super) status: StatusCode,
    headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

fn unexpected(status: StatusCode, message: impl Into<String>) -> GitHubError {
    GitHubError::Unexpected {
        status: status.as_u16(),
        message: message.into(),
    }
}

/// What GitHub said was wrong, cut short, and without the token should it be repeated there.
fn said(body: &[u8], token: &str) -> String {
    let message = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|answer| answer.get("message").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let message = if token.is_empty() {
        message
    } else {
        message.replace(token, "…")
    };
    if message.is_empty() {
        "no message".to_owned()
    } else {
        message.chars().take(MESSAGE).collect()
    }
}

/// Until when a refused request says to wait, when it is a rate limit.
fn limited_until(status: StatusCode, headers: &HeaderMap, message: &str, now: u64) -> Option<u64> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
    if let Some(seconds) = number(RETRY_AFTER.as_str()) {
        return Some(now.saturating_add(seconds));
    }
    if number("x-ratelimit-remaining") == Some(0) {
        return Some(number("x-ratelimit-reset").unwrap_or_else(|| now.saturating_add(UNSAID_WAIT)));
    }
    (status == StatusCode::TOO_MANY_REQUESTS || message.to_ascii_lowercase().contains("rate limit"))
        .then(|| now.saturating_add(UNSAID_WAIT))
}

/// The address marked `rel="next"` in a `Link` header.
fn next_page(headers: &HeaderMap) -> Option<String> {
    let mut rest = headers.get(LINK)?.to_str().ok()?;
    while let Some((_, after)) = rest.split_once('<') {
        let (url, tail) = after.split_once('>')?;
        let parameters = tail.split('<').next().unwrap_or_default();
        let next = parameters.split(';').any(|parameter| {
            let parameter = parameter.trim().trim_end_matches(',').trim();
            parameter == "rel=\"next\"" || parameter == "rel=next"
        });
        if next {
            return Some(url.to_owned());
        }
        rest = tail;
    }
    None
}

impl Context {
    fn http(&self) -> Result<&EgressClient, GitHubError> {
        if let Some(client) = self.shared.http.get() {
            return Ok(client);
        }
        // Redirects are followed here, so that a token never leaves for another origin.
        let client = EgressClient::new(Arc::clone(&self.egress), CONNECT)
            .and_then(|client| client.without_redirects())
            .map_err(|error| GitHubError::Network(error.message().to_owned()))?;
        Ok(self.shared.http.get_or_init(|| client))
    }

    /// Sends `request` and reads its answer, within the time and size limits.
    async fn send(request: EgressRequest, cancel: &CancellationToken) -> Result<Raw, GitHubError> {
        let work =
            async {
                let mut response = request.timeout(REQUEST).send().await.map_err(|error| match error {
                    SendError::Denied(error) => GitHubError::Blocked(error.message().to_owned()),
                    SendError::Http(error) => {
                        GitHubError::Network(format!("GitHub could not be reached: {}", error.without_url()))
                    }
                    _ => GitHubError::Network("GitHub could not be reached".to_owned()),
                })?;
                let status = response.status();
                let headers = response.headers().clone();
                let mut body = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|error| {
                    GitHubError::Network(format!("GitHub's answer was cut: {}", error.without_url()))
                })? {
                    if body.len() + chunk.len() > ANSWER_BYTES {
                        return Err(unexpected(status, TOO_BIG));
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(Raw { status, headers, body })
            };
        tokio::select! {
            () = cancel.cancelled() => Err(GitHubError::Cancelled),
            answer = work => answer,
        }
    }

    /// Posts `pairs` as a form to the sign-in address `path`, asking for JSON.
    pub(super) async fn post_form(
        &self,
        path: &str,
        pairs: &[(&str, &str)],
        cancel: &CancellationToken,
    ) -> Result<Raw, GitHubError> {
        // The URL type does the encoding of a form.
        let mut form = Url::parse("http://form.invalid/").map_err(|error| GitHubError::Invalid(error.to_string()))?;
        form.query_pairs_mut().extend_pairs(pairs);
        let request = self
            .http()?
            .post(&format!("{}{path}", self.config.web))
            .header(ACCEPT, HeaderValue::from_static("application/json"))
            .header(USER_AGENT, HeaderValue::from_static(AGENT))
            .header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/x-www-form-urlencoded"),
            )
            .body(form.query().unwrap_or_default().to_owned());
        Self::send(request, cancel).await
    }

    /// Reads `url` of the API with `token`. With the `generation` of the connected account, the cache and the rate limit
    /// of that account are used; without (a token being checked), neither.
    pub(super) async fn get(
        &self,
        token: &str,
        url: Url,
        generation: Option<u64>,
        cancel: &CancellationToken,
    ) -> Result<Fetched, GitHubError> {
        self.get_as(token, url, JSON, generation, cancel).await
    }

    /// [`get`](Self::get), asking for the form `accept` names.
    pub(super) async fn get_as(
        &self,
        token: &str,
        mut url: Url,
        accept: &'static str,
        generation: Option<u64>,
        cancel: &CancellationToken,
    ) -> Result<Fetched, GitHubError> {
        let api = self.api_url("")?;
        let mut authorization = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| GitHubError::Invalid("the token holds characters a token cannot have".to_owned()))?;
        authorization.set_sensitive(true);
        for _ in 0..=REDIRECTS {
            if url.origin() != api.origin() {
                return Err(GitHubError::Unexpected {
                    status: 0,
                    message: "GitHub pointed at another address, which was not followed".to_owned(),
                });
            }
            // An answer is kept by what was asked: the same address in another form is another answer.
            let key = if accept == JSON {
                url.as_str().to_owned()
            } else {
                format!("{accept} {url}")
            };
            let cached = match generation {
                Some(generation) => {
                    let memory = self.memory();
                    if memory.generation != generation {
                        None
                    } else if now() < memory.limited_until {
                        return Err(GitHubError::RateLimited {
                            until: memory.limited_until,
                        });
                    } else {
                        memory.cache.get(&key)
                    }
                }
                None => None,
            };
            let etag = cached.as_ref().map(|entry| entry.etag.clone());
            let request = self.api_request(&url, accept, authorization.clone(), etag)?;
            let answer = Self::send(request, cancel).await?;
            match answer.status.as_u16() {
                200 => {
                    let fetched = Fetched {
                        next: next_page(&answer.headers),
                        body: answer.body.into(),
                    };
                    if let (Some(generation), Some(etag)) = (generation, answer.headers.get(ETAG)) {
                        let mut memory = self.memory();
                        if memory.generation == generation {
                            memory.cache.put(
                                key,
                                Entry {
                                    etag: etag.clone(),
                                    fetched: fetched.clone(),
                                },
                            );
                        }
                    }
                    return Ok(fetched);
                }
                304 => {
                    return cached
                        .map(|entry| entry.fetched)
                        .ok_or_else(|| unexpected(answer.status, "nothing was kept to answer with"));
                }
                301 | 302 | 307 | 308 => {
                    url = answer
                        .headers
                        .get(LOCATION)
                        .and_then(|location| location.to_str().ok())
                        .and_then(|location| url.join(location).ok())
                        .ok_or_else(|| unexpected(answer.status, "a redirect to nowhere"))?;
                }
                _ => return Err(self.refusal(&answer, token, generation)),
            }
        }
        Err(GitHubError::Unexpected {
            status: 0,
            message: "too many redirects".to_owned(),
        })
    }

    /// The lines counted under `key` for the account of `generation`, if they are kept.
    pub(super) fn counted(&self, key: &str, generation: u64) -> Option<Value> {
        let memory = self.memory();
        let kept =
            (memory.generation == generation).then(|| memory.cache.counts.iter().find(|(known, _)| known == key));
        kept.flatten().map(|(_, count)| count.clone())
    }

    /// Keeps a count of lines, the oldest leaving first.
    pub(super) fn keep_count(&self, key: String, count: Value, generation: u64) {
        let mut memory = self.memory();
        if memory.generation != generation {
            return;
        }
        let counts = &mut memory.cache.counts;
        counts.retain(|(known, _)| *known != key);
        while counts.len() >= COUNTS {
            counts.pop_front();
        }
        counts.push_back((key, count));
    }

    /// The last `keep` bytes of what the API keeps at another address and points to (a job's log, an archive), and
    /// whether more came before. That address is asked **without the token**, through the egress policy, and given
    /// `time` to be read.
    pub(super) async fn download_tail(
        &self,
        token: &str,
        url: Url,
        keep: usize,
        time: Duration,
        generation: u64,
        cancel: &CancellationToken,
    ) -> Result<(Vec<u8>, bool), GitHubError> {
        let api = self.api_url("")?;
        let mut authorization = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| GitHubError::Invalid("the token holds characters a token cannot have".to_owned()))?;
        authorization.set_sensitive(true);
        {
            let memory = self.memory();
            if memory.generation == generation && now() < memory.limited_until {
                return Err(GitHubError::RateLimited {
                    until: memory.limited_until,
                });
            }
        }
        let answer = Self::send(self.api_request(&url, JSON, authorization, None)?, cancel).await?;
        let away = match answer.status.as_u16() {
            200 => return Ok(tail(answer.body, keep)),
            302 | 307 => answer
                .headers
                .get(LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| url.join(location).ok())
                .filter(|away| away.scheme() == "https" || away.scheme() == api.scheme())
                .ok_or_else(|| unexpected(answer.status, "a redirect to nowhere"))?,
            _ => return Err(self.refusal(&answer, token, Some(generation))),
        };
        let request = self
            .http()?
            .get(away.as_str())
            .header(USER_AGENT, HeaderValue::from_static(AGENT))
            .timeout(time);
        let work = async {
            let broken = || GitHubError::Network("the download could not be read".to_owned());
            let mut response = request.send().await.map_err(|error| match error {
                SendError::Denied(error) => GitHubError::Blocked(error.message().to_owned()),
                _ => broken(),
            })?;
            let status = response.status();
            if !status.is_success() {
                return Err(unexpected(status, "GitHub no longer has it"));
            }
            let (mut kept, mut read, mut cut) = (Vec::new(), 0usize, false);
            while let Some(chunk) = response.chunk().await.map_err(|_| broken())? {
                read = read.saturating_add(chunk.len());
                if read > DOWNLOAD_BYTES {
                    return Err(unexpected(status, TOO_BIG));
                }
                kept.extend_from_slice(&chunk);
                // Trimmed as it comes, so that no more than twice what is kept is held.
                if kept.len() > keep.saturating_mul(2) {
                    kept.drain(..kept.len() - keep);
                    cut = true;
                }
            }
            let (kept, trimmed) = tail(kept, keep);
            Ok((kept, cut || trimmed))
        };
        tokio::select! {
            () = cancel.cancelled() => Err(GitHubError::Cancelled),
            read = work => read,
        }
    }

    /// A `GET` of the API with GitHub's headers.
    fn api_request(
        &self,
        url: &Url,
        accept: &'static str,
        authorization: HeaderValue,
        etag: Option<HeaderValue>,
    ) -> Result<EgressRequest, GitHubError> {
        let request = self
            .http()?
            .get(url.as_str())
            .header(AUTHORIZATION, authorization)
            .header(ACCEPT, HeaderValue::from_static(accept))
            .header(USER_AGENT, HeaderValue::from_static(AGENT))
            .header(
                HeaderName::from_static("x-github-api-version"),
                HeaderValue::from_static(API_VERSION),
            );
        Ok(match etag {
            Some(etag) => request.header(IF_NONE_MATCH, etag),
            None => request,
        })
    }

    /// What an answer that gives nothing means; a rate limit is remembered.
    fn refusal(&self, answer: &Raw, token: &str, generation: Option<u64>) -> GitHubError {
        let message = said(&answer.body, token);
        match answer.status.as_u16() {
            401 => GitHubError::TokenRefused,
            403 | 429 => {
                let Some(until) = limited_until(answer.status, &answer.headers, &message, now()) else {
                    return GitHubError::Forbidden(message);
                };
                if let Some(generation) = generation {
                    let mut memory = self.memory();
                    if memory.generation == generation {
                        memory.limited_until = until;
                    }
                }
                GitHubError::RateLimited { until }
            }
            404 => GitHubError::NotFound(message),
            _ => unexpected(answer.status, message),
        }
    }

    /// The API's address followed by `path`.
    pub(super) fn api_url(&self, path: &str) -> Result<Url, GitHubError> {
        Url::parse(&format!("{}{path}", self.config.api))
            .map_err(|error| GitHubError::Invalid(format!("the API's address is not usable: {error}")))
    }

    /// The API's address followed by these segments, each one a segment whatever it holds, and `query`.
    pub(super) fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> Result<Url, GitHubError> {
        let mut url = self.api_url("")?;
        url.path_segments_mut()
            .map_err(|()| GitHubError::Invalid("the API's address is not usable".to_owned()))?
            .pop_if_empty()
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    /// One JSON value read at `url`.
    pub(super) async fn read_json<T: DeserializeOwned>(
        &self,
        token: &str,
        url: Url,
        generation: u64,
        cancel: &CancellationToken,
    ) -> Result<T, GitHubError> {
        let fetched = self.get(token, url, Some(generation), cancel).await?;
        parse(&fetched.body)
    }

    /// One page of a list read at `url`, and whether another follows.
    pub(super) async fn read_page<T: DeserializeOwned>(
        &self,
        token: &str,
        url: Url,
        generation: u64,
        cancel: &CancellationToken,
    ) -> Result<(Vec<T>, bool), GitHubError> {
        let fetched = self.get(token, url, Some(generation), cancel).await?;
        Ok((parse(&fetched.body)?, fetched.next.is_some()))
    }

    /// Every page of the list at `url`, up to the most pages one list may have.
    pub(super) async fn follow_from<T: DeserializeOwned>(
        &self,
        token: &str,
        url: Url,
        generation: u64,
        cancel: &CancellationToken,
    ) -> Result<GitHubPage<T>, GitHubError> {
        self.follow(token, url, generation, cancel, parse::<Vec<T>>).await
    }

    /// Reads one JSON value of the API.
    pub(super) async fn get_json<T: DeserializeOwned>(
        &self,
        token: &str,
        path: &str,
        generation: Option<u64>,
        cancel: &CancellationToken,
    ) -> Result<T, GitHubError> {
        let fetched = self.get(token, self.api_url(path)?, generation, cancel).await?;
        parse(&fetched.body)
    }

    /// Reads a list of the API, page by page, up to the most pages one list may have.
    pub(super) async fn get_pages<T: DeserializeOwned>(
        &self,
        token: &str,
        path: &str,
        generation: u64,
        cancel: &CancellationToken,
    ) -> Result<GitHubPage<T>, GitHubError> {
        self.follow_from(token, self.api_url(path)?, generation, cancel).await
    }

    /// [`get_pages`](Self::get_pages) for a list GitHub puts in the field `field` of each page.
    pub(super) async fn get_listed<T: DeserializeOwned>(
        &self,
        token: &str,
        path: &str,
        field: &str,
        generation: u64,
        cancel: &CancellationToken,
    ) -> Result<GitHubPage<T>, GitHubError> {
        self.follow(token, self.api_url(path)?, generation, cancel, |body| {
            let mut page = parse::<Value>(body)?;
            let list = page.get_mut(field).map(Value::take).unwrap_or_default();
            serde_json::from_value(list).map_err(|_| GitHubError::Unexpected {
                status: 200,
                message: format!("the answer holds no list of `{field}`"),
            })
        })
        .await
    }

    /// Every page from `url` on, what `items_of` reads in each put together.
    async fn follow<T>(
        &self,
        token: &str,
        mut url: Url,
        generation: u64,
        cancel: &CancellationToken,
        items_of: impl Fn(&[u8]) -> Result<Vec<T>, GitHubError>,
    ) -> Result<GitHubPage<T>, GitHubError> {
        let mut items = Vec::new();
        for _ in 0..PAGES {
            let fetched = self.get(token, url, Some(generation), cancel).await?;
            items.append(&mut items_of(&fetched.body)?);
            let Some(next) = fetched.next else {
                return Ok(GitHubPage::new(items, false));
            };
            url = Url::parse(&next).map_err(|_| GitHubError::Unexpected {
                status: 200,
                message: "the next page's address is not one".to_owned(),
            })?;
        }
        Ok(GitHubPage::new(items, true))
    }
}

/// The value in an answer. The error does not quote the answer.
fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, GitHubError> {
    serde_json::from_slice(body).map_err(|error| GitHubError::Unexpected {
        status: 200,
        message: format!("the answer is not what was expected (line {})", error.line()),
    })
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;
    use reqwest::header::{HeaderMap, HeaderValue};

    use super::{CACHE_ENTRIES, CACHE_ENTRY_BYTES, Cache, Entry, Fetched, limited_until, next_page, said};

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    reqwest::header::HeaderName::from_static(name),
                    HeaderValue::from_str(value).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn the_next_page_is_the_link_marked_next() {
        let link = r#"<https://a/x?page=1>; rel="prev", <https://a/x?q=a,b&page=3>; rel="next", <https://a/x?page=9>; rel="last""#;
        assert_eq!(
            next_page(&headers(&[("link", link)])).as_deref(),
            Some("https://a/x?q=a,b&page=3")
        );
        let last = r#"<https://a/x?page=1>; rel="prev", <https://a/x?page=1>; rel="first""#;
        assert_eq!(next_page(&headers(&[("link", last)])), None);
        assert_eq!(next_page(&headers(&[("link", "nonsense")])), None);
        assert_eq!(next_page(&HeaderMap::new()), None);
    }

    #[test]
    fn a_limit_is_told_from_a_missing_right() {
        let forbidden = StatusCode::FORBIDDEN;
        let until =
            |pairs: &[(&'static str, &str)], message: &str| limited_until(forbidden, &headers(pairs), message, 1_000);
        assert_eq!(until(&[("retry-after", "30")], ""), Some(1_030));
        assert_eq!(
            until(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "2000")], ""),
            Some(2_000)
        );
        assert_eq!(until(&[], "You have exceeded a secondary rate limit."), Some(1_060));
        assert_eq!(
            until(
                &[("x-ratelimit-remaining", "41")],
                "Resource not accessible by integration"
            ),
            None
        );
        assert_eq!(
            limited_until(StatusCode::TOO_MANY_REQUESTS, &HeaderMap::new(), "", 1_000),
            Some(1_060)
        );
    }

    #[test]
    fn githubs_message_never_repeats_the_token_and_is_cut() {
        assert_eq!(
            said(br#"{"message":"bad ghp_secret here"}"#, "ghp_secret"),
            "bad … here"
        );
        assert_eq!(said(b"<html>", "t"), "no message");
        let long = format!(r#"{{"message":"{}"}}"#, "x".repeat(1_000));
        assert_eq!(said(long.as_bytes(), "t").chars().count(), 300);
    }

    #[test]
    fn the_cache_is_bounded_and_forgets_the_oldest_first() {
        let entry = |size: usize| Entry {
            etag: HeaderValue::from_static("\"e\""),
            fetched: Fetched {
                body: vec![0; size].into(),
                next: None,
            },
        };
        let mut cache = Cache::default();
        for n in 0..=CACHE_ENTRIES {
            cache.put(format!("u{n}"), entry(1));
        }
        assert_eq!(cache.entries.len(), CACHE_ENTRIES);
        assert!(cache.get("u0").is_none() && cache.get("u1").is_some());
        cache.put("big".to_owned(), entry(CACHE_ENTRY_BYTES + 1));
        assert!(cache.get("big").is_none(), "too big to keep");
        // Put again, an address counts once.
        let before = cache.bytes;
        cache.put("u1".to_owned(), entry(1));
        assert_eq!(cache.bytes, before);
        for n in 0..40 {
            cache.put(format!("m{n}"), entry(CACHE_ENTRY_BYTES));
        }
        assert!(cache.bytes <= super::CACHE_BYTES, "{}", cache.bytes);
        cache.clear();
        assert_eq!((cache.entries.len(), cache.order.len(), cache.bytes), (0, 0, 0));
    }
}
