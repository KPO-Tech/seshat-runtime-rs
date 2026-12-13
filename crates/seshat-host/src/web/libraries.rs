//! The web libraries a previewed page loads from a CDN (Chart.js, three.js, React...), served by the host so that the
//! page never reaches the network (14.9d2).
//!
//! The page keeps its ordinary CDN addresses; when it is previewed they are pointed at the host's library route, which
//! answers from a bounded cache of exact versions downloaded earlier, and downloads a missing exact version only for a
//! page the app itself previewed. The Go backend's `artifactlibs`, without its shipped bundle (Studio ships none yet).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use regex::Regex;
use serde::{Deserialize, Serialize};
use seshat_core_egress::EgressClient;
use sha2::{Digest as _, Sha256};

use crate::host::Host;
use crate::util::{now, write_atomic};

/// The CDNs whose addresses are served here. Any other address is left as it is, and the preview's policy blocks it.
pub const LIBRARY_HOSTS: [&str; 5] = [
    "cdn.jsdelivr.net",
    "unpkg.com",
    "cdnjs.cloudflare.com",
    "esm.sh",
    "cdn.tailwindcss.com",
];

/// How long a previewed page may have its missing libraries downloaded: the life of a preview.
const SCOPE_FOR: Duration = Duration::from_mins(30);
/// The most the cache keeps: past it, the files used longest ago go first.
const MAX_CACHE_BYTES: u64 = 100 * 1024 * 1024;
/// A file no page used for that long goes.
const MAX_UNUSED_SECONDS: u64 = 60 * 24 * 60 * 60;
/// The largest file downloaded; Plotly, the largest library in use, is under 5 MB.
const MAX_FILE_BYTES: usize = 15 * 1024 * 1024;
/// How long a download may take.
const DOWNLOAD_FOR: Duration = Duration::from_secs(30);
/// The most redirects a download follows.
const MAX_REDIRECTS: usize = 5;
const INDEX: &str = "index.json";

/// An address on one of [`LIBRARY_HOSTS`], up to the first character that cannot be part of it in HTML, CSS or
/// JavaScript source.
static CDN_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:https?:)?//(cdn\.jsdelivr\.net|unpkg\.com|cdnjs\.cloudflare\.com|esm\.sh|cdn\.tailwindcss\.com)((?:[/?][^\s"'<>`()\\]*)?)"#,
    )
    .unwrap_or_else(|_| unreachable!("a literal pattern"))
});

/// An import or export whose module is a root-relative path (`"/npm/react@18.3.1/+esm"`), which jsDelivr's `+esm`
/// builds and esm.sh write: the browser would resolve it against the host instead of the CDN.
static ROOT_RELATIVE_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"((?:\bfrom|\bimport)\s*\(?\s*["'])/([^/"'])"#).unwrap_or_else(|_| unreachable!("a literal pattern"))
});

static EXACT_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$").unwrap_or_else(|_| unreachable!("a literal pattern"))
});

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each update is a few inserts or removes: a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Points every CDN address in `source` at `base` (the library route, without a trailing slash), keeping the host and
/// the path, so that relative imports inside a served file come back here too.
#[must_use]
pub fn rewrite_library_urls(source: &str, base: &str) -> String {
    CDN_URL
        .replace_all(source, |caps: &regex::Captures<'_>| {
            let rest = caps.get(2).map_or("", |m| m.as_str());
            format!("{base}/{}{}", &caps[1], if rest.is_empty() { "/" } else { rest })
        })
        .into_owned()
}

/// A request for a library file, read from `<host>/<rest>`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spec {
    host: String,
    /// The path after the host, query included, without its leading slash.
    rest: String,
    /// For an npm address (jsDelivr's `/npm/`, unpkg): the package and the version as written (empty when none).
    npm: Option<(String, String)>,
}

impl Spec {
    fn parse(host_and_rest: &str) -> Option<Self> {
        let trimmed = host_and_rest.trim_start_matches('/');
        let (host, rest) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        if !LIBRARY_HOSTS.contains(&host) || rest.contains("..") || rest.contains('\\') {
            return None;
        }
        let path = rest.split('?').next().unwrap_or("");
        let package = match host {
            "cdn.jsdelivr.net" => path.strip_prefix("npm/"),
            "unpkg.com" => Some(path),
            _ => None,
        };
        let npm = match package {
            Some(package) => Some(split_package(package)?),
            None => None,
        };
        Some(Self {
            host: host.to_owned(),
            rest: rest.to_owned(),
            npm,
        })
    }

