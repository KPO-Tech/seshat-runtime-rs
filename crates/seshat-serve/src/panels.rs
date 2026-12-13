//! The routes of the chat's side panels (14.9d1): a file the agent showed, an HTML page previewed, a sub-agent stopped,
//! the git state of a folder, its changes since the last commit (25.1), and the long jobs the host does not have yet.
//!
//! A previewed page is served without the token (an `<iframe>` cannot send one: its random id is the capability) and
//! with its own policy: no network, no framing, no forms, no origin of its own.

// A handler's early return is a whole response; boxing it would only hide that.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Query, RawQuery, State};
use axum::http::header::{
    ACCEPT_RANGES, ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    HOST, RANGE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_loop::session::SessionId;
use seshat_host::CancellationToken;

use crate::app::{Shared, core_error, error};

/// How long a previewed page can be loaded.
const PREVIEW_FOR: Duration = Duration::from_mins(30);
/// The largest page previewed.
const MAX_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
/// The most pages kept at once: past it, the oldest goes.
const MAX_PREVIEWS: usize = 64;
/// The largest file of a session served.
const MAX_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;
/// How long the git state may take.
const GIT_FOR: Duration = Duration::from_secs(5);

/// The routes that need the token.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/sessions/{id}/artifact", get(artifact))
        // The page as JSON: its escapes can make it up to six times longer (`<`); the page itself is measured.
        .route(
            "/artifacts/preview",
            post(preview_create).layer(DefaultBodyLimit::max(MAX_PREVIEW_BYTES * 6)),
        )
        .route("/subagents/{id}/cancel", post(cancel_subagent))
        .route("/git/state", post(git_state))
        .route("/files/changes", post(folder_changes))
        .route("/files/diff", post(file_changes))
}

/// The routes a page reaches without the token.
pub(crate) fn open_routes() -> Router<Shared> {
    Router::new()
        .route("/artifacts/preview/{id}", get(preview_get))
        .route("/artifacts/lib/{*target}", get(library))
}

/// `GET /artifacts/lib/<cdn host>/<path>`: a CDN file a previewed page loads, rewritten to point here. No token (a
/// `<script src>` and a module import cannot send one); only ever library files. The page has no origin, so its modules
/// and fonts come as CORS requests from `null` and need the wildcard; the sandbox keeps a file opened by itself from
/// running as a document of this origin.
async fn library(
    State(app): State<Shared>,
    Path(target): Path<String>,
    RawQuery(query): RawQuery,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let target = match query {
        Some(query) => format!("{target}?{query}"),
        None => target,
    };
    let Some(file) = app.host.library_file(&target, &library_base(&headers)).await else {
        return error(
            StatusCode::NOT_FOUND,
            "this library file is not cached, and no previewed page allowed downloading it",
        );
    };
    let length = file.body.len();
    let mut response = if method == Method::HEAD {
        ().into_response()
    } else {
        file.body.into_response()
    };
    let out = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&file.content_type) {
        out.insert(CONTENT_TYPE, value);
    }
    if method == Method::HEAD {
        out.insert(axum::http::header::CONTENT_LENGTH, HeaderValue::from(length));
    }
    out.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    out.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    out.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    out.insert(CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
    out.insert(
        axum::http::HeaderName::from_static("x-seshat-library-source"),
        HeaderValue::from_static(file.source),
    );
    response
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each update is one insert or remove: a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- the long jobs ----

// ---- sub-agents ----

async fn cancel_subagent(State(app): State<Shared>, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    let session = body["session_id"].as_str().unwrap_or("").trim();
    if session.is_empty() {
        return error(StatusCode::BAD_REQUEST, "`session_id` is required");
    }
    if app.host.cancel_subagent(&SessionId::new(session), id.trim()) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        error(
            StatusCode::NOT_FOUND,
            format!("no sub-agent `{id}` is running in this session"),
        )
    }
}

// ---- a file the agent showed ----

#[derive(Deserialize)]
struct ArtifactQuery {
    #[serde(default)]
    path: String,
}

