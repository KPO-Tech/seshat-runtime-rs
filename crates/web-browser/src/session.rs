//! The browser of each conversation: one private context, its pages kept across turns until it has been idle ten
//! minutes, is closed, or the host goes.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::{Value, json};
use seshat_agent_tools::Tool;
use seshat_core_egress::EgressClient;
use tokio::sync::broadcast;
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep};

use super::live::{BrowserWatch, PersonInput, PersonReply};
use super::page::{Context, Link, NetworkPreset, Page, Resources, Screen, Shared, SharedTab};
use super::{Browser, Busy};

/// The most pages a conversation may have open.
pub(crate) const MAX_PAGES: usize = 5;
/// How long a navigation may take.
pub(crate) const NAVIGATION: Duration = Duration::from_secs(20);
/// How long a conversation's pages are kept with no browser call.
const IDLE: Duration = Duration::from_mins(10);
/// The most tabs a page may open by one action.
const OPENED_AT_ONCE: usize = 3;
/// The most downloads a conversation lists; the oldest go first.
const DOWNLOADS: usize = 64;
/// The most pages read a conversation remembers for `browser_search_content`.
const MEMOS: usize = 20;

/// The browsers of a host's conversations: each conversation gets its own private context (cookies, storage, pages),
/// in one shared headless browser, its requests answered through `http`. Cheap to clone.
#[derive(Clone)]
pub struct BrowserSessions {
    inner: Arc<Sessions>,
}

impl std::fmt::Debug for BrowserSessions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserSessions")
            .field("browser", &self.inner.browser)
            .finish_non_exhaustive()
    }
}

impl BrowserSessions {
    /// The conversations' browsers, in `browser`, every request answered through `http` (a client that reaches public
    /// addresses only, for addresses a model chose: [`EgressClient::public_only`]).
    #[must_use]
    pub fn new(browser: Browser, http: EgressClient) -> Self {
        Self {
            inner: Arc::new(Sessions {
                browser,
                http,
                starts: Mutex::new(Starts {
                    downloads: std::env::temp_dir().join("seshat-downloads"),
                    preset: NetworkPreset::Default,
                }),
                conversations: Mutex::default(),
                reaping: AtomicBool::new(false),
            }),
        }
    }

    /// Puts each conversation's downloads in a folder of its own under `folder` (by default under the temporary
    /// folder). Given before the first tools are made; later it changes nothing.
    #[must_use]
    pub fn with_downloads(self, folder: impl Into<PathBuf>) -> Self {
        self.set_downloads(folder);
        self
    }

    /// Puts the downloads of the conversations started from now on under `folder`; a conversation already started
    /// keeps its folder.
    pub fn set_downloads(&self, folder: impl Into<PathBuf>) {
        self.inner.starts().downloads = folder.into();
    }

    /// What the pages of the conversations started from now on load (by default [`NetworkPreset::Default`]); a
    /// conversation already started keeps its policy, which its tools may change.
    pub fn set_network_preset(&self, preset: NetworkPreset) {
        self.inner.starts().preset = preset;
    }

    /// The `browser_*` tools of one conversation (its id is any text the host keeps for it). Building them opens
    /// nothing: the browser starts at the first page.
    #[must_use]
    pub fn tools(&self, conversation: &str) -> Vec<Arc<dyn Tool>> {
        super::tools::all(&Arc::clone(&self.inner), conversation)
    }

    /// The browser the conversations' pages run in.
    #[must_use]
    pub fn browser(&self) -> &Browser {
        &self.inner.browser
    }

    /// Follows a conversation's browser for a person: its pages and the active one's frames (14.10b3). It opens
    /// nothing: until the agent opens a page, the view is empty.
    #[must_use]
    pub fn watch(&self, conversation: &str) -> BrowserWatch {
        BrowserWatch::new(&self.inner, conversation)
    }