    fn url(&self) -> String {
        format!("https://{}/{}", self.host, self.rest)
    }

    /// What one previewed address allows to be downloaded: the whole package version for an npm address (its files
    /// import one another), esm.sh as a whole (its modules import other packages), a cdnjs library version; only an
    /// exact version opens a scope. The Tailwind Play CDN is one script that Tailwind keeps on its major version and
    /// pages write without one: its host is a scope, since there is no shipped copy to fall back on.
    fn scope(&self) -> Option<String> {
        if let Some((name, version)) = &self.npm {
            if !is_exact(version) {
                return None;
            }
            let npm = if self.host == "cdn.jsdelivr.net" { "npm/" } else { "" };
            return Some(format!("{}/{npm}{name}@{version}/", self.host));
        }
        match self.host.as_str() {
            "esm.sh" => Some("esm.sh/".to_owned()),
            "cdn.tailwindcss.com" => Some("cdn.tailwindcss.com/".to_owned()),
            "cdnjs.cloudflare.com" => {
                let parts: Vec<&str> = self.rest.split('/').collect();
                (parts.len() >= 5 && parts[0] == "ajax" && parts[1] == "libs" && is_exact(parts[3]))
                    .then(|| format!("{}/ajax/libs/{}/{}/", self.host, parts[2], parts[3]))
            }
            _ => None,
        }
    }
}

/// `name[@version][/file]` or `@scope/name[@version][/file]`: the name and the version (empty when none).
fn split_package(path: &str) -> Option<(String, String)> {
    let (scope, path) = match path.strip_prefix('@') {
        Some(scoped) => {
            let (scope, rest) = scoped.split_once('/')?;
            if scope.is_empty() {
                return None;
            }
            (format!("@{scope}/"), rest)
        }
        None => (String::new(), path),
    };
    let head = path.split('/').next().unwrap_or("");
    let (name, version) = head.split_once('@').unwrap_or((head, ""));
    (!name.is_empty()).then(|| (format!("{scope}{name}"), version.to_owned()))
}

/// Whether `version` names one release, the only kind ever downloaded: a range or a tag could change under a page.
fn is_exact(version: &str) -> bool {
    EXACT_VERSION.is_match(version)
}