/// The file `requested` names, relative to one of `roots` or absolute inside one, once links are followed; `None`
/// when it is outside them all or is not a plain file.
fn resolve_artifact(roots: &[PathBuf], requested: &str) -> Option<PathBuf> {
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    let requested = FsPath::new(requested);
    roots.iter().find_map(|root| {
        let root = std::fs::canonicalize(root).ok()?;
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            root.join(requested)
        };
        let file = std::fs::canonicalize(candidate).ok()?;
        (file.starts_with(&root) && file.is_file()).then_some(file)
    })
}

/// The part of a file of `size` bytes a `Range` header asks for, as `(start, end)` included; `None` for the whole
/// file (no header, several ranges, or one this does not read), `Err` when it lies outside the file.
fn byte_range(header: Option<&HeaderValue>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(spec) = header
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().strip_prefix("bytes="))
    else {
        return Ok(None);
    };
    if spec.contains(',') {
        return Ok(None);
    }
    let Some((first, last)) = spec.split_once('-') else {
        return Ok(None);
    };
    let (first, last) = (first.trim(), last.trim());
    let range = match (first.parse::<u64>(), last.parse::<u64>()) {
        (Ok(start), Ok(end)) if start <= end => (start, end.min(size.saturating_sub(1))),
        (Ok(start), Err(_)) if last.is_empty() => (start, size.saturating_sub(1)),
        (Err(_), Ok(suffix)) if first.is_empty() && suffix > 0 => (size.saturating_sub(suffix), size.saturating_sub(1)),
        _ => return Ok(None),
    };
    if size == 0 || range.0 >= size {
        return Err(());
    }
    Ok(Some(range))
}

async fn artifact(
    State(app): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<ArtifactQuery>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let session = SessionId::new(id);
    match app.host.sessions().meta(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(StatusCode::NOT_FOUND, "session not found"),
        Err(failure) => return core_error(&failure),
    }
    let roots = match app.host.session_folders(&session).await {
        Ok(roots) => roots,
        Err(failure) => return core_error(&failure),
    };
    let requested = query.path.clone();
    let found = tokio::task::spawn_blocking(move || {
        let file = resolve_artifact(&roots, &requested)?;
        let size = std::fs::metadata(&file).ok()?.len();
        Some((file, size))
    })
    .await
    .ok()
    .flatten();
    let Some((file, size)) = found else {
        return error(StatusCode::NOT_FOUND, "the file is not in the folders of this session");
    };
    let Ok(range) = byte_range(headers.get(RANGE), size) else {
        let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
            response.headers_mut().insert(CONTENT_RANGE, value);
        }
        return response;
    };
    let (start, end) = range.unwrap_or((0, size.saturating_sub(1)));
    let length = if size == 0 { 0 } else { end - start + 1 };
    if length > MAX_ARTIFACT_BYTES {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "the file is larger than {} MB: ask for a part of it",
                MAX_ARTIFACT_BYTES >> 20
            ),
        );
    }
    let body = if method == Method::HEAD {
        Vec::new()
    } else {
        match read_part(file.clone(), start, length).await {
            Some(body) => body,
            None => return error(StatusCode::NOT_FOUND, "the file could not be read"),
        }
    };
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut response = body.into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static(crate::files::content_type(&name)),
    );
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, max-age=60"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    // Read by the app's own code, never opened as a page of this origin: an HTML or SVG file opened by itself runs
    // nothing.
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    if method == Method::HEAD {
        headers.insert(axum::http::header::CONTENT_LENGTH, HeaderValue::from(length));
    }
    if range.is_some() {
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
        if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
            response.headers_mut().insert(CONTENT_RANGE, value);
        }
    }
    response
}

/// `length` bytes of `file` from `start`.
async fn read_part(file: PathBuf, start: u64, length: u64) -> Option<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let mut handle = std::fs::File::open(file).ok()?;
        handle.seek(SeekFrom::Start(start)).ok()?;
        let mut body = Vec::with_capacity(usize::try_from(length).ok()?);
        handle.take(length).read_to_end(&mut body).ok()?;
        Some(body)
    })
    .await
    .ok()
    .flatten()
}