    /// Carries out the person's input in a conversation's active page (or chooses the active page, or opens a new
    /// one). Once the person has acted on a page, the agent's next action on it is refused until it takes a snapshot.
    ///
    /// # Errors
    ///
    /// When the conversation has no page (except to open one), the agent holds the pages for more than a few seconds,
    /// an address is not allowed, a key is unknown, the conversation has as many pages as it may, or the browser
    /// refuses the input.
    pub async fn act(&self, conversation: &str, input: PersonInput) -> Result<Option<PersonReply>, String> {
        super::live::act(&self.inner, conversation, input).await
    }

    /// Closes a conversation's pages and its context.
    pub async fn close(&self, conversation: &str) {
        let found = self.inner.lock().remove(conversation);
        if let Some(found) = found {
            found.state.lock().await.close_all().await;
        }
    }
}

pub(crate) struct Sessions {
    pub(crate) browser: Browser,
    pub(crate) http: EgressClient,
    starts: Mutex<Starts>,
    conversations: Mutex<HashMap<String, Arc<Conversation>>>,
    reaping: AtomicBool,
}

/// What a conversation starts with.
struct Starts {
    /// The downloads folder: the conversation's own under it, or this one for a profile's own context.
    downloads: PathBuf,
    preset: NetworkPreset,
}

impl Sessions {
    fn starts(&self) -> std::sync::MutexGuard<'_, Starts> {
        self.starts.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Conversation>>> {
        self.conversations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The conversation's browser if it has one, without making it.
    pub(crate) fn existing(&self, key: &str) -> Option<Arc<Conversation>> {
        self.lock().get(key).cloned()
    }

    /// The conversation's browser, made on first use, and marked as used now.
    pub(crate) fn conversation(self: &Arc<Self>, key: &str) -> Arc<Conversation> {
        if !self.reaping.swap(true, Ordering::SeqCst) {
            spawn_reaper(Arc::downgrade(self));
        }
        let conversation = Arc::clone(self.lock().entry(key.to_owned()).or_insert_with(|| {
            // The profile's own context has one downloads folder; private ones have one each.
            let starts = self.starts();
            let folder = if self.browser.lasts() {
                starts.downloads.clone()
            } else {
                starts.downloads.join(safe_name(key, "conversation"))
            };
            Arc::new(Conversation::new(folder, starts.preset.into()))
        }));
        conversation.touch();
        conversation
    }
}

/// Every minute, closes the pages of the conversations idle for [`IDLE`]; ends with the [`BrowserSessions`].
fn spawn_reaper(sessions: Weak<Sessions>) {
    tokio::spawn(async move {
        loop {
            sleep(Duration::from_mins(1)).await;
            let Some(sessions) = sessions.upgrade() else { return };
            let idle: Vec<Arc<Conversation>> = {
                let mut conversations = sessions.lock();
                let keys: Vec<String> = conversations
                    .iter()
                    .filter(|(_, conversation)| conversation.idle_for() >= IDLE)
                    .map(|(key, _)| key.clone())
                    .collect();
                keys.iter().filter_map(|key| conversations.remove(key)).collect()
            };
            for conversation in idle {
                conversation.state.lock().await.close_all().await;
            }
        }
    });
}

/// One conversation's browser.
pub(crate) struct Conversation {
    pub(crate) state: tokio::sync::Mutex<State>,
    /// What the person allowed for the conversation: a kind of action on a site (see `gate`).
    pub(crate) trusted: super::gate::Trusted,
    last: Mutex<Instant>,
    /// The screen of the active page, kept by [`State`] each time the pages change. The agent holds the pages for as long as
    /// a tool call runs (a page that never goes quiet keeps it for many seconds), and the person's pointer, wheel and keys
    /// must not wait for that: they act on this screen instead.
    screen: Arc<Mutex<Option<Screen>>>,
}

impl Conversation {
    fn new(downloads: PathBuf, resources: Resources) -> Self {
        let screen = Arc::new(Mutex::new(None));
        Self {
            state: tokio::sync::Mutex::new(State::new(downloads, resources, Arc::clone(&screen))),
            trusted: super::gate::Trusted::default(),
            last: Mutex::new(Instant::now()),
            screen,
        }
    }