/// The content type of a library file named `name` (by its extension first, then by what the CDN said); `None` when it
/// is no library file. Never HTML nor SVG: opened by itself, a document could run script on the host's origin.
fn library_type(name: &str, upstream: &str) -> Option<String> {
    let path = name.split('?').next().unwrap_or("");
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    let known = match extension.as_str() {
        "js" | "mjs" | "cjs" => Some("text/javascript; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "json" | "map" => Some("application/json"),
        "wasm" => Some("application/wasm"),
        "woff2" => Some("font/woff2"),
        "woff" => Some("font/woff"),
        "ttf" => Some("font/ttf"),
        "otf" => Some("font/otf"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    };
    if let Some(known) = known {
        return Some(known.to_owned());
    }
    // No extension worth reading (esm.sh's `/react@18.3.1`, a `+esm` build): what the CDN said.
    let media = upstream.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match media.as_str() {
        "text/javascript" | "application/javascript" => Some("text/javascript; charset=utf-8".to_owned()),
        "text/css" => Some("text/css; charset=utf-8".to_owned()),
        "application/json" | "application/wasm" | "image/png" | "image/gif" | "image/jpeg" | "image/webp" => {
            Some(media)
        }
        _ if media.starts_with("font/") => Some(media),
        _ => None,
    }
}

/// A JavaScript or CSS file served for `host`, its own CDN addresses (and for the hosts that write them, its
/// root-relative imports) pointed at `base`.
fn rewrite_served(body: Vec<u8>, host: &str, content_type: &str, base: &str) -> Vec<u8> {
    let text_like = content_type.starts_with("text/") || content_type.contains("json");
    if !text_like {
        return body;
    }
    let Ok(text) = String::from_utf8(body) else {
        return Vec::new();
    };
    let mut text = rewrite_library_urls(&text, base);
    if host == "esm.sh" || host == "cdn.jsdelivr.net" {
        text = ROOT_RELATIVE_IMPORT
            .replace_all(&text, format!("${{1}}{base}/{host}/${{2}}").as_str())
            .into_owned();
    }
    text.into_bytes()
}

/// A library file ready to send.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct LibraryFile {
    /// Its bytes, its CDN addresses pointed at the host.
    pub body: Vec<u8>,
    /// Its content type.
    pub content_type: String,
    /// Where it came from: `cache` or `download`.
    pub source: &'static str,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    url: String,
    file: String,
    size: u64,
    content_type: String,
    sha256: String,
    fetched: u64,
    last_used: u64,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// The exact versions downloaded, one file per address, bounded in size and age. Its index is the only record of what
/// it holds: a file the index does not name is removed when it opens.
struct Cache {
    dir: PathBuf,
    entries: HashMap<String, Entry>,
}

impl Cache {
    fn open(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let listed: Vec<Entry> = std::fs::read_to_string(dir.join(INDEX))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut cache = Self {
            dir: dir.to_owned(),
            entries: listed
                .into_iter()
                .filter(|entry| entry.file.len() == 64 && entry.file.chars().all(|c| c.is_ascii_hexdigit()))
                .map(|entry| (entry.url.clone(), entry))
                .collect(),
        };
        cache.prune();
        if let Ok(items) = std::fs::read_dir(dir) {
            for item in items.flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                let known = name == INDEX || cache.entries.values().any(|entry| entry.file == name);
                if !known && !name.starts_with('.') && item.path().is_file() {
                    let _ = std::fs::remove_file(item.path());
                }
            }
        }
        cache.save();
        cache
    }

    /// The cached file of `url`, its content checked; marks it used.
    fn get(&mut self, url: &str) -> Option<(Vec<u8>, String)> {
        let entry = self.entries.get(url)?.clone();
        let body = std::fs::read(self.dir.join(&entry.file)).ok();
        let Some(body) = body.filter(|body| sha256_hex(body) == entry.sha256) else {
            // Gone or damaged: forgotten, and downloaded again when a page allows it.
            self.remove(url);
            self.save();
            return None;
        };
        // A day's precision is enough for the age: the index is not rewritten for every file of every page load.
        let now = now();
        if now.saturating_sub(entry.last_used) > 60 * 60
            && let Some(kept) = self.entries.get_mut(url)
        {
            kept.last_used = now;
            self.save();
        }
        Some((body, entry.content_type))
    }

    fn put(&mut self, url: &str, body: &[u8], content_type: &str) {
        let file = sha256_hex(url.as_bytes());
        if write_atomic(&self.dir.join(&file), body).is_err() {
            return;
        }
        let now = now();
        self.entries.insert(
            url.to_owned(),
            Entry {
                url: url.to_owned(),
                file,
                size: body.len() as u64,
                content_type: content_type.to_owned(),
                sha256: sha256_hex(body),
                fetched: now,
                last_used: now,
            },
        );
        self.prune();
        self.save();
    }

    fn prune(&mut self) {
        let now = now();
        let old: Vec<String> = self
            .entries
            .values()
            .filter(|entry| now.saturating_sub(entry.last_used) > MAX_UNUSED_SECONDS)
            .map(|entry| entry.url.clone())
            .collect();
        for url in old {
            self.remove(&url);
        }
        let mut by_use: Vec<(u64, String, u64)> = self
            .entries
            .values()
            .map(|entry| (entry.last_used, entry.url.clone(), entry.size))
            .collect();
        by_use.sort();
        let mut total: u64 = by_use.iter().map(|(_, _, size)| size).sum();
        for (_, url, size) in by_use {
            if total <= MAX_CACHE_BYTES {
                break;
            }
            total -= size;
            self.remove(&url);
        }
    }

    fn remove(&mut self, url: &str) {
        if let Some(entry) = self.entries.remove(url) {
            let _ = std::fs::remove_file(self.dir.join(entry.file));
        }
    }

    fn save(&self) {
        let mut list: Vec<&Entry> = self.entries.values().collect();
        list.sort_by(|a, b| a.url.cmp(&b.url));
        if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
            let _ = write_atomic(&self.dir.join(INDEX), &bytes);
        }
    }
}