// ---- a previewed page ----

/// The pages previewed, by their random id.
#[derive(Default)]
pub(crate) struct Previews {
    pages: Mutex<HashMap<String, (String, Instant)>>,
}

impl Previews {
    /// Keeps `html` and returns its id.
    fn put(&self, html: String) -> String {
        let id = crate::random_token();
        let now = Instant::now();
        let mut pages = lock(&self.pages);
        pages.retain(|_, (_, made)| now.duration_since(*made) < PREVIEW_FOR);
        while pages.len() >= MAX_PREVIEWS {
            let Some(oldest) = pages
                .iter()
                .min_by_key(|(_, (_, made))| *made)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            pages.remove(&oldest);
        }
        pages.insert(id.clone(), (html, now));
        id
    }

    fn get(&self, id: &str) -> Option<String> {
        let pages = lock(&self.pages);
        let (html, made) = pages.get(id)?;
        (made.elapsed() < PREVIEW_FOR).then(|| html.clone())
    }
}

async fn preview_create(State(app): State<Shared>, Json(body): Json<Value>) -> Response {
    let html = body["html"].as_str().unwrap_or("");
    if html.trim().is_empty() {
        return error(StatusCode::BAD_REQUEST, "`html` is required");
    }
    if html.len() > MAX_PREVIEW_BYTES {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("a previewed page is at most {} MB", MAX_PREVIEW_BYTES >> 20),
        );
    }
    // Only a page the app itself asked to preview may have its missing libraries downloaded.
    app.host.allow_page_libraries(html);
    let id = app.previews.put(html.to_owned());
    (StatusCode::CREATED, Json(json!({"id": id}))).into_response()
}

/// What a previewed page may do: run its own inline code and `eval` (template compilers, in-page JSX), load the
/// libraries of `lib`, and nothing else: no network, no framing, no plugins, no forms, no `<base>`; and no origin of
/// its own, opened by itself as inside the app's frame.
fn preview_policy(lib: &str) -> String {
    format!(
        "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' {lib}; \
         style-src 'unsafe-inline' {lib}; img-src data: blob: {lib}; font-src data: {lib}; worker-src blob:; \
         connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; \
         sandbox allow-scripts;"
    )
}

/// The library route as the page reaches it, without a trailing slash: the page came from this same host, which its
/// `Host` header names.
fn library_base(headers: &HeaderMap) -> String {
    let host = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .filter(|host| {
            !host.is_empty()
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '[' | ']'))
        })
        .unwrap_or("127.0.0.1");
    format!("http://{host}/api/v1/artifacts/lib")
}

/// Runs first in a previewed page and tells the app's panel what goes wrong in it: script errors, rejected promises,
/// `console.error`, files that fail to load and what the policy blocks. It only posts to the parent frame, which checks
/// that the message comes from the page it shows and keeps it as text. At most 50 messages of 2 000 characters.
const PAGE_REPORTER: &str = concat!(
    "<script>(function(){var n=0;function send(kind,message,where){if(n>=50)return;n++;",
    "try{parent.postMessage({type:'seshat:page-problem',kind:kind,message:String(message).slice(0,2000),",
    "where:where?String(where).slice(0,500):''},'*')}catch(_){}}",
    "window.addEventListener('error',function(e){var t=e.target;if(t&&t!==window&&t.tagName){",
    "send('load','Could not load '+(t.src||t.href||('a '+t.tagName.toLowerCase())),'');return}",
    "send('error',e.message||'Error',(e.filename||'')+(e.lineno?':'+e.lineno+':'+e.colno:''))},true);",
    "window.addEventListener('unhandledrejection',function(e){var r=e.reason;",
    "send('error','Unhandled promise rejection: '+((r&&r.message)||r),'')});",
    "document.addEventListener('securitypolicyviolation',function(e){",
    "send('blocked','Blocked by the preview: '+(e.blockedURI||'inline code')+' ('+e.effectiveDirective+')','')});",
    "var ce=console.error;console.error=function(){try{send('console',Array.prototype.map.call(arguments,",
    "function(a){try{return a instanceof Error?a.message:typeof a==='object'?JSON.stringify(a):String(a)}",
    "catch(_){return String(a)}}).join(' '),'')}catch(_){}return ce.apply(console,arguments)}",
    "})();</script>",
);