    /// The screen of the active page, as the state last kept it.
    pub(crate) fn last_screen(&self) -> Option<Screen> {
        self.screen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn touch(&self) {
        *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .elapsed()
    }
}

/// The open context, the browser kept running for it, and the task that follows its downloads.
struct Opened {
    context: Context,
    _busy: Busy,
    /// None for Firefox, whose downloads come with 14.10c2.
    watcher: Option<AbortHandle>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        if let Some(watcher) = &self.watcher {
            watcher.abort();
        }
    }
}

/// A name safe for a file: letters, digits, `.`, `-`, `_` and spaces kept, the rest `_`; `fallback` when nothing is
/// left.
pub(crate) fn safe_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_owned();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

/// A free name in `folder` for `name`: itself, else `name (2)`, `name (3)`...
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..1000)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

/// A conversation's downloads, as `browser_list_downloads` shows them.
pub(crate) type Downloads = Arc<Mutex<VecDeque<Value>>>;

/// Where a Firefox page notes its downloads (`DevTools` says them to the browser, `BiDi` to the page): the conversation's
/// list, and its pages' ids by browsing context.
#[derive(Clone)]
pub(crate) struct Listing {
    pub(crate) downloads: Downloads,
    pub(crate) pages: Arc<Mutex<HashMap<String, String>>>,
    /// The context's own books, for the downloads its network handed back (see [`Shared::expect_download`]).
    pub(crate) shared: Shared,
}

impl Listing {
    /// A download that begins in the page `context` (`browsingContext.downloadWillBegin`).
    pub(crate) fn begins(&self, context: &str, params: &Value) {
        let Some(page) = self
            .pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(context)
            .cloned()
        else {
            return;
        };
        self.shared.download_began();
        let mut list = self.downloads.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if list.len() >= DOWNLOADS {
            list.pop_front();
        }
        list.push_back(json!({
            "guid": params["download"].as_str().unwrap_or(""),
            "page_id": page,
            "url": params["url"].as_str().unwrap_or("").chars().take(300).collect::<String>(),
            "file": safe_name(params["suggestedFilename"].as_str().unwrap_or(""), "download"),
            "state": "in_progress",
            "received_bytes": 0,
        }));
    }

    /// A download that ended (`browsingContext.downloadEnd`): the browser named the file itself.
    pub(crate) fn ends(&self, params: &Value) {
        let mut list = self.downloads.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let guid = params["download"].as_str().unwrap_or("");
        let Some(entry) = list.iter_mut().find(|entry| entry["guid"] == guid) else {
            return;
        };
        match (params["status"].as_str(), params["filepath"].as_str()) {
            (Some("complete"), Some(path)) => {
                let path = PathBuf::from(path);
                if let Some(name) = path.file_name() {
                    entry["file"] = json!(name.to_string_lossy());
                }
                if let Ok(meta) = std::fs::metadata(&path) {
                    entry["received_bytes"] = json!(meta.len());
                    entry["total_bytes"] = json!(meta.len());
                }
                entry["state"] = json!("completed");
                entry["path"] = json!(path.display().to_string());
            }
            _ => entry["state"] = json!("canceled"),
        }
    }
}