/// The host's libraries: what previewed pages allow to be downloaded, and the cache.
pub(crate) struct Libraries {
    dir: PathBuf,
    /// Download scopes, until when they are open.
    scopes: Mutex<HashMap<String, Instant>>,
    /// Opened at first use.
    cache: Arc<Mutex<Option<Cache>>>,
    /// One download at a time per address.
    flights: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Libraries {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            scopes: Mutex::default(),
            cache: Arc::default(),
            flights: Mutex::default(),
        }
    }

    fn may_download(&self, spec: &Spec) -> bool {
        let key = format!("{}/{}", spec.host, spec.rest);
        let now = Instant::now();
        lock(&self.scopes)
            .iter()
            .any(|(scope, until)| now < *until && key.starts_with(scope.as_str()))
    }

    async fn cached(&self, url: String) -> Option<(Vec<u8>, String)> {
        let (cache, dir) = (Arc::clone(&self.cache), self.dir.clone());
        tokio::task::spawn_blocking(move || {
            let mut cache = lock(&cache);
            cache.get_or_insert_with(|| Cache::open(&dir)).get(&url)
        })
        .await
        .ok()
        .flatten()
    }

    async fn keep(&self, url: String, body: Vec<u8>, content_type: String) {
        let (cache, dir) = (Arc::clone(&self.cache), self.dir.clone());
        let _ = tokio::task::spawn_blocking(move || {
            let mut cache = lock(&cache);
            cache
                .get_or_insert_with(|| Cache::open(&dir))
                .put(&url, &body, &content_type);
        })
        .await;
    }
}

/// Whether a download may go on to `url`: HTTPS, on one of the CDNs.
fn redirect_allowed(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(|host| LIBRARY_HOSTS.contains(&host))
}

/// Downloads `spec` (from `origin/<host>/<rest>` when an origin stands for the CDNs): the body and its type.
async fn download(client: &EgressClient, spec: &Spec, origin: Option<&str>) -> Option<(Vec<u8>, String)> {
    let mut url = match origin {
        Some(origin) => format!("{}/{}/{}", origin.trim_end_matches('/'), spec.host, spec.rest),
        None => spec.url(),
    };
    for _ in 0..=MAX_REDIRECTS {
        let mut response = client.get(&url).timeout(DOWNLOAD_FOR).send().await.ok()?;
        let status = response.status();
        if status.is_redirection() && origin.is_none() {
            let location = response.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
            let next = response.url().join(location).ok()?;
            if !redirect_allowed(&next) {
                return None;
            }
            url = next.to_string();
            continue;
        }
        if status != reqwest::StatusCode::OK {
            return None;
        }
        let upstream = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let content_type = library_type(response.url().path(), &upstream)?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_FILE_BYTES {
                return None;
            }
        }
        return Some((body, content_type));
    }
    None
}

impl Host {
    /// Records the libraries a page the app previews names, so that their missing exact versions may be downloaded for
    /// 30 minutes. Only the app's own previews (with the token) call it: an address typed by anything else on the
    /// machine never makes the host download.
    pub fn allow_page_libraries(&self, html: &str) {
        let now = Instant::now();
        let mut scopes = lock(&self.libraries.scopes);
        scopes.retain(|_, until| now < *until);
        for caps in CDN_URL.captures_iter(html) {
            let rest = caps.get(2).map_or("", |m| m.as_str());
            let Some(spec) = Spec::parse(&format!("{}{rest}", &caps[1])) else {
                continue;
            };
            if let Some(scope) = spec.scope() {
                scopes.insert(scope, now + SCOPE_FOR);
            }
        }
    }