/// The app's thin scrollbars, first, so that a page styling its own still wins.
const PAGE_STYLE: &str = concat!(
    "<style>::-webkit-scrollbar{width:6px;height:6px}",
    "::-webkit-scrollbar-track,::-webkit-scrollbar-corner{background:transparent}",
    "::-webkit-scrollbar-thumb{background:rgba(128,128,128,.35);border-radius:3px}",
    "::-webkit-scrollbar-thumb:hover{background:rgba(128,128,128,.6)}</style>",
);

/// Where the end of the first `<tag ...>` of `html` is, if it has one.
fn after_open_tag(lower: &str, tag: &str) -> Option<usize> {
    let open = format!("<{tag}");
    let mut from = 0;
    while let Some(found) = lower[from..].find(&open) {
        let start = from + found;
        let next = start + open.len();
        match lower.as_bytes().get(next) {
            Some(b'>') => return Some(next + 1),
            Some(c) if c.is_ascii_whitespace() => return lower[next..].find('>').map(|end| next + end + 1),
            _ => from = next,
        }
    }
    None
}

/// The page with [`PAGE_STYLE`] and [`PAGE_REPORTER`] before anything of it can run: right after `<head>`, else after
/// `<html>`, else after the doctype, else at the very start. Neither holds a line break, so its line numbers stay.
fn with_reporter(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let doctype = || {
        let skipped = lower.len() - lower.trim_start().len();
        lower[skipped..]
            .starts_with("<!doctype")
            .then(|| lower[skipped..].find('>').map(|end| skipped + end + 1))
            .flatten()
    };
    let at = after_open_tag(&lower, "head")
        .or_else(|| after_open_tag(&lower, "html"))
        .or_else(doctype)
        .unwrap_or(0);
    format!("{}{PAGE_STYLE}{PAGE_REPORTER}{}", &html[..at], &html[at..])
}

async fn preview_get(State(app): State<Shared>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let Some(html) = app.previews.get(&id) else {
        return error(StatusCode::NOT_FOUND, "the preview is not there or has expired");
    };
    let base = library_base(&headers);
    let mut response = with_reporter(&seshat_host::rewrite_library_urls(&html, &base)).into_response();
    let out = response.headers_mut();
    out.insert(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    if let Ok(policy) = HeaderValue::from_str(&preview_policy(&format!("{base}/"))) {
        out.insert(CONTENT_SECURITY_POLICY, policy);
    }
    out.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    out.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // No X-Frame-Options: being framed by the app, another origin, is the point. The id is the access control.
    response
}

// ---- git ----

/// The state of the checkout that holds `folder`, from `git status --porcelain=v2 --branch`.
fn git_status(text: &str) -> Value {
    let (mut oid, mut head, mut dirty) = ("", "", false);
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("# branch.oid ") {
            oid = value.trim();
        } else if let Some(value) = line.strip_prefix("# branch.head ") {
            head = value.trim();
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            dirty = true;
        }
    }
    let detached = head == "(detached)";
    let branch = if detached {
        oid.get(..7).unwrap_or(oid).to_owned()
    } else {
        head.to_owned()
    };
    json!({"repo": true, "branch": branch, "detached": detached, "dirty": dirty})
}