/// Follows the browser's download events for the pages of one conversation (`pages`: a page's browser id to its id):
/// a download begins, progresses, ends; once complete it is renamed from the browser's id to the name the site gave.
async fn watch_downloads(
    mut events: broadcast::Receiver<(String, Value)>,
    pages: Arc<Mutex<HashMap<String, String>>>,
    downloads: Downloads,
    folder: PathBuf,
    shared: Shared,
) {
    loop {
        let (method, params) = match events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let guid = params["guid"].as_str().unwrap_or("").to_owned();
        match method.as_str() {
            "Browser.downloadWillBegin" => {
                let frame = params["frameId"].as_str().unwrap_or("");
                let Some(page) = pages
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(frame)
                    .cloned()
                else {
                    continue; // Another conversation's.
                };
                // The download the pages' network handed back is announced: it is no longer expected.
                shared.download_began();
                let mut list = downloads.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if list.len() >= DOWNLOADS {
                    list.pop_front();
                }
                list.push_back(json!({
                    "guid": guid,
                    "page_id": page,
                    "url": params["url"].as_str().unwrap_or("").chars().take(300).collect::<String>(),
                    "file": safe_name(params["suggestedFilename"].as_str().unwrap_or(""), "download"),
                    "state": "in_progress",
                    "received_bytes": 0,
                }));
            }
            "Browser.downloadProgress" => {
                let mut list = downloads.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(entry) = list.iter_mut().find(|entry| entry["guid"] == guid.as_str()) else {
                    continue;
                };
                entry["received_bytes"] = params["receivedBytes"].clone();
                if params["totalBytes"].as_f64().is_some_and(|total| total > 0.0) {
                    entry["total_bytes"] = params["totalBytes"].clone();
                }
                match params["state"].as_str() {
                    Some("completed") => {
                        let named = free_path(&folder, entry["file"].as_str().unwrap_or("download"));
                        let path = if std::fs::rename(folder.join(&guid), &named).is_ok() {
                            named
                        } else {
                            folder.join(&guid)
                        };
                        entry["state"] = json!("completed");
                        entry["path"] = json!(path.display().to_string());
                    }
                    Some("canceled") => entry["state"] = json!("canceled"),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// One element a snapshot numbered: its id and the role and accessible name it was found under, so that an action can
/// re-identify it on a page that changed since the snapshot instead of refusing outright (never a different element).
#[derive(Clone, Debug)]
pub(crate) struct ElementRef {
    pub(crate) id: String,
    pub(crate) role: String,
    pub(crate) name: String,
}

/// One page of a conversation, as the tools know it.
pub(crate) struct Tab {
    pub(crate) id: String,
    pub(crate) page: Page,
    pub(crate) url: String,
    pub(crate) title: String,
    /// The revision of the last snapshot, and the elements it numbered; an action must name both (14.10a2). Each element
    /// keeps its role and accessible name so it can be re-identified if the page changed (never a different element).
    pub(crate) revision: Option<String>,
    pub(crate) elements: Vec<ElementRef>,
    /// The last snapshot as read, to say what changed since (`browser_snapshot` with `changes`).
    pub(crate) view: Option<View>,
    /// The page holds the widget of a check for a person, or says it is one (see `challenge`), as last read.
    pub(crate) human_check: bool,
    /// The page is in the person's own signed-in session, lent to the conversation (14.10d4b).
    pub(crate) signed_in: bool,
    /// The page is a tab of the person's that they shared with the agent (14.10d4c).
    pub(crate) shared: bool,
}

/// A snapshot as it was read: the address, every element with what a change in it would be seen by, and the text.
#[derive(Clone)]
pub(crate) struct View {
    pub(crate) url: String,
    pub(crate) elements: Vec<serde_json::Value>,
    pub(crate) text: String,
}

/// A page read (a snapshot or an extract), kept for `browser_search_content`.
pub(crate) struct Memo {
    pub(crate) page_id: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) headings: Vec<String>,
    pub(crate) text: String,
}

/// A conversation's pages.
pub(crate) struct State {
    open: Option<Opened>,
    /// The person's own signed-in session, lent to this conversation by their say (14.10d4b): a context of its own, beside the
    /// agent's empty one. Pages opened with `signed_in` live here.
    signed_in: Option<Opened>,
    /// Keeps the browser running while a tab of the person's is held (14.10d4c).
    lent_busy: Option<Busy>,
    /// The ids given to the tabs the person shared, by target (`s1`, `s2`...): the same tab keeps its id.
    shared_ids: HashMap<String, String>,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: Option<String>,
    next_page: u32,
    next_revision: u64,
    pub(crate) shared: Shared,
    /// A page's browser id to its id, for the download watcher.
    targets: Arc<Mutex<HashMap<String, String>>>,
    pub(crate) downloads: Downloads,
    /// The folder of the conversation's downloads.
    pub(crate) download_folder: PathBuf,
    /// The pages read lately, newest last.
    pub(crate) memos: VecDeque<Memo>,
    /// What the last copy of the page's selection kept, for the next paste: this conversation's own clipboard, never the
    /// machine's (a page can neither read nor write the person's).
    pub(crate) clipboard: String,
    /// Where the active page's screen is kept for the person's input (see [`Conversation`]).
    mirror: Arc<Mutex<Option<Screen>>>,
}

impl State {
    fn new(download_folder: PathBuf, resources: Resources, mirror: Arc<Mutex<Option<Screen>>>) -> Self {
        Self {
            mirror,
            open: None,
            signed_in: None,
            lent_busy: None,
            shared_ids: HashMap::new(),
            tabs: Vec::new(),
            active: None,
            next_page: 0,
            next_revision: 0,
            shared: Shared::of(resources),
            targets: Arc::default(),
            downloads: Arc::default(),
            download_folder,
            memos: VecDeque::new(),
            clipboard: String::new(),
        }
    }

    /// Remembers a page read, for `browser_search_content`; the oldest goes past [`MEMOS`].
    pub(crate) fn remember(&mut self, memo: Memo) {
        self.memos
            .retain(|old| !(old.page_id == memo.page_id && old.url == memo.url));
        if self.memos.len() >= MEMOS {
            self.memos.pop_front();
        }
        self.memos.push_back(memo);
    }

    /// Keeps the active page's screen where the person's input can read it without the lock.
    fn publish(&self) {
        let screen = self
            .active
            .as_ref()
            .and_then(|active| self.tabs.iter().find(|tab| &tab.id == active))
            .map(|tab| tab.page.screen());
        *self.mirror.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = screen;
    }

    /// Makes the page at `index` the active one.
    pub(crate) fn activate(&mut self, index: usize) {
        self.active = Some(self.tabs[index].id.clone());
        self.publish();
    }

    /// Forgets what is gone: every page when the browser stopped or was restarted, a page that closed or crashed.
    pub(crate) fn forget_gone(&mut self) {
        if self.open.as_ref().is_some_and(|open| open.context.is_gone()) {
            self.open = None;
            self.tabs.clear();
        }
        if self.signed_in.as_ref().is_some_and(|open| open.context.is_gone()) {
            self.signed_in = None;
            self.tabs.retain(|tab| !tab.signed_in);
        }
        self.tabs.retain(|tab| !tab.page.is_gone());
        if !self.tabs.iter().any(|tab| tab.shared) {
            self.lent_busy = None;
        }
        if self
            .active
            .as_ref()
            .is_none_or(|active| !self.tabs.iter().any(|tab| &tab.id == active))
        {
            self.active = self.tabs.last().map(|tab| tab.id.clone());
        }
        self.publish();
    }

    /// Opens a page, the conversation's context first if it has none, and goes to `url` if one is given; its index.
    /// With `activate` false the page is opened behind the one in use (a background page): it loads, it is listed, and
    /// the agent's next actions still act on the page it was on until it selects the new one.
    pub(crate) async fn open_page(
        &mut self,
        sessions: &Sessions,
        url: Option<&str>,
        activate: bool,
        signed_in: bool,
    ) -> Result<usize, String> {
        self.forget_gone();
        if self.tabs.len() >= MAX_PAGES {
            return Err(format!(
                "{MAX_PAGES} pages are open, the most a conversation may have: close one with browser_close_page"
            ));
        }
        if signed_in && !sessions.browser.is_attached() {
            return Err(
                "the person's signed-in session can only be lent inside Seshat Studio, where the browser is the app's"
                    .to_owned(),
            );
        }
        let slot_empty = if signed_in {
            self.signed_in.is_none()
        } else {
            self.open.is_none()
        };
        if slot_empty {
            let (link, busy) = sessions.browser.connection().await?;
            std::fs::create_dir_all(&self.download_folder)
                .map_err(|error| format!("the downloads folder could not be made: {error}"))?;
            // Listening first, so no event of the context is missed.
            let events = match &link {
                Link::Cdp(cdp) => Some(cdp.browser_events()),
                Link::Bidi(_) => None,
            };
            // A lasting profile is shared by the conversations (that is what keeps a sign-in); else each has its own.
            let listing = Listing {
                downloads: Arc::clone(&self.downloads),
                pages: Arc::clone(&self.targets),
                shared: self.shared.clone(),
            };
            let context = Context::open(
                &link,
                Some((&self.download_folder, listing)),
                !sessions.browser.lasts(),
                signed_in,
            )
            .await?;
            let watcher = events.map(|events| {
                tokio::spawn(watch_downloads(
                    events,
                    Arc::clone(&self.targets),
                    Arc::clone(&self.downloads),
                    self.download_folder.clone(),
                    self.shared.clone(),
                ))
                .abort_handle()
            });
            let opened = Opened {
                context,
                _busy: busy,
                watcher,
            };
            if signed_in {
                self.signed_in = Some(opened);
            } else {
                self.open = Some(opened);
            }
        }
        let Some(open) = (if signed_in { &self.signed_in } else { &self.open }) else {
            return Err("the browser context could not be opened".to_owned());
        };
        let page = open.context.page(&sessions.http, self.shared.clone()).await?;
        self.next_page += 1;
        let id = format!("p{}", self.next_page);
        self.targets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(page.target().to_owned(), id.clone());
        self.tabs.push(Tab {
            id: id.clone(),
            page,
            url: "about:blank".to_owned(),
            title: String::new(),
            revision: None,
            elements: Vec::new(),
            view: None,
            human_check: false,
            signed_in,
            shared: false,
        });
        if activate {
            self.active = Some(id);
            self.publish();
        }
        let index = self.tabs.len() - 1;
        if let Some(url) = url {
            self.tabs[index].page.navigate(url, NAVIGATION).await?;
            self.refresh(index).await;
        }
        Ok(index)
    }

    /// Opens, behind the page in use, the tabs that page asked for since it was last looked at (a link with a `target`, a
    /// `window.open`): at most [`OPENED_AT_ONCE`], web addresses only, each as a page of the conversation like any other
    /// (its requests answered through the same policy). What was opened, as `{id, url}` (and `error` when it did not load).
    pub(crate) async fn open_asked(&mut self, sessions: &Sessions, index: usize) -> Vec<Value> {
        let Ok(Value::Array(asked)) = self.tabs[index].page.evaluate(super::page::TAKE_OPENED).await else {
            return Vec::new();
        };
        let signed_in = self.tabs[index].signed_in;
        let mut opened = Vec::new();
        let mut seen = Vec::new();
        for url in asked.iter().filter_map(Value::as_str) {
            let web = url.starts_with("http://") || url.starts_with("https://");
            if !web || seen.iter().any(|known| known == url) || seen.len() >= OPENED_AT_ONCE {
                continue;
            }
            seen.push(url.to_owned());
            match self.open_page(sessions, Some(url), false, signed_in).await {
                Ok(at) => opened.push(json!({"id": self.tabs[at].id, "url": self.tabs[at].url})),
                Err(error) => opened.push(json!({"url": url, "error": error})),
            }
        }
        opened
    }

    /// The tabs the person shared with this conversation that the agent has not taken up yet, each with the id it is named
    /// by (`s1`...): empty in a browser the engine started, and when the person shared none.
    pub(crate) async fn shared_offers(&mut self, sessions: &Sessions, conversation: &str) -> Vec<(String, SharedTab)> {
        if !sessions.browser.is_attached() {
            return Vec::new();
        }
        let Ok((link, _busy)) = sessions.browser.connection().await else {
            return Vec::new();
        };
        let mut offers = Vec::new();
        for tab in link.shared_tabs(conversation).await {
            if self
                .tabs
                .iter()
                .any(|held| held.shared && held.page.target() == tab.target)
            {
                continue;
            }
            let next = self.shared_ids.len() + 1;
            let id = self
                .shared_ids
                .entry(tab.target.clone())
                .or_insert_with(|| format!("s{next}"))
                .clone();
            offers.push((id, tab));
        }
        offers
    }

    /// Takes up the tab the person shared that is offered as `id`: it becomes a page of the conversation, named by that id.
    pub(crate) async fn adopt_shared(
        &mut self,
        sessions: &Sessions,
        conversation: &str,
        id: &str,
    ) -> Result<usize, String> {
        self.forget_gone();
        if self.tabs.len() >= MAX_PAGES {
            return Err(format!(
                "{MAX_PAGES} pages are open, the most a conversation may have: close one with browser_close_page"
            ));
        }
        let offers = self.shared_offers(sessions, conversation).await;
        let Some((_, offer)) = offers.into_iter().find(|(offered, _)| offered == id) else {
            return Err(format!(
                "`{id}` is not a tab the person shared (browser_list_pages names them); they share one from the browser panel"
            ));
        };
        let (link, busy) = sessions.browser.connection().await?;
        let page = Context::adopt(&link, &sessions.http, self.shared.clone(), &offer.target).await?;
        self.lent_busy.get_or_insert(busy);
        self.tabs.push(Tab {
            id: id.to_owned(),
            page,
            url: offer.url,
            title: offer.title,
            revision: None,
            elements: Vec::new(),
            view: None,
            human_check: false,
            signed_in: false,
            shared: true,
        });
        let index = self.tabs.len() - 1;
        self.refresh(index).await;
        Ok(index)
    }

    /// The page named `id`, or the active one; its index.
    pub(crate) fn find(&mut self, id: Option<&str>) -> Result<usize, String> {
        self.forget_gone();
        let wanted = match id.filter(|id| !id.is_empty()) {
            Some(id) => id.to_owned(),
            None => self
                .active
                .clone()
                .ok_or("no browser page is open: open one with browser_open")?,
        };
        self.tabs
            .iter()
            .position(|tab| tab.id == wanted)
            .ok_or_else(|| format!("there is no page `{wanted}`: browser_list_pages lists them"))
    }

    /// Reads the page's address and title again.
    pub(crate) async fn refresh(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        let look = format!("[location.href, document.title, {}]", super::challenge::LOOK);
        if let Ok(value) = tab.page.evaluate(&look).await {
            tab.human_check = value[2].as_bool() == Some(true);
            if let Some(url) = value[0].as_str() {
                url.clone_into(&mut tab.url);
            }
            if let Some(title) = value[1].as_str() {
                title.clone_into(&mut tab.title);
            }
        }
    }

    /// A page as the tools show it.
    pub(crate) fn info(&self, index: usize) -> Value {
        let tab = &self.tabs[index];
        let mut info = json!({
            "id": tab.id,
            "url": tab.url,
            "title": tab.title,
            "active": self.active.as_deref() == Some(tab.id.as_str()),
        });
        if tab.human_check || super::challenge::is_human_check(&tab.url, &tab.title) {
            info["human_check"] = json!(true);
        }
        if tab.signed_in {
            info["signed_in"] = json!(true);
        }
        if tab.shared {
            info["shared"] = json!(true);
        }
        info
    }

    /// A new snapshot revision.
    pub(crate) fn next_revision(&mut self) -> String {
        self.next_revision += 1;
        format!("rev-{}", self.next_revision)
    }

    /// Closes one page; the page that took its place becomes the active one if it was (the last one, when it was the
    /// last tab), as a browser does.
    pub(crate) async fn close_page(&mut self, index: usize) {
        let closed = self.tabs[index].id.clone();
        let was_active = self.active.as_deref() == Some(closed.as_str());
        let tab = self.tabs.remove(index);
        tab.page.close().await;
        if was_active {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|before| self.tabs.get(before)))
                .map(|tab| tab.id.clone());
        }
        self.forget_gone();
    }

    /// Closes every page and the context.
    pub(crate) async fn close_all(&mut self) {
        for tab in self.tabs.drain(..) {
            tab.page.close().await;
        }
        self.active = None;
        self.open = None;
        self.signed_in = None;
        self.publish();
    }
}