    /// The library file `target` names (`<cdn host>/<path>[?query]`, as written after the library route), its own CDN
    /// addresses pointed at `base` (the route as the page reaches it, without a trailing slash): from the cache, else
    /// downloaded when a previewed page allowed it. `None` for anything else.
    pub async fn library_file(&self, target: &str, base: &str) -> Option<LibraryFile> {
        let spec = Spec::parse(target)?;
        let url = spec.url();
        let found = match self.libraries.cached(url.clone()).await {
            Some((body, content_type)) => Some((body, content_type, "cache")),
            None if self.libraries.may_download(&spec) => {
                let flight = Arc::clone(lock(&self.libraries.flights).entry(url.clone()).or_default());
                let _alone = flight.lock().await;
                // Someone else may have just downloaded it.
                if let Some((body, content_type)) = self.libraries.cached(url.clone()).await {
                    Some((body, content_type, "cache"))
                } else {
                    let client = match &self.library_origin {
                        Some(_) => EgressClient::new(self.egress(), DOWNLOAD_FOR).ok()?,
                        None => EgressClient::public_only(self.egress(), DOWNLOAD_FOR)
                            .and_then(|client| client.without_redirects())
                            .ok()?,
                    };
                    let downloaded = download(&client, &spec, self.library_origin.as_deref()).await;
                    lock(&self.libraries.flights).remove(&url);
                    let (body, content_type) = downloaded?;
                    self.libraries.keep(url, body.clone(), content_type.clone()).await;
                    Some((body, content_type, "download"))
                }
            }
            None => None,
        };
        let (body, content_type, source) = found?;
        Some(LibraryFile {
            body: rewrite_served(body, &spec.host, &content_type, base),
            content_type,
            source,
        })
    }