/// Reads the git state of `folder`, only reading: a cloned repository's configuration can name a program that
/// `git status` runs (`core.fsmonitor`), which is turned off, and nothing is locked for an index refresh.
async fn inspect_git(folder: &str) -> Value {
    let not_repo = json!({"repo": false});
    let path = FsPath::new(folder.trim());
    if folder.trim().is_empty() || !path.is_absolute() || !path.is_dir() {
        return not_repo;
    }
    let mut command = tokio::process::Command::new("git");
    command
        .args([
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
        ])
        .current_dir(path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        // No console window flashes for it.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match tokio::time::timeout(GIT_FOR, command.output()).await {
        Ok(Ok(output)) if output.status.success() => git_status(&String::from_utf8_lossy(&output.stdout)),
        _ => not_repo,
    }
}

async fn git_state(Json(body): Json<Value>) -> Json<Value> {
    Json(inspect_git(body["workspace_path"].as_str().unwrap_or("")).await)
}

// ---- the changes of a folder ----

#[derive(Deserialize)]
struct ChangesQuery {
    workspace_path: String,
}

#[derive(Deserialize)]
struct DiffQuery {
    workspace_path: String,
    /// The file, from the folder.
    path: String,
    /// The path it had, when renamed.
    from: Option<String>,
}

/// `POST /files/changes`: the files of a folder that differ from its last commit.
async fn folder_changes(State(app): State<Shared>, Json(query): Json<ChangesQuery>) -> Response {
    let folder = FsPath::new(&query.workspace_path);
    match app.host.folder_changes(folder, &CancellationToken::new()).await {
        Ok(changes) => Json(changes).into_response(),
        Err(failed) => core_error(&failed),
    }
}

/// `POST /files/diff`: what changed in one of them.
async fn file_changes(State(app): State<Shared>, Json(query): Json<DiffQuery>) -> Response {
    let folder = FsPath::new(&query.workspace_path);
    let from = query.from.as_deref();
    match app
        .host
        .file_changes(folder, &query.path, from, &CancellationToken::new())
        .await
    {
        Ok(changes) => Json(changes).into_response(),
        Err(failed) => core_error(&failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reporter_goes_right_after_head_else_html_else_the_doctype_else_first() {
        let added = format!("{PAGE_STYLE}{PAGE_REPORTER}");
        for (page, before) in [
            (
                "<!DOCTYPE html><html lang=en><HEAD data-x=1><title>t</title>",
                "<!DOCTYPE html><html lang=en><HEAD data-x=1>",
            ),
            ("<html><header>no head</header>", "<html>"),
            ("  <!doctype html>\n<body>hi</body>", "  <!doctype html>"),
            ("<p>bare</p>", ""),
        ] {
            let served = with_reporter(page);
            assert_eq!(served, format!("{before}{added}{}", &page[before.len()..]), "{page}");
        }
        assert!(!added.contains('\n'), "the page's line numbers stay its own");
    }

    #[test]
    fn a_range_is_read_as_a_browser_writes_it() {
        let range = |text: &str| byte_range(Some(&HeaderValue::from_str(text).unwrap()), 100);
        assert_eq!(range("bytes=0-9"), Ok(Some((0, 9))));
        assert_eq!(range("bytes=90-"), Ok(Some((90, 99))));
        assert_eq!(range("bytes=-10"), Ok(Some((90, 99))));
        assert_eq!(range("bytes=50-500"), Ok(Some((50, 99))));
        assert_eq!(range("bytes=0-1,5-6"), Ok(None), "several ranges: the whole file");
        assert_eq!(range("bytes=100-"), Err(()));
        assert_eq!(byte_range(None, 100), Ok(None));
    }

    #[test]
    fn the_git_state_is_read_from_one_status() {
        assert_eq!(
            git_status("# branch.oid 0123456789abcdef\n# branch.head dev\n"),
            json!({"repo": true, "branch": "dev", "detached": false, "dirty": false})
        );
        assert_eq!(
            git_status("# branch.oid 0123456789abcdef\n# branch.head (detached)\n? new.txt\n"),
            json!({"repo": true, "branch": "0123456", "detached": true, "dirty": true})
        );
        assert_eq!(
            git_status("# branch.oid (initial)\n# branch.head main\n"),
            json!({"repo": true, "branch": "main", "detached": false, "dirty": false}),
            "a checkout with no commit yet still names its branch"
        );
    }
}