    /// Downloads the CDNs' files from `origin/<cdn host>/<path>` instead of the CDNs themselves (no redirect followed):
    /// for tests.
    #[must_use]
    pub fn with_library_origin(mut self, origin: impl Into<String>) -> Self {
        self.library_origin = Some(origin.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://127.0.0.1:9/api/v1/artifacts/lib";

    #[test]
    fn cdn_addresses_are_pointed_at_the_host_and_others_left() {
        let page = r#"<script src="https://cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/chart.umd.min.js"></script>
<script src="//unpkg.com/react@18.3.1"></script><link href='https://cdn.tailwindcss.com'>
<script src="https://example.com/x.js"></script>import("https://esm.sh/three@0.160.0?bundle")"#;
        let out = rewrite_library_urls(page, BASE);
        assert!(out.contains(&format!(
            "{BASE}/cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/chart.umd.min.js\""
        )));
        assert!(out.contains(&format!("{BASE}/unpkg.com/react@18.3.1\"")));
        assert!(out.contains(&format!("{BASE}/cdn.tailwindcss.com/'")));
        assert!(out.contains(&format!("{BASE}/esm.sh/three@0.160.0?bundle\"")));
        assert!(out.contains("https://example.com/x.js"), "not a CDN of the list");
    }

    #[test]
    fn only_an_exact_version_opens_a_scope() {
        let scope = |target: &str| Spec::parse(target).and_then(|spec| spec.scope());
        assert_eq!(
            scope("cdn.jsdelivr.net/npm/chart.js@4.4.1/dist/chart.umd.min.js").as_deref(),
            Some("cdn.jsdelivr.net/npm/chart.js@4.4.1/")
        );
        assert_eq!(
            scope("unpkg.com/@babel/standalone@7.24.0/babel.min.js").as_deref(),
            Some("unpkg.com/@babel/standalone@7.24.0/")
        );
        assert_eq!(
            scope("cdnjs.cloudflare.com/ajax/libs/d3/7.8.5/d3.min.js").as_deref(),
            Some("cdnjs.cloudflare.com/ajax/libs/d3/7.8.5/")
        );
        assert_eq!(scope("esm.sh/react@18").as_deref(), Some("esm.sh/"));
        assert_eq!(scope("cdn.tailwindcss.com/").as_deref(), Some("cdn.tailwindcss.com/"));
        for open in [
            "cdn.jsdelivr.net/npm/chart.js@4/x.js",
            "unpkg.com/react@latest",
            "unpkg.com/react",
            "cdn.jsdelivr.net/gh/a/b/x.js",
        ] {
            assert_eq!(scope(open), None, "{open}");
        }
        for refused in [
            "evil.com/x.js",
            "unpkg.com/react@18.3.1/../../etc",
            "cdn.jsdelivr.net/npm/@/x",
        ] {
            assert_eq!(Spec::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn only_library_kinds_are_served() {
        assert_eq!(
            library_type("/npm/x@1.0.0/a.mjs", "text/html").as_deref(),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(
            library_type("/react@18.3.1", "application/javascript; charset=utf-8").as_deref(),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(library_type("/f.woff2", "").as_deref(), Some("font/woff2"));
        for refused in [
            ("/logo.svg", "image/svg+xml"),
            ("/index.html", "text/html"),
            ("/x", "text/html"),
            ("/x.exe", ""),
        ] {
            assert_eq!(library_type(refused.0, refused.1), None, "{refused:?}");
        }
    }

    #[test]
    fn a_served_module_has_its_cdn_and_root_relative_imports_pointed_here() {
        let module = br#"import a from "/npm/react@18.3.1/+esm";export * from '/v135/scheduler@0.23.0/es2022/scheduler.mjs';import("https://esm.sh/x@1.0.0");const u="/not/an/import";"#;
        let jsdelivr = String::from_utf8(rewrite_served(
            module.to_vec(),
            "cdn.jsdelivr.net",
            "text/javascript; charset=utf-8",
            BASE,
        ))
        .unwrap();
        assert!(
            jsdelivr.contains(&format!("from \"{BASE}/cdn.jsdelivr.net/npm/react@18.3.1/+esm\"")),
            "{jsdelivr}"
        );
        assert!(
            jsdelivr.contains(&format!("from '{BASE}/cdn.jsdelivr.net/v135/")),
            "{jsdelivr}"
        );
        assert!(
            jsdelivr.contains(&format!("import(\"{BASE}/esm.sh/x@1.0.0\")")),
            "{jsdelivr}"
        );
        assert!(jsdelivr.contains("const u=\"/not/an/import\""), "{jsdelivr}");
        let unpkg = String::from_utf8(rewrite_served(module.to_vec(), "unpkg.com", "text/javascript", BASE)).unwrap();
        assert!(
            unpkg.contains("from \"/npm/react@18.3.1/+esm\""),
            "unpkg writes none: {unpkg}"
        );
        let font = vec![0, 159, 146, 150];
        assert_eq!(rewrite_served(font.clone(), "unpkg.com", "font/woff2", BASE), font);
    }

    #[test]
    fn a_redirect_stays_on_the_cdns_over_https() {
        let url = |text: &str| reqwest::Url::parse(text).unwrap();
        assert!(redirect_allowed(&url("https://cdn.jsdelivr.net/npm/x@1.0.0/a.js")));
        assert!(!redirect_allowed(&url("http://cdn.jsdelivr.net/npm/x@1.0.0/a.js")));
        assert!(!redirect_allowed(&url("https://evil.example/a.js")));
    }

    #[test]
    fn the_cache_checks_what_it_serves_keeps_its_bounds_and_drops_strays() {
        let dir = tempfile::tempdir().unwrap();
        let mut cache = Cache::open(dir.path());
        cache.put("https://unpkg.com/a@1.0.0/a.js", b"a()", "text/javascript");
        assert_eq!(cache.get("https://unpkg.com/a@1.0.0/a.js").unwrap().0, b"a()");
        let file = dir.path().join(sha256_hex(b"https://unpkg.com/a@1.0.0/a.js"));
        std::fs::write(&file, b"damaged").unwrap();
        assert!(
            cache.get("https://unpkg.com/a@1.0.0/a.js").is_none(),
            "a damaged file is not served"
        );
        assert!(!file.exists());

        cache.put("https://unpkg.com/b@1.0.0/b.js", b"b()", "text/javascript");
        std::fs::write(dir.path().join("stray"), b"x").unwrap();
        let mut reopened = Cache::open(dir.path());
        assert!(
            !dir.path().join("stray").exists(),
            "a file the index does not name goes"
        );
        assert_eq!(
            reopened.get("https://unpkg.com/b@1.0.0/b.js").unwrap().0,
            b"b()",
            "kept across opens"
        );

        let mut old = reopened.entries.get("https://unpkg.com/b@1.0.0/b.js").unwrap().clone();
        old.last_used = now().saturating_sub(MAX_UNUSED_SECONDS + 10);
        reopened.entries.insert(old.url.clone(), old);
        reopened.prune();
        assert!(reopened.entries.is_empty(), "unused for too long");
    }
}
