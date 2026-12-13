//! A page of a private browser context, its requests answered through the egress client for as long as it lives.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use seshat_core_egress::{EgressClient, SendError};
use tokio::sync::{Semaphore, broadcast, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::bidi::{self, Bidi};
use super::cdp::{Cdp, Subscription};
use super::live::{PointerPhase, ViewFrame};
use super::session::Listing;

/// After the page stopped loading, how long with no request before it is taken as settled.
pub(crate) const QUIET: Duration = Duration::from_millis(300);
/// After an action, how long with nothing started (no load, no request) before the page is taken as settled.
const ACTION_GRACE: Duration = Duration::from_millis(120);
/// The most requests one navigation of a page may make; the others are refused.
const MAX_REQUESTS: usize = 500;
/// The most requests answered at once for one page.
const PARALLEL: usize = 8;
/// The largest answer to one request of the page; a larger one fails rather than arrive cut.
const MAX_RESOURCE_BYTES: usize = 10 * 1024 * 1024;
/// The size of a page, as a laptop screen shows it.
const VIEWPORT: (u32, u32) = (1280, 800);
/// The most requests a page's network log keeps; the oldest go first.
const LOG: usize = 256;
/// The longest address the log keeps.
const LOG_URL: usize = 300;
/// The trackers the `aggressive` preset refuses (the Go runtime's list).
const TRACKERS: [&str; 5] = [
    "google-analytics.com",
    "googletagmanager.com",
    "doubleclick.net",
    "hotjar.com",
    "segment.io",
];

/// Run in every document before its own scripts: what would open another tab (a link with a `target`, `window.open`) does
/// not open one by itself, which the engine could not drive (a tab the page opened would not be attached, so its requests
/// would not be answered through the egress client and the tools would not see it). The address is put in a list instead,
/// and the engine, after the action, opens it as a tab of the conversation (a background page, listed, to be selected).
/// A form with a `target` is sent in this tab: its body cannot be replayed from an address.
const SAME_TAB: &str = r"
(function () {
  var queue = function (url) {
    try {
      var href = new URL(String(url), location.href).href;
      (window.__seshatOpened = window.__seshatOpened || []).push(href);
    } catch (error) {}
  };
  window.open = function (url) {
    if (url) { queue(url); }
    var place = {
      set href(value) { queue(value); },
      assign: queue,
      replace: queue,
      toString: function () { return ''; }
    };
    return {
      closed: false,
      close: function () {},
      focus: function () {},
      blur: function () {},
      postMessage: function () {},
      document: { write: function () {}, close: function () {} },
      set location(value) { queue(value); },
      get location() { return place; }
    };
  };
  document.addEventListener('click', function (event) {
    var node = event.target && event.target.closest && event.target.closest('a[target],area[target]');
    if (!node) { return; }
    var wanted = (node.getAttribute('target') || '').toLowerCase();
    if (wanted === '' || wanted === '_self' || wanted === '_top' || wanted === '_parent') { return; }
    var frame = false;
    try { frame = !!window.frames[node.getAttribute('target')]; } catch (error) {}
    if (frame) { return; }
    if (node.href) {
      event.preventDefault();
      queue(node.href);
    } else {
      node.removeAttribute('target');
    }
  }, true);
  document.addEventListener('submit', function (event) {
    if (event.target && event.target.removeAttribute) { event.target.removeAttribute('target'); }
  }, true);
})();
";

/// Takes what the page asked to open in another tab (see [`SAME_TAB`]): the addresses, and the list emptied.
pub(crate) const TAKE_OPENED: &str =
    "(() => { const asked = window.__seshatOpened || []; window.__seshatOpened = []; return asked; })()";

/// What the pages of a context load: the presets of the Go runtime's network policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resources {
    /// What a person would see (`default`). For the pages the agent drives, which it may look at.
    Full,
    /// What a page's text needs (`text_only`): no images, media, fonts or style sheets (the HTML read is the same
    /// without them, and they are most of the bytes). For `web_fetch`.
    Text,
    /// `text_only`, and no trackers either (`aggressive`).
    Lean,
}

impl Resources {
    /// The preset by its name in the tools.
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "default" => Some(Self::Full),
            "text_only" => Some(Self::Text),
            "aggressive" => Some(Self::Lean),
            _ => None,
        }
    }

    /// Its name in the tools.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Full => "default",
            Self::Text => "text_only",
            Self::Lean => "aggressive",
        }
    }

    /// Whether a request of this kind to this address is refused. What only reports back (pings, policy reports) and
    /// web sockets (an answer over HTTP cannot open one) always are.
    fn refuses(self, kind: &str, url: &str) -> bool {
        match kind {
            "Ping" | "CSPViolationReport" | "WebSocket" => return true,
            "Image" | "Media" | "Font" | "Stylesheet" | "TextTrack" | "Manifest" if self != Self::Full => return true,
            _ => {}
        }
        self == Self::Lean && {
            let host = url
                .split("://")
                .nth(1)
                .unwrap_or("")
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("");
            TRACKERS
                .iter()
                .any(|tracker| host == *tracker || host.ends_with(&format!(".{tracker}")))
        }
    }
}

/// What a conversation's pages load when it starts, before `browser_set_network_policy` changes it: the presets of
/// the tools, by the same names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetworkPreset {
    /// What a person would see (`default`).
    #[default]
    Default,
    /// No images, media, fonts or style sheets (`text_only`).
    TextOnly,
    /// `text_only`, and no trackers either (`aggressive`).
    Aggressive,
}

impl NetworkPreset {
    /// Every preset, in the order a person would read them.
    pub const ALL: [Self; 3] = [Self::Default, Self::TextOnly, Self::Aggressive];

    /// The preset by its name (`default`, `text_only`, `aggressive`; case and spaces ignored, empty is `default`).
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Resources::named(name).map(Self::from)
    }

    /// Its name.
    #[must_use]
    pub fn name(self) -> &'static str {
        Resources::from(self).name()
    }
}

impl From<NetworkPreset> for Resources {
    fn from(preset: NetworkPreset) -> Self {
        match preset {
            NetworkPreset::Default => Self::Full,
            NetworkPreset::TextOnly => Self::Text,
            NetworkPreset::Aggressive => Self::Lean,
        }
    }
}

impl From<Resources> for NetworkPreset {
    fn from(resources: Resources) -> Self {
        match resources {
            Resources::Full => Self::Default,
            Resources::Text => Self::TextOnly,
            Resources::Lean => Self::Aggressive,
        }
    }
}

/// What a conversation's pages may load: a preset and address patterns to refuse.
#[derive(Clone, Debug)]
pub(crate) struct NetPolicy {
    pub(crate) resources: Resources,
    /// Address patterns, `*` matching anything, case ignored (`*.png*`, `*ads.example.com*`).
    pub(crate) blocked: Vec<String>,
}

impl NetPolicy {
    /// A preset and no pattern.
    pub(crate) fn of(resources: Resources) -> Self {
        Self {
            resources,
            blocked: Vec::new(),
        }
    }

    fn refuses(&self, kind: &str, url: &str) -> bool {
        self.resources.refuses(kind, url) || self.blocked.iter().any(|pattern| glob(pattern, url))
    }
}

/// Whether `text` matches `pattern`, where `*` matches anything (nothing included); case is ignored.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.to_ascii_lowercase(), text.to_ascii_lowercase());
    let parts: Vec<&str> = pattern.split('*').collect();
    let [first, middle @ .., last] = parts.as_slice() else {
        return pattern == text;
    };
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// What a page may load, shared by the pages of a conversation so a change reaches them all.
pub(crate) type Policy = Arc<Mutex<NetPolicy>>;

/// What the pages of a context share: their policy and the numbering of their network logs.
#[derive(Clone)]
pub(crate) struct Shared {
    pub(crate) policy: Policy,
    pub(crate) sequence: Arc<AtomicU64>,
    /// When each response the pages' network handed back as an attachment was read, oldest first, for the browser's
    /// announcement that follows: what a wait for a download rests on, instead of a guessed delay.
    downloads_expected: Arc<Mutex<VecDeque<Instant>>>,
}

/// How long an attachment handed back is waited for once for the browser to announce it: past that it is not coming
/// (the browser dropped it, or the page gave up on it), and no wait rests on it any more.
const ANNOUNCEMENT: Duration = Duration::from_secs(5);

impl Shared {
    /// A policy of this preset, and a numbering from 1.
    pub(crate) fn of(resources: Resources) -> Self {
        Self {
            policy: Arc::new(Mutex::new(NetPolicy::of(resources))),
            sequence: Arc::new(AtomicU64::new(1)),
            downloads_expected: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    /// A response handed back is a download: the browser announces it a moment later.
    pub(crate) fn expect_download(&self) {
        self.expect_download_at(Instant::now());
    }

    /// The browser announced a download: the oldest awaited attachment accounts for it.
    pub(crate) fn download_began(&self) {
        self.download_began_at(Instant::now());
    }

    /// The downloads the pages' network handed back and the browser has not announced yet.
    pub(crate) fn expected_downloads(&self) -> usize {
        self.expected_downloads_at(Instant::now())
    }

    /// As [`Self::expected_downloads`], at a given moment.
    fn expected_downloads_at(&self, now: Instant) -> usize {
        self.awaiting(now).len()
    }

    /// As [`Self::expect_download`], at a given moment (the tests keep their own clock).
    fn expect_download_at(&self, now: Instant) {
        self.awaiting(now).push_back(now);
    }

    /// As [`Self::download_began`], at a given moment: the oldest awaited attachment goes, the expired ones first, so
    /// an announcement never spends itself on one that was never coming.
    fn download_began_at(&self, now: Instant) {
        // Nothing awaited is not an error: an announcement without an attachment behind it takes nothing.
        let _ = self.awaiting(now).pop_front();
    }

    /// The attachments still awaited at `now`, oldest first: one the browser did not announce in time is dropped here,
    /// so a download that never came costs a later wait nothing.
    fn awaiting(&self, now: Instant) -> std::sync::MutexGuard<'_, VecDeque<Instant>> {
        let mut expected = self
            .downloads_expected
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        expected.retain(|read| now.saturating_duration_since(*read) < ANNOUNCEMENT);
        expected
    }
}

/// A page's network log: its last requests, oldest first.
type Log = Arc<Mutex<VecDeque<Value>>>;

/// What a page of Firefox cannot do yet (14.10c2 and 14.10c3 bring it).
const FIREFOX_LATER: &str = "this cannot be done in Firefox yet: choose a browser of the Chromium family (Chrome, Edge, \
                             Brave...) in the Settings for it";

/// The connection to a running browser: `DevTools` (the Chromium family) or `WebDriver BiDi` (Firefox). Cheap to clone.
#[derive(Clone)]
pub(crate) enum Link {
    Cdp(Cdp),
    Bidi(Bidi),
}

impl Link {
    /// Whether the browser behind it is gone.
    pub(crate) fn is_closed(&self) -> bool {
        match self {
            Self::Cdp(cdp) => cdp.is_closed(),
            Self::Bidi(bidi) => bidi.is_closed(),
        }
    }

    /// The tabs the person shared with `conversation`'s agent (14.10d4c): none for a browser the engine started.
    pub(crate) async fn shared_tabs(&self, conversation: &str) -> Vec<SharedTab> {
        let Self::Cdp(cdp) = self else { return Vec::new() };
        if !cdp.is_app() {
            return Vec::new();
        }
        let Ok(found) = cdp
            .call("Target.getTargets", json!({"seshatConversation": conversation}), None)
            .await
        else {
            return Vec::new();
        };
        found["targetInfos"]
            .as_array()
            .map(|all| {
                all.iter()
                    .filter_map(|info| {
                        Some(SharedTab {
                            target: info["targetId"].as_str()?.to_owned(),
                            title: info["title"].as_str().unwrap_or("").to_owned(),
                            url: info["url"].as_str().unwrap_or("").to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Asks the browser to close (it writes its profile down first).
    pub(crate) async fn close_browser(&self) {
        let _ = match self {
            Self::Cdp(cdp) => cdp.call("Browser.close", json!({}), None).await,
            Self::Bidi(bidi) => bidi.call("browser.close", json!({})).await,
        };
    }
}

/// A tab of the person's that they shared with the agent.
#[derive(Clone, Debug)]
pub(crate) struct SharedTab {
    pub(crate) target: String,
    pub(crate) title: String,
    pub(crate) url: String,
}

/// One page in one protocol: a `DevTools` session, or a `BiDi` browsing context. Cheap to clone.
#[derive(Clone)]
pub(crate) enum PageLink {
    Cdp { cdp: Cdp, session: String },
    Bidi { bidi: Bidi, context: String },
}

impl PageLink {
    /// A `DevTools` command to the page; refused for a Firefox page (what still needs one has not come to it yet).
    async fn cdp(&self, method: &str, params: Value) -> Result<Value, String> {
        match self {
            Self::Cdp { cdp, session } => cdp.call(method, params, Some(session)).await,
            Self::Bidi { .. } => Err(FIREFOX_LATER.to_owned()),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::Cdp { cdp, .. } => cdp.is_closed(),
            Self::Bidi { bidi, .. } => bidi.is_closed(),
        }
    }

    /// A left click at this place of the viewport, in CSS pixels, as real input (the page sees it as trusted).
    async fn click(&self, x: f64, y: f64) -> Result<(), String> {
        match self {
            PageLink::Cdp { .. } => {
                self.cdp(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseMoved", "x": x, "y": y}),
                )
                .await?;
                for kind in ["mousePressed", "mouseReleased"] {
                    self.cdp(
                        "Input.dispatchMouseEvent",
                        json!({"type": kind, "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1}),
                    )
                    .await?;
                }
                Ok(())
            }
            PageLink::Bidi { bidi, context } => {
                // BiDi takes whole pixels.
                let (x, y) = (x.round(), y.round());
                bidi.call(
                    "input.performActions",
                    json!({"context": context, "actions": [{
                        "type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"},
                        "actions": [
                            {"type": "pointerMove", "x": x, "y": y},
                            {"type": "pointerDown", "button": 0},
                            {"type": "pointerUp", "button": 0},
                        ],
                    }]}),
                )
                .await
                .map(|_| ())
            }
        }
    }

    /// A double click at this place of the viewport, in CSS pixels, as real input: a click, then a second one the
    /// page reads as the second of a double click (`clickCount: 2`), which is what fires `dblclick`.
    async fn double_click(&self, x: f64, y: f64) -> Result<(), String> {
        match self {
            PageLink::Cdp { .. } => {
                self.cdp(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseMoved", "x": x, "y": y}),
                )
                .await?;
                for count in [1, 2] {
                    for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
                        self.cdp(
                            "Input.dispatchMouseEvent",
                            json!({"type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": count}),
                        )
                        .await?;
                    }
                }
                Ok(())
            }
            // BiDi names no click count: two clicks follow each other at once, which Firefox reads as a double click.
            PageLink::Bidi { .. } => {
                self.click(x, y).await?;
                self.click(x, y).await
            }
        }
    }

    /// One step of the pointer at this place of the viewport, in CSS pixels, as real input.
    async fn pointer(
        &self,
        phase: PointerPhase,
        x: f64,
        y: f64,
        button: u8,
        count: u32,
        held: u8,
    ) -> Result<(), String> {
        match self {
            PageLink::Cdp { .. } => {
                let name = |index: u8| {
                    ["left", "middle", "right"]
                        .get(usize::from(index))
                        .copied()
                        .unwrap_or("left")
                };
                let mask = |index: u8| match index {
                    2 => 2,
                    1 => 4,
                    _ => 1,
                };
                let params = match phase {
                    PointerPhase::Down => json!({"type": "mousePressed", "x": x, "y": y, "button": name(button),
                        "buttons": mask(button), "clickCount": count.max(1)}),
                    PointerPhase::Up => json!({"type": "mouseReleased", "x": x, "y": y, "button": name(button),
                        "buttons": 0, "clickCount": count.max(1)}),
                    PointerPhase::Move => {
                        let held_name = if held & 1 != 0 {
                            "left"
                        } else if held & 2 != 0 {
                            "right"
                        } else if held & 4 != 0 {
                            "middle"
                        } else {
                            "none"
                        };
                        json!({"type": "mouseMoved", "x": x, "y": y, "button": held_name, "buttons": held})
                    }
                };
                self.cdp("Input.dispatchMouseEvent", params).await.map(|_| ())
            }
            PageLink::Bidi { bidi, context } => {
                let (x, y) = (x.round(), y.round());
                let mut actions = Vec::new();
                if phase != PointerPhase::Move {
                    // A button goes down or up where the pointer is: it is taken there first.
                    actions.push(json!({"type": "pointerMove", "x": x, "y": y}));
                }
                actions.push(match phase {
                    PointerPhase::Move => json!({"type": "pointerMove", "x": x, "y": y}),
                    PointerPhase::Down => json!({"type": "pointerDown", "button": button}),
                    PointerPhase::Up => json!({"type": "pointerUp", "button": button}),
                });
                bidi.call(
                    "input.performActions",
                    json!({"context": context, "actions": [{
                        "type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"},
                        "actions": actions,
                    }]}),
                )
                .await
                .map(|_| ())
            }
        }
    }

    /// Moves the pointer over this place (a hover), in CSS pixels, as real input.
    async fn hover(&self, x: f64, y: f64) -> Result<(), String> {
        match self {
            PageLink::Cdp { .. } => self
                .cdp(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseMoved", "x": x, "y": y}),
                )
                .await
                .map(|_| ()),
            PageLink::Bidi { bidi, context } => {
                let (x, y) = (x.round(), y.round());
                bidi.call(
                    "input.performActions",
                    json!({"context": context, "actions": [{
                        "type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"},
                        "actions": [{"type": "pointerMove", "x": x, "y": y}],
                    }]}),
                )
                .await
                .map(|_| ())
            }
        }
    }

    /// Text typed where the focus is.
    async fn insert_text(&self, text: &str) -> Result<(), String> {
        match self {
            PageLink::Cdp { .. } => self.cdp("Input.insertText", json!({"text": text})).await.map(|_| ()),
            PageLink::Bidi { bidi, context } => {
                // One key per character (accents included); a line break is the Enter key.
                let keys: Vec<Value> = text
                    .chars()
                    .flat_map(|character| {
                        let value = if character == '\n' {
                            "\u{E007}".to_owned()
                        } else {
                            character.to_string()
                        };
                        [
                            json!({"type": "keyDown", "value": value}),
                            json!({"type": "keyUp", "value": value}),
                        ]
                    })
                    .collect();
                bidi.call(
                    "input.performActions",
                    json!({"context": context, "actions": [{"type": "key", "id": "keyboard", "actions": keys}]}),
                )
                .await
                .map(|_| ())
            }
        }
    }

    /// A key pressed where the focus is: its name, code, Windows key code and the text it types (see
    /// `actions::key`).
    async fn press(&self, key: (&str, &str, u32, &str)) -> Result<(), String> {
        let (name, code, number, text) = key;
        match self {
            PageLink::Cdp { .. } => {
                let mut down = json!({"type": "keyDown", "key": name, "code": code, "windowsVirtualKeyCode": number});
                if !text.is_empty() {
                    down["text"] = json!(text);
                }
                self.cdp("Input.dispatchKeyEvent", down).await?;
                self.cdp(
                    "Input.dispatchKeyEvent",
                    json!({"type": "keyUp", "key": name, "code": code, "windowsVirtualKeyCode": number}),
                )
                .await
                .map(|_| ())
            }
            PageLink::Bidi { bidi, context } => {
                let value = webdriver_key(name);
                bidi.call(
                    "input.performActions",
                    json!({"context": context, "actions": [{"type": "key", "id": "keyboard", "actions": [
                        {"type": "keyDown", "value": value}, {"type": "keyUp", "value": value},
                    ]}]}),
                )
                .await
                .map(|_| ())
            }
        }
    }

    /// The page's id in its protocol.
    fn id(&self) -> &str {
        match self {
            Self::Cdp { session, .. } => session,
            Self::Bidi { context, .. } => context,
        }
    }

    /// The value of a script run in the page (awaited when it is a promise), as plain JSON.
    async fn evaluate(&self, expression: &str) -> Result<Value, String> {
        match self {
            Self::Cdp { .. } => {
                let result = self
                    .cdp(
                        "Runtime.evaluate",
                        json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
                    )
                    .await?;
                if let Some(details) = result.get("exceptionDetails") {
                    let message = details["exception"]["description"]
                        .as_str()
                        .or_else(|| details["text"].as_str())
                        .unwrap_or("an error");
                    return Err(format!("the page's script failed: {message}"));
                }
                Ok(result["result"]["value"].clone())
            }
            Self::Bidi { bidi, context } => {
                let result = bidi
                    .call(
                        "script.evaluate",
                        json!({
                            "expression": expression,
                            "target": {"context": context},
                            "awaitPromise": true,
                            "resultOwnership": "none",
                            "serializationOptions": {"maxObjectDepth": 20, "maxDomDepth": 0},
                        }),
                    )
                    .await?;
                if result["type"] == "exception" {
                    let message = result["exceptionDetails"]["text"].as_str().unwrap_or("an error");
                    return Err(format!("the page's script failed: {message}"));
                }
                Ok(bidi::plain(&result["result"]))
            }
        }
    }
}

/// A browser context: a private one (its own cookies and storage, closed with its pages when dropped), or the
/// profile's own (shared, kept).
pub(crate) struct Context {
    link: Link,
    /// `None`: the profile's own context.
    id: Option<String>,
    /// Where a Firefox page notes its downloads.
    listing: Option<Listing>,
}

impl Context {
    /// A context in the browser behind `link`, a new private one or (`private` false) the profile's own; its downloads
    /// go to the folder given (none when `None`), and are listed there.
    pub(crate) async fn open(
        link: &Link,
        downloads: Option<(&Path, Listing)>,
        private: bool,
        signed_in: bool,
    ) -> Result<Self, String> {
        let cdp = match link {
            Link::Cdp(cdp) => cdp,
            Link::Bidi(bidi) => {
                let id = if private {
                    Some(
                        bidi.call("browser.createUserContext", json!({})).await?["userContext"]
                            .as_str()
                            .ok_or("the browser gave no context")?
                            .to_owned(),
                    )
                } else {
                    None
                };
                let behavior = match &downloads {
                    Some((folder, _)) => {
                        json!({"type": "allowed", "destinationFolder": folder.display().to_string()})
                    }
                    None => json!({"type": "denied"}),
                };
                let mut params = json!({"downloadBehavior": behavior});
                if let Some(id) = &id {
                    params["userContexts"] = json!([id]);
                }
                bidi.call("browser.setDownloadBehavior", params).await?;
                return Ok(Self {
                    link: link.clone(),
                    id,
                    listing: downloads.map(|(_, listing)| listing),
                });
            }
        };
        let downloads = downloads.map(|(folder, _)| folder);
        let id = if private {
            // `seshatSession` is for the app's relay: the person's own signed-in session, lent (14.10d4b), where the default is
            // an empty one of the agent's own. A browser the engine starts has only the second to give.
            let mut params = json!({"disposeOnDetach": true});
            if signed_in {
                params["seshatSession"] = json!("person");
            }
            Some(
                cdp.call("Target.createBrowserContext", params, None).await?["browserContextId"]
                    .as_str()
                    .ok_or("the browser gave no context")?
                    .to_owned(),
            )
        } else {
            None
        };
        let context = Self {
            link: link.clone(),
            id,
            listing: None,
        };
        let mut behavior = match downloads {
            Some(folder) => json!({
                "behavior": "allowAndName",
                "downloadPath": folder.display().to_string(),
                "eventsEnabled": true,
            }),
            None => json!({"behavior": "deny"}),
        };
        if let Some(id) = &context.id {
            behavior["browserContextId"] = json!(id);
        }
        cdp.call("Browser.setDownloadBehavior", behavior, None).await?;
        Ok(context)
    }

    /// Whether the browser behind it is gone (it stopped, or was restarted).
    pub(crate) fn is_gone(&self) -> bool {
        self.link.is_closed()
    }

    /// A page on a tab the person shared (14.10d4c), read and acted in as it is.
    pub(crate) async fn adopt(link: &Link, http: &EgressClient, shared: Shared, target: &str) -> Result<Page, String> {
        let Link::Cdp(cdp) = link else {
            return Err("only the app's own browser has tabs of the person's to share".to_owned());
        };
        let http = http.without_redirects().map_err(|error| error.message().to_owned())?;
        Self::cdp_attach(cdp, target.to_owned(), http, shared, true).await
    }

    /// A new blank page of the context, its requests answered through `http` as the shared policy says.
    pub(crate) async fn page(&self, http: &EgressClient, shared: Shared) -> Result<Page, String> {
        let http = http.without_redirects().map_err(|error| error.message().to_owned())?;
        match &self.link {
            Link::Cdp(cdp) => self.cdp_page(cdp, http, shared).await,
            Link::Bidi(bidi) => self.bidi_page(bidi, http, shared).await,
        }
    }

    async fn cdp_page(&self, cdp: &Cdp, http: EgressClient, shared: Shared) -> Result<Page, String> {
        let target = cdp
            .call(
                "Target.createTarget",
                match &self.id {
                    Some(id) => json!({"url": "about:blank", "browserContextId": id}),
                    None => json!({"url": "about:blank"}),
                },
                None,
            )
            .await?["targetId"]
            .as_str()
            .ok_or("the browser gave no page")?
            .to_owned();
        Self::cdp_attach(cdp, target, http, shared, false).await
    }

    /// A page on a target that exists, given a session. `lent` is a tab of the person's that they shared (14.10d4c): it is
    /// read and acted in as it is, and left as it is: its requests are not paused (they are the person's own browsing), it
    /// is given no agent string, script or size, and closing it only lets go of it.
    async fn cdp_attach(
        cdp: &Cdp,
        target: String,
        http: EgressClient,
        shared: Shared,
        lent: bool,
    ) -> Result<Page, String> {
        let session = cdp
            .call(
                "Target.attachToTarget",
                json!({"targetId": target, "flatten": true}),
                None,
            )
            .await?["sessionId"]
            .as_str()
            .ok_or("the browser gave no session")?
            .to_owned();
        let events = cdp.subscribe(&session);
        let on = Some(session.as_str());
        if !lent {
            cdp.call(
                "Fetch.enable",
                json!({"patterns": [{"urlPattern": "*", "requestStage": "Request"}]}),
                on,
            )
            .await?;
        }
        cdp.call("Page.enable", json!({}), on).await?;
        // The internal browser runs headless, and its agent says so (`HeadlessChrome/157.0.4341.46`): search engines
        // answer that with a captcha instead of results (14.9d4g). Every page is given a person's agent, and the client
        // hints that go with it, before it goes anywhere. A browser in a window (or Firefox) already sends one and is
        // left as it is.
        if let Some(agent) = desktop_agent(cdp).await.filter(|_| !lent) {
            let hints = client_hints(&agent.text, &agent.full_version);
            cdp.call(
                "Emulation.setUserAgentOverride",
                json!({ "userAgent": agent.text, "userAgentMetadata": hints }),
                on,
            )
            .await?;
        }
        if !lent {
            cdp.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": SAME_TAB}), on)
                .await?;
        }
        // A tab of the app's own browser is drawn in the person's panel, at its size: the engine does not impose one.
        if !cdp.is_app() {
            cdp.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width": VIEWPORT.0, "height": VIEWPORT.1, "deviceScaleFactor": 1, "mobile": false}),
                on,
            )
            .await?;
        }
        let (status, watched) = watch::channel(Status::new());
        let log = Log::default();
        let link = PageLink::Cdp {
            cdp: cdp.clone(),
            session: session.clone(),
        };
        let screen = Screen::new(link.clone());
        let driver = tokio::spawn(drive(
            Driver {
                cdp: cdp.clone(),
                session: session.clone(),
                target: target.clone(),
                http,
                shared,
                log: Arc::clone(&log),
                status,
                url: Arc::clone(&screen.url),
                frames: screen.frames.clone(),
                last: Arc::clone(&screen.last),
            },
            events,
        ))
        .abort_handle();
        Ok(Page {
            link,
            target,
            status: watched,
            driver,
            log,
            screen,
            refused: Arc::default(),
            lent,
        })
    }

    /// A new page of Firefox: a browsing context of the user context, every request paused and answered by the
    /// page's task (the request bodies kept for it), the same-tab script, the same size as the Chromium pages.
    async fn bidi_page(&self, bidi: &Bidi, http: EgressClient, shared: Shared) -> Result<Page, String> {
        let mut create = json!({"type": "tab", "background": true});
        if let Some(id) = &self.id {
            create["userContext"] = json!(id);
        }
        let context = bidi.call("browsingContext.create", create).await?["context"]
            .as_str()
            .ok_or("the browser gave no page")?
            .to_owned();
        let events = bidi.subscribe(&context);
        let contexts = json!([context]);
        bidi.call(
            "session.subscribe",
            json!({"events": BIDI_EVENTS, "contexts": contexts}),
        )
        .await?;
        bidi.call(
            "network.addIntercept",
            json!({"phases": ["beforeRequestSent"], "contexts": contexts}),
        )
        .await?;
        bidi.call(
            "network.addDataCollector",
            json!({"dataTypes": ["request"], "maxEncodedDataSize": MAX_RESOURCE_BYTES, "contexts": contexts}),
        )
        .await?;
        bidi.call(
            "script.addPreloadScript",
            json!({"functionDeclaration": format!("() => {{ {SAME_TAB} }}"), "contexts": contexts}),
        )
        .await?;
        bidi.call(
            "browsingContext.setViewport",
            json!({"context": context, "viewport": {"width": VIEWPORT.0, "height": VIEWPORT.1}}),
        )
        .await?;
        let (status, watched) = watch::channel(Status::new());
        let log = Log::default();
        let refused: Refused = Arc::default();
        let link = PageLink::Bidi {
            bidi: bidi.clone(),
            context: context.clone(),
        };
        let driver = tokio::spawn(drive_bidi(
            BidiDriver {
                bidi: bidi.clone(),
                context: context.clone(),
                http,
                shared,
                log: Arc::clone(&log),
                status,
                refused: Arc::clone(&refused),
                listing: self.listing.clone(),
            },
            events,
        ))
        .abort_handle();
        Ok(Page {
            screen: Screen::new(link.clone()),
            link,
            target: context,
            status: watched,
            driver,
            log,
            refused,
            lent: false,
        })
    }
}

/// The events a Firefox page follows.
const BIDI_EVENTS: [&str; 7] = [
    "network.beforeRequestSent",
    "browsingContext.navigationStarted",
    "browsingContext.load",
    "browsingContext.navigationFailed",
    "browsingContext.fragmentNavigated",
    "browsingContext.downloadWillBegin",
    "browsingContext.downloadEnd",
];

impl Drop for Context {
    fn drop(&mut self) {
        // The profile's own context is kept with its cookies.
        let Some(id) = self.id.take() else { return };
        let link = self.link.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = match link {
                    Link::Cdp(cdp) => {
                        cdp.call("Target.disposeBrowserContext", json!({"browserContextId": id}), None)
                            .await
                    }
                    Link::Bidi(bidi) => bidi.call("browser.removeUserContext", json!({"userContext": id})).await,
                };
            });
        }
    }
}

/// Where a page stands: loading, requests being answered, the last thing that happened.
#[derive(Clone, Debug)]
struct Status {
    loading: bool,
    inflight: usize,
    last: Instant,
    closed: bool,
}

impl Status {
    fn new() -> Self {
        Self {
            loading: false,
            inflight: 0,
            last: Instant::now(),
            closed: false,
        }
    }
}

/// Why the last document a Firefox page asked for was refused (`DevTools` says it in the navigation's answer; `BiDi`
/// does not wait for it).
type Refused = Arc<Mutex<Option<&'static str>>>;

/// One page. Its requests are answered by a task of its own until it is dropped.
pub(crate) struct Page {
    link: PageLink,
    target: String,
    status: watch::Receiver<Status>,
    driver: AbortHandle,
    log: Log,
    screen: Screen,
    refused: Refused,
    /// A tab of the person's, shared with the agent: closing it lets go of it and does not close it.
    lent: bool,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

impl Page {
    /// The JavaScript dialog the page has open, if it has one: until it is answered the page does nothing else.
    pub(crate) fn dialog(&self) -> Option<super::cdp::Dialog> {
        match &self.link {
            PageLink::Cdp { cdp, session } => cdp.dialog(session),
            PageLink::Bidi { .. } => None,
        }
    }

    /// Answers the open dialog (`accept` or dismiss it; `text` is what a `prompt` is given) and says which one it was.
    pub(crate) async fn answer_dialog(&self, accept: bool, text: Option<&str>) -> Result<super::cdp::Dialog, String> {
        let dialog = self.dialog().ok_or("no dialog is open on this page")?;
        let mut params = json!({"accept": accept});
        if let Some(text) = text {
            params["promptText"] = json!(text);
        }
        self.link.cdp("Page.handleJavaScriptDialog", params).await?;
        Ok(dialog)
    }

    /// Sends a command to the page.
    /// (A `DevTools` command: a Firefox page refuses it, see [`FIREFOX_LATER`].)
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.link.cdp(method, params).await
    }

    /// The browser's id of the page (also the id of its main frame).
    pub(crate) fn target(&self) -> &str {
        &self.target
    }

    /// Whether the page is fetching a document: a navigation began and its load event has not come yet.
    pub(crate) fn loading(&self) -> bool {
        self.status.borrow().loading
    }

    /// What a person sees of the page and does in it, usable without the conversation's lock.
    pub(crate) fn screen(&self) -> Screen {
        self.screen.clone()
    }

    /// Whether the person acted on the page since the agent's last snapshot of it.
    pub(crate) fn touched(&self) -> bool {
        self.screen.touched()
    }

    /// The address of the document the page last committed, if the browser told it.
    pub(crate) fn url(&self) -> Option<String> {
        self.screen.url()
    }

    /// Forgets the person's actions: the agent has just looked at the page again.
    pub(crate) fn untouch(&self) {
        self.screen.touched.store(false, Ordering::SeqCst);
    }

    /// The page's last requests, oldest first.
    pub(crate) fn network(&self) -> Vec<Value> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Whether the page is gone (closed, crashed, or its browser stopped).
    pub(crate) fn is_gone(&self) -> bool {
        self.status.borrow().closed || self.link.is_closed()
    }

    /// Goes to `url` and waits, within `limit`, for the page to settle. A page that came but did not settle in time is
    /// taken as it is.
    pub(crate) async fn navigate(&self, url: &str, limit: Duration) -> Result<(), String> {
        let deadline = Instant::now() + limit;
        if let PageLink::Bidi { bidi, context } = &self.link {
            *self.refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            let result = timeout(
                limit,
                bidi.call(
                    "browsingContext.navigate",
                    json!({"context": context, "url": url, "wait": "none"}),
                ),
            )
            .await
            .map_err(|_| format!("the page did not load within {} s", limit.as_secs()))?;
            let refused = || *self.refused.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // A document the host refused makes the navigation fail: the reason is the host's.
            if let Err(problem) = result {
                return Err(refused().map_or_else(
                    || format!("the browser could not open the page: {problem}"),
                    navigation_error,
                ));
            }
            self.settle(deadline.saturating_duration_since(Instant::now())).await;
            let refused = refused();
            return match refused {
                Some(problem) => Err(navigation_error(problem)),
                None => Ok(()),
            };
        }
        let result = timeout(limit, self.call("Page.navigate", json!({"url": url})))
            .await
            .map_err(|_| format!("the page did not load within {} s", limit.as_secs()))??;
        if let Some(problem) = result["errorText"].as_str().filter(|text| !text.is_empty()) {
            return Err(navigation_error(problem));
        }
        self.settle(deadline.saturating_duration_since(Instant::now())).await;
        Ok(())
    }

    /// Waits, within `limit`, until the page has stopped loading and made no request for [`QUIET`]; whether it did.
    pub(crate) async fn settle(&self, limit: Duration) -> bool {
        self.settle_since(None, limit).await
    }

    /// [`Page::settle`], the quiet counted from `since` at the earliest: after an action, a navigation it starts (a form
    /// sent, a link followed) begins a moment later, and the page must not be taken as settled before.
    pub(crate) async fn settle_since(&self, since: Option<Instant>, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut status = self.status.clone();
        loop {
            let now = status.borrow_and_update().clone();
            if now.closed {
                return false;
            }
            let last = since.map_or(now.last, |since| now.last.max(since));
            let idle = !now.loading && now.inflight == 0;
            // After an action, a page that has started nothing (no load, no request since) is settled once the short
            // grace has passed: a navigation or a request an action starts begins within a few milliseconds. Waiting
            // for the full quiet is for a page that is doing something.
            let quiet = match since {
                Some(since) if now.last <= since => ACTION_GRACE,
                _ => QUIET,
            };
            if idle && last.elapsed() >= quiet {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            let wake = if idle { (last + quiet).min(deadline) } else { deadline };
            tokio::select! {
                changed = status.changed() => if changed.is_err() { return false },
                () = sleep_until(wake) => {}
            }
        }
    }

    /// The value of a script run in the page (awaited when it is a promise).
    pub(crate) async fn evaluate(&self, expression: &str) -> Result<Value, String> {
        self.link.evaluate(expression).await
    }

    /// A left click at this place of the viewport, in CSS pixels, as real input (the page sees it as trusted).
    pub(crate) async fn click(&self, x: f64, y: f64) -> Result<(), String> {
        self.link.click(x, y).await
    }

    /// A double click at this place of the viewport, in CSS pixels: the page fires `dblclick`.
    pub(crate) async fn double_click(&self, x: f64, y: f64) -> Result<(), String> {
        self.link.double_click(x, y).await
    }

    /// Moves the pointer over this place (a hover, as the person's), in CSS pixels, as real input.
    pub(crate) async fn hover(&self, x: f64, y: f64) -> Result<(), String> {
        self.link.hover(x, y).await
    }

    /// Text typed where the focus is.
    pub(crate) async fn insert_text(&self, text: &str) -> Result<(), String> {
        self.link.insert_text(text).await
    }

    /// A key pressed where the focus is: its name, code, Windows key code and the text it types (see
    /// `actions::key`).
    pub(crate) async fn press(&self, key: (&str, &str, u32, &str)) -> Result<(), String> {
        self.link.press(key).await
    }

    /// A picture of the page, base64: PNG, or JPEG of this quality; the viewport, or the whole page within
    /// `full_page` (its largest width and height).
    pub(crate) async fn capture(&self, full_page: Option<(f64, f64)>, jpeg: Option<u8>) -> Result<String, String> {
        let size = match full_page {
            Some((max_width, max_height)) => {
                let size = self
                    .evaluate(
                        "[Math.max(document.documentElement.scrollWidth, document.body ? document.body.scrollWidth : 0), \
                          Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0)]",
                    )
                    .await?;
                Some((
                    size[0].as_f64().unwrap_or(1280.0).clamp(1.0, max_width),
                    size[1].as_f64().unwrap_or(800.0).clamp(1.0, max_height),
                ))
            }
            None => None,
        };
        let shot = match &self.link {
            PageLink::Cdp { .. } => {
                let mut params = json!({"format": if jpeg.is_some() { "jpeg" } else { "png" }});
                if let Some(quality) = jpeg {
                    params["quality"] = json!(quality);
                }
                if let Some((width, height)) = size {
                    params["captureBeyondViewport"] = json!(true);
                    params["clip"] = json!({"x": 0, "y": 0, "width": width, "height": height, "scale": 1});
                }
                self.call("Page.captureScreenshot", params).await?
            }
            PageLink::Bidi { bidi, context } => {
                let format = match jpeg {
                    Some(quality) => json!({"type": "image/jpeg", "quality": f64::from(quality) / 100.0}),
                    None => json!({"type": "image/png"}),
                };
                let mut params = json!({"context": context, "format": format});
                if let Some((width, height)) = size {
                    params["origin"] = json!("document");
                    params["clip"] = json!({"type": "box", "x": 0, "y": 0, "width": width, "height": height});
                }
                bidi.call("browsingContext.captureScreenshot", params).await?
            }
        };
        Ok(shot["data"].as_str().unwrap_or("").to_owned())
    }

    /// Closes the page.
    pub(crate) async fn close(&self) {
        // A tab the person shared is theirs: the agent lets go of it, and it stays open.
        if self.lent {
            return;
        }
        let _ = match &self.link {
            PageLink::Cdp { cdp, .. } => {
                cdp.call("Target.closeTarget", json!({"targetId": self.target}), None)
                    .await
            }
            PageLink::Bidi { bidi, context } => bidi.call("browsingContext.close", json!({"context": context})).await,
        };
    }
}

/// The agent a page is to be given, and the build behind it.
struct Agent {
    /// The agent a person's browser of the same version sends.
    text: String,
    /// The build it is: `157.0.8103.80`, where the agent Chrome publishes is reduced to `157.0.0.0`.
    full_version: String,
}

/// The agent a page is to be given: the one its own browser reports, when that one says it is not a person's. The
/// internal browser writes `HeadlessChrome/<version>` where a browser writes its name, and a search engine answers
/// that with its captcha (14.9d4g). `None` when the agent already reads as a person's (a browser in a window,
/// Firefox).
async fn desktop_agent(cdp: &Cdp) -> Option<Agent> {
    let version = cdp.call("Browser.getVersion", json!({}), None).await.ok()?;
    let agent = version["userAgent"].as_str()?;
    let full_version = version["product"]
        .as_str()
        .and_then(|product| product.split('/').nth(1))
        .unwrap_or_else(|| agent.split("Chrome/").nth(1).unwrap_or_default())
        .to_owned();
    Some(Agent {
        text: as_a_person_sends_it(agent)?,
        full_version,
    })
}

/// `agent` as a person's browser of the same version sends it, or `None` when it is one already.
fn as_a_person_sends_it(agent: &str) -> Option<String> {
    agent
        .contains("HeadlessChrome")
        .then(|| agent.replace("HeadlessChrome", "Chrome"))
}

/// The client hints that go with `agent`, a person's Chrome: what `navigator.userAgentData` answers and what the
/// `Sec-CH-UA` headers carry.
///
/// They are given with the agent, because the agent alone leaves both saying `HeadlessChrome` while
/// `navigator.userAgent` says Chrome: a page (a search engine) reads that disagreement as a robot without looking
/// any further (14.9d4i). The brands, the platform and the architecture are the ones Chrome of that version sends for
/// this machine.
fn client_hints(agent: &str, full_version: &str) -> Value {
    let version = full_version;
    let major = version.split('.').next().unwrap_or(version);
    let (platform, platform_version, mobile) = if agent.contains("Android") {
        ("Android", "14.0.0", true)
    } else if agent.contains("Windows NT") {
        ("Windows", "10.0.0", false)
    } else if agent.contains("Macintosh") {
        ("macOS", "14.0.0", false)
    } else {
        ("Linux", "6.0.0", false)
    };
    let (architecture, bitness) = if agent.contains("aarch64") || agent.contains("arm64") {
        ("arm", "64")
    } else if agent.contains("x86_64") || agent.contains("Win64") || agent.contains("Macintosh") {
        ("x86", "64")
    } else {
        ("x86", "32")
    };
    json!({
        "brands": [
            {"brand": "Chromium", "version": major},
            {"brand": "Google Chrome", "version": major},
            {"brand": "Not_A Brand", "version": "24"},
        ],
        "fullVersionList": [
            {"brand": "Chromium", "version": version},
            {"brand": "Google Chrome", "version": version},
            {"brand": "Not_A Brand", "version": "24.0.0.0"},
        ],
        "fullVersion": version,
        "platform": platform,
        "platformVersion": platform_version,
        "architecture": architecture,
        "model": "",
        "mobile": mobile,
        "bitness": bitness,
        "wow64": false,
    })
}

/// A key's value in `WebDriver`'s actions: the named keys are characters of their own (`WebDriver`, "Keyboard
/// actions"); a key that types a character is that character.
fn webdriver_key(name: &str) -> String {
    let code = match name {
        "Enter" => '\u{E007}',
        "Tab" => '\u{E004}',
        "Escape" => '\u{E00C}',
        "Backspace" => '\u{E003}',
        "Delete" => '\u{E017}',
        "ArrowUp" => '\u{E013}',
        "ArrowDown" => '\u{E015}',
        "ArrowLeft" => '\u{E012}',
        "ArrowRight" => '\u{E014}',
        "PageUp" => '\u{E00E}',
        "PageDown" => '\u{E00F}',
        "Home" => '\u{E011}',
        "End" => '\u{E010}',
        other => return other.to_owned(),
    };
    code.to_string()
}

/// What a failed navigation means for the model.
fn navigation_error(problem: &str) -> String {
    match problem {
        "net::ERR_ACCESS_DENIED" => {
            "the address is refused: the egress policy does not allow it, or it is a local address".to_owned()
        }
        "net::ERR_BLOCKED_BY_CLIENT" => {
            "the address is refused by the page's network policy (browser_get_network_policy)".to_owned()
        }
        "net::ERR_ABORTED" => {
            "the page did not open (an address that starts a download does this: browser_list_downloads)".to_owned()
        }
        other => format!("the browser could not open the page: {other}"),
    }
}

/// What the task of a page needs.
struct Driver {
    cdp: Cdp,
    session: String,
    target: String,
    http: EgressClient,
    shared: Shared,
    log: Log,
    status: watch::Sender<Status>,
    /// The address of the document the page last committed (`Page.frameNavigated`), for the panel.
    url: Arc<Mutex<Option<String>>>,
    /// The screencast's frames, for whoever watches.
    frames: broadcast::Sender<ViewFrame>,
    /// The last frame, for a watcher that comes while the page does not change.
    last: Arc<Mutex<Option<ViewFrame>>>,
}

/// Answers the page's requests and follows its loading, until its events end (the page or the browser is gone) or the
/// page is dropped.
async fn drive(driver: Driver, mut events: Subscription) {
    let gate = Arc::new(Semaphore::new(PARALLEL));
    let mut answers = JoinSet::new();
    let mut requests = 0_usize;
    let main = Some(driver.target.as_str());
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some((method, params)) = event else { break };
                // A frame of the screencast is not the page's activity: a watched page must still settle.
                if method == "Page.screencastFrame" {
                    driver.frame(&params);
                    continue;
                }
                match method.as_str() {
                    "Fetch.requestPaused" => {
                        let kind = params["resourceType"].as_str().unwrap_or("");
                        if kind == "Document" && params["frameId"].as_str() == main {
                            requests = 0; // A new page in the tab: its own count.
                        }
                        requests += 1;
                        let url = params["request"]["url"].as_str().unwrap_or("");
                        let refused = requests > MAX_REQUESTS
                            || driver
                                .shared
                                .policy
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .refuses(kind, url);
                        let answering = Answering {
                            cdp: driver.cdp.clone(),
                            http: driver.http.clone(),
                            session: driver.session.clone(),
                            gate: Arc::clone(&gate),
                            log: Arc::clone(&driver.log),
                            sequence: Arc::clone(&driver.shared.sequence),
                            shared: driver.shared.clone(),
                        };
                        answers.spawn(async move { answering.answer(&params, refused).await });
                    }
                    // The address the panel shows comes from the page's own navigation, not from a look: the link's target
                    // as soon as the browser is asked to go there, then the document it committed (a redirect's own
                    // address included), a watcher paying no round trip for it (14.9d4t).
                    "Page.frameRequestedNavigation"
                    | "Page.frameStartedNavigating"
                    | "Page.navigatedWithinDocument"
                        if params["frameId"].as_str() == main =>
                    {
                        driver.remember_url(params["url"].as_str());
                    }
                    "Page.frameNavigated" if params["frame"]["id"].as_str() == main => {
                        driver.remember_url(params["frame"]["url"].as_str());
                    }
                    "Page.frameStartedLoading" if params["frameId"].as_str() == main => {
                        driver.status.send_modify(|status| status.loading = true);
                    }
                    "Page.frameStoppedLoading" if params["frameId"].as_str() == main => {
                        driver.status.send_modify(|status| status.loading = false);
                    }
                    _ => {}
                }
                let inflight = answers.len();
                driver.status.send_modify(|status| {
                    status.inflight = inflight;
                    status.last = Instant::now();
                });
            }
            Some(_) = answers.join_next(), if !answers.is_empty() => {
                let inflight = answers.len();
                driver.status.send_modify(|status| {
                    status.inflight = inflight;
                    status.last = Instant::now();
                });
            }
        }
    }
    driver.status.send_modify(|status| status.closed = true);
}

impl Driver {
    /// Keeps the address of the document the page committed, for the panel.
    fn remember_url(&self, url: Option<&str>) {
        if let Some(url) = url {
            let mut kept = self.url.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            *kept = Some(url.to_owned());
        }
    }

    /// Acknowledges a frame (the browser sends the next one only then) and hands it to the watchers.
    fn frame(&self, params: &Value) {
        if let Some(id) = params["sessionId"].as_u64() {
            let (cdp, session) = (self.cdp.clone(), self.session.clone());
            tokio::spawn(async move {
                let _ = cdp
                    .call("Page.screencastFrameAck", json!({"sessionId": id}), Some(&session))
                    .await;
            });
        }
        let (Some(data), Some(width), Some(height)) = (
            params["data"].as_str(),
            params["metadata"]["deviceWidth"].as_f64(),
            params["metadata"]["deviceHeight"].as_f64(),
        ) else {
            return;
        };
        let frame = ViewFrame {
            jpeg_base64: data.to_owned(),
            width: css_pixels(width),
            height: css_pixels(height),
        };
        *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(frame.clone());
        // No watcher is not an error: the frame is dropped.
        let _ = self.frames.send(frame);
    }
}

/// A size in CSS pixels as the browser gives it (a float), rounded.
fn css_pixels(size: f64) -> u32 {
    // A page's size is a few thousand pixels at most: the cast cannot truncate anything meaningful.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pixels = size.max(0.0).round() as u32;
    pixels
}

/// How many frames wait for a slow watcher before the oldest are dropped.
const FRAMES: usize = 4;

/// What a person sees of a page and does in it: its screencast and its input, without the conversation's lock (the
/// agent may be acting on the page). Cheap to clone.
#[derive(Clone)]
pub(crate) struct Screen {
    link: PageLink,
    frames: broadcast::Sender<ViewFrame>,
    /// The last frame: the browser sends one only when the page changes.
    last: Arc<Mutex<Option<ViewFrame>>>,
    /// How many watch the screencast: it runs only while one does.
    watchers: Arc<AtomicUsize>,
    /// Starting and stopping the screencast one at a time, so a watcher leaving never stops it after another came.
    gate: Arc<tokio::sync::Mutex<()>>,
    /// Whether the person acted on the page since the agent's last snapshot.
    touched: Arc<AtomicBool>,
    /// The address of the document the page last committed, filled by the page's task.
    url: Arc<Mutex<Option<String>>>,
    /// Whether a Firefox page's pictures are being taken.
    /// The page's size in CSS pixels (a Firefox page's pictures are taken, not sent with their size).
    size: Arc<Mutex<(u32, u32)>>,
    /// The size the agent's view of the page has: what the page goes back to when the agent takes it over from the person.
    agent: Arc<Mutex<(u32, u32)>>,
    /// Whether a Firefox page's pictures are being taken.
    polling: Arc<AtomicBool>,
}

/// How often a watched Firefox page's picture is taken (`WebDriver BiDi` has no screencast).
const POLL: Duration = Duration::from_millis(250);

/// How long the browser may take to answer a command sent for the person: the panel's request never waits for ever.
const SCREEN_CALL: Duration = Duration::from_secs(10);

impl Screen {
    fn new(link: PageLink) -> Self {
        Self {
            link,
            frames: broadcast::channel(FRAMES).0,
            last: Arc::default(),
            watchers: Arc::default(),
            gate: Arc::default(),
            touched: Arc::default(),
            url: Arc::default(),
            size: Arc::new(Mutex::new(VIEWPORT)),
            agent: Arc::new(Mutex::new(VIEWPORT)),
            polling: Arc::default(),
        }
    }

    /// Within [`SCREEN_CALL`].
    async fn bounded<T>(&self, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        timeout(SCREEN_CALL, work)
            .await
            .map_err(|_| "the browser did not answer in time".to_owned())?
    }

    /// A left click, as the person's.
    pub(crate) async fn click(&self, x: f64, y: f64) -> Result<(), String> {
        self.bounded(self.link.click(x, y)).await
    }

    /// One step of the pointer, as the person's.
    pub(crate) async fn pointer(
        &self,
        phase: PointerPhase,
        x: f64,
        y: f64,
        button: u8,
        count: u32,
        held: u8,
    ) -> Result<(), String> {
        self.bounded(self.link.pointer(phase, x, y, button, count, held)).await
    }

    /// Text typed where the focus is.
    pub(crate) async fn insert_text(&self, text: &str) -> Result<(), String> {
        self.bounded(self.link.insert_text(text)).await
    }

    /// A key pressed where the focus is (see `actions::key`).
    pub(crate) async fn press(&self, key: (&str, &str, u32, &str)) -> Result<(), String> {
        self.bounded(self.link.press(key)).await
    }

    /// Goes to `url`, without waiting for it (the frames show it come).
    pub(crate) async fn navigate(&self, url: &str) -> Result<(), String> {
        match &self.link {
            PageLink::Cdp { .. } => self.call("Page.navigate", json!({"url": url})).await.map(|_| ()),
            PageLink::Bidi { bidi, context } => self
                .bounded(bidi.call(
                    "browsingContext.navigate",
                    json!({"context": context, "url": url, "wait": "none"}),
                ))
                .await
                .map(|_| ()),
        }
    }

    /// Back (`-1`) or forward (`1`) in the page's history.
    pub(crate) async fn history(&self, step: i64) -> Result<(), String> {
        match &self.link {
            PageLink::Cdp { .. } => {
                let history = self.call("Page.getNavigationHistory", json!({})).await?;
                let wanted = history["currentIndex"].as_i64().unwrap_or(0) + step;
                let entry = usize::try_from(wanted)
                    .ok()
                    .and_then(|wanted| history["entries"].get(wanted))
                    .and_then(|entry| entry["id"].as_i64())
                    .ok_or("there is no page to go to in the history")?;
                self.call("Page.navigateToHistoryEntry", json!({"entryId": entry}))
                    .await
                    .map(|_| ())
            }
            PageLink::Bidi { bidi, context } => self
                .bounded(bidi.call(
                    "browsingContext.traverseHistory",
                    json!({"context": context, "delta": step}),
                ))
                .await
                .map(|_| ())
                .map_err(|_| "there is no page to go to in the history".to_owned()),
        }
    }

    /// Loads the page again.
    pub(crate) async fn reload(&self) -> Result<(), String> {
        match &self.link {
            PageLink::Cdp { .. } => self.call("Page.reload", json!({})).await.map(|_| ()),
            PageLink::Bidi { bidi, context } => self
                .bounded(bidi.call("browsingContext.reload", json!({"context": context})))
                .await
                .map(|_| ()),
        }
    }

    /// A JPEG of the page as it is now, base64.
    async fn shot(&self) -> Result<String, String> {
        let shot = match &self.link {
            PageLink::Cdp { .. } => {
                self.call("Page.captureScreenshot", json!({"format": "jpeg", "quality": 70}))
                    .await?
            }
            PageLink::Bidi { bidi, context } => {
                self.bounded(bidi.call(
                    "browsingContext.captureScreenshot",
                    json!({"context": context, "format": {"type": "image/jpeg", "quality": 0.7}}),
                ))
                .await?
            }
        };
        Ok(shot["data"].as_str().unwrap_or("").to_owned())
    }

    /// Gives the watchers a picture, and keeps it for those who come next.
    fn show(&self, jpeg_base64: String) {
        let (width, height) = *self.size.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let frame = ViewFrame {
            jpeg_base64,
            width,
            height,
        };
        *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(frame.clone());
        let _ = self.frames.send(frame);
    }

    /// Takes a watched Firefox page's picture now and then, and sends it when it changed, until no one watches or
    /// the page is gone. One task at a time.
    fn poll(&self) {
        if self.polling.swap(true, Ordering::SeqCst) {
            return;
        }
        let screen = self.clone();
        tokio::spawn(async move {
            loop {
                while screen.watchers.load(Ordering::SeqCst) > 0 && !screen.link.is_closed() {
                    if let Ok(data) = screen.shot().await {
                        let same = screen
                            .last
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .as_ref()
                            .is_some_and(|last| last.jpeg_base64 == data);
                        if !same && !data.is_empty() {
                            screen.show(data);
                        }
                    }
                    sleep(POLL).await;
                }
                screen.polling.store(false, Ordering::SeqCst);
                // A watcher that came as this one stopped would find it still marked running: look once more.
                if screen.watchers.load(Ordering::SeqCst) == 0 || screen.polling.swap(true, Ordering::SeqCst) {
                    return;
                }
            }
        });
    }

    /// Sends a `DevTools` command to the page, within [`SCREEN_CALL`] (a Firefox page refuses it for now).
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        timeout(SCREEN_CALL, self.link.cdp(method, params))
            .await
            .map_err(|_| format!("the browser did not answer `{method}` in time"))?
    }

    /// Evaluates `expression` in the page and gives its value, within [`SCREEN_CALL`].
    pub(crate) async fn evaluate(&self, expression: &str) -> Result<Value, String> {
        timeout(SCREEN_CALL, self.link.evaluate(expression))
            .await
            .map_err(|_| "the browser did not answer in time".to_owned())?
    }

    /// Marks the page as used by the person: the agent's next action on it needs a new snapshot.
    pub(crate) fn touch(&self) {
        self.touched.store(true, Ordering::SeqCst);
    }

    /// Whether this is the screen of the page with this browser session.
    pub(crate) fn is(&self, other: &Self) -> bool {
        self.link.id() == other.link.id()
    }

    /// Starts the screencast (its frames come once the page paints); a Firefox page's pictures are taken instead.
    async fn start_screencast(&self) {
        match &self.link {
            PageLink::Cdp { .. } => {
                let _ = self
                    .call(
                        "Page.startScreencast",
                        json!({"format": "jpeg", "quality": 70, "everyNthFrame": 1}),
                    )
                    .await;
            }
            PageLink::Bidi { .. } => self.poll(),
        }
    }

    /// Stops the screencast (a Firefox page's pictures stop by themselves once no one watches).
    async fn stop_screencast(&self) {
        if let PageLink::Cdp { .. } = &self.link {
            let _ = self.call("Page.stopScreencast", json!({})).await;
        }
    }

    /// Whether the person acted on the page since the agent's last snapshot of it.
    pub(crate) fn touched(&self) -> bool {
        self.touched.load(Ordering::SeqCst)
    }

    /// The address of the document the page last committed, if the browser told it (a Firefox page's address is the
    /// host's own record instead).
    pub(crate) fn url(&self) -> Option<String> {
        self.url
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Gives the page the size the agent's view has, and keeps it: what it goes back to when the agent takes the page
    /// over from the person (14.9d4l).
    pub(crate) async fn resize_for_agent(&self, width: u32, height: u32) -> Result<(), String> {
        *self.agent.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (width, height);
        self.resize(width, height).await
    }

    /// Gives the page back the size the agent's view has, before it looks at it again: the person may have had it at the
    /// panel's size, and the snapshot the agent's next actions rest on must be taken at the size they act on.
    pub(crate) async fn back_to_agent(&self) -> Result<(), String> {
        let agent = *self.agent.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let size = *self.size.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if size == agent {
            return Ok(());
        }
        self.resize(agent.0, agent.1).await
    }

    /// Gives the page a new size in CSS pixels. A running screencast is started again: it keeps the size it began
    /// with, and sends no frame of the new one otherwise.
    pub(crate) async fn resize(&self, width: u32, height: u32) -> Result<(), String> {
        let _gate = self.gate.lock().await;
        match &self.link {
            PageLink::Cdp { .. } => {
                self.call(
                    "Emulation.setDeviceMetricsOverride",
                    json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false}),
                )
                .await?;
            }
            PageLink::Bidi { bidi, context } => {
                self.bounded(bidi.call(
                    "browsingContext.setViewport",
                    json!({"context": context, "viewport": {"width": width, "height": height}}),
                ))
                .await?;
            }
        }
        *self.size.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (width, height);
        if self.watchers.load(Ordering::SeqCst) == 0 {
            return Ok(());
        }
        self.stop_screencast().await;
        self.start_screencast().await;
        // A page that does not change paints no new frame: the watchers get a picture of the new size now.
        let data = self.shot().await?;
        if !data.is_empty() {
            self.show(data);
        }
        Ok(())
    }

    /// Watches the page: the last frame if there is one, then its frames from now on; the screencast started for the
    /// first watcher and stopped after the last.
    pub(crate) async fn watch(&self) -> Watching {
        let frames = self.frames.subscribe();
        {
            let _gate = self.gate.lock().await;
            if self.watchers.fetch_add(1, Ordering::SeqCst) == 0 {
                self.start_screencast().await;
            }
        }
        let first = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        Watching {
            screen: self.clone(),
            frames,
            first,
        }
    }
}

/// One watcher of a page's frames; the screencast stops when the last one is dropped.
pub(crate) struct Watching {
    screen: Screen,
    frames: broadcast::Receiver<ViewFrame>,
    /// The page's last frame when the watch began, given first.
    first: Option<ViewFrame>,
}

impl Watching {
    /// The next frame; `None` once the page is gone. A watcher that fell behind gets the newest.
    pub(crate) async fn next(&mut self) -> Option<ViewFrame> {
        if let Some(first) = self.first.take() {
            return Some(first);
        }
        loop {
            match self.frames.recv().await {
                Ok(frame) => return Some(frame),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    pub(crate) fn screen(&self) -> &Screen {
        &self.screen
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        if self.screen.watchers.fetch_sub(1, Ordering::SeqCst) == 1
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let screen = self.screen.clone();
            runtime.spawn(async move {
                let _gate = screen.gate.lock().await;
                if screen.watchers.load(Ordering::SeqCst) == 0 {
                    screen.stop_screencast().await;
                }
            });
        }
    }
}

/// What the task of a Firefox page needs.
struct BidiDriver {
    bidi: Bidi,
    context: String,
    http: EgressClient,
    shared: Shared,
    log: Log,
    status: watch::Sender<Status>,
    refused: Refused,
    listing: Option<Listing>,
}

/// Answers a Firefox page's requests and follows its loading, until its events end (the page or the browser is gone)
/// or the page is dropped.
async fn drive_bidi(driver: BidiDriver, mut events: bidi::Subscription) {
    let gate = Arc::new(Semaphore::new(PARALLEL));
    let mut answers = JoinSet::new();
    let mut requests = 0_usize;
    // A request is announced again on a retry: each is answered once. A redirect keeps the request's id and counts
    // up, so the next address is a request of its own.
    let mut seen: HashSet<(String, u64)> = HashSet::new();
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some((method, params)) = event else { break };
                let top = params["context"].as_str() == Some(driver.context.as_str());
                match method.as_str() {
                    "network.beforeRequestSent" if params["isBlocked"] == true => {
                        let request = &params["request"];
                        let Some(id) = request["request"].as_str() else { continue };
                        let key = (id.to_owned(), params["redirectCount"].as_u64().unwrap_or(0));
                        if !seen.insert(key.clone()) {
                            continue;
                        }
                        let kind = bidi::kind(request);
                        let document = kind == "Document" && top && params["navigation"].is_string();
                        if document {
                            requests = 0; // A new page in the tab: its own count.
                            seen.clear();
                            seen.insert(key);
                        }
                        requests += 1;
                        let url = request["url"].as_str().unwrap_or("");
                        let refused = requests > MAX_REQUESTS
                            || driver
                                .shared
                                .policy
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .refuses(kind, url);
                        let answering = BidiAnswering {
                            bidi: driver.bidi.clone(),
                            http: driver.http.clone(),
                            gate: Arc::clone(&gate),
                            log: Arc::clone(&driver.log),
                            sequence: Arc::clone(&driver.shared.sequence),
                            refused_document: document.then(|| Arc::clone(&driver.refused)),
                        };
                        let params = params.clone();
                        answers.spawn(async move { answering.answer(&params, kind, refused).await });
                    }
                    "browsingContext.downloadWillBegin" => {
                        if let Some(listing) = &driver.listing {
                            listing.begins(&driver.context, &params);
                        }
                    }
                    "browsingContext.downloadEnd" => {
                        if let Some(listing) = &driver.listing {
                            listing.ends(&params);
                        }
                    }
                    "browsingContext.navigationStarted" if top => {
                        driver.status.send_modify(|status| status.loading = true);
                    }
                    "browsingContext.load" | "browsingContext.navigationFailed" if top =>
                    {
                        driver.status.send_modify(|status| status.loading = false);
                    }
                    _ => {}
                }
                let inflight = answers.len();
                driver.status.send_modify(|status| {
                    status.inflight = inflight;
                    status.last = Instant::now();
                });
            }
            Some(_) = answers.join_next(), if !answers.is_empty() => {
                let inflight = answers.len();
                driver.status.send_modify(|status| {
                    status.inflight = inflight;
                    status.last = Instant::now();
                });
            }
        }
    }
    driver.status.send_modify(|status| status.closed = true);
}

/// What answering one request of a Firefox page needs.
struct BidiAnswering {
    bidi: Bidi,
    http: EgressClient,
    gate: Arc<Semaphore>,
    log: Log,
    sequence: Arc<AtomicU64>,
    /// For the page's document: where to say why it was refused.
    refused_document: Option<Refused>,
}

impl BidiAnswering {
    /// The request as `DevTools` gives it (headers as an object, the body as `postData`), for the one way of fetching;
    /// its body asked of the browser, which keeps it for us (`network.addDataCollector`).
    async fn asked(&self, request: &Value, id: &str, url: &str) -> Value {
        let mut headers: HashMap<String, String> = HashMap::new();
        for header in request["headers"].as_array().into_iter().flatten() {
            let (Some(name), Some(value)) = (header["name"].as_str(), bidi::header_text(&header["value"])) else {
                continue;
            };
            headers
                .entry(name.to_owned())
                .and_modify(|joined| {
                    joined.push_str(if name.eq_ignore_ascii_case("cookie") {
                        "; "
                    } else {
                        ", "
                    });
                    joined.push_str(&value);
                })
                .or_insert(value);
        }
        let mut asked = json!({"url": url, "method": request["method"], "headers": headers});
        if request["bodySize"].as_u64().unwrap_or(0) > 0
            && let Ok(data) = self
                .bidi
                .call("network.getData", json!({"dataType": "request", "request": id}))
                .await
        {
            match data["bytes"]["type"].as_str() {
                Some("string") => asked["postData"] = data["bytes"]["value"].clone(),
                Some("base64") => asked["postDataBase64"] = data["bytes"]["value"].clone(),
                _ => {}
            }
        }
        asked
    }

    /// Answers one request: refused, or fetched through the egress client (its body asked of the browser first) and
    /// handed back; and notes it in the page's log.
    async fn answer(&self, paused: &Value, kind: &'static str, refused: bool) {
        let request = &paused["request"];
        let Some(id) = request["request"].as_str() else { return };
        let url = request["url"].as_str().unwrap_or("");
        let mut entry = json!({
            "url": url.chars().take(LOG_URL).collect::<String>(),
            "method": request["method"].as_str().unwrap_or("GET"),
            "resource_type": kind,
        });
        let fail = |reason: &'static str| {
            if let Some(document) = &self.refused_document {
                *document.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reason);
            }
            self.bidi.call("network.failRequest", json!({"request": id}))
        };
        if refused {
            entry["stage"] = json!("refused");
            entry["error_text"] = json!("refused by the page's network policy, or not needed");
            note(&self.log, &self.sequence, entry);
            let _ = fail("net::ERR_BLOCKED_BY_CLIENT").await;
            return;
        }
        let Ok(_permit) = self.gate.acquire().await else { return };
        let asked = self.asked(request, id, url).await;
        let fetched = fetch(&self.http, &asked).await;
        match &fetched {
            Ok(fetched) => {
                entry["stage"] = json!("answered");
                entry["status_code"] = json!(fetched.status);
                if let Some(mime) = &fetched.mime {
                    entry["mime_type"] = json!(mime);
                }
            }
            Err(Failure::Denied) => {
                entry["stage"] = json!("denied");
                entry["error_text"] = json!("the egress policy does not allow it, or it is a local address");
            }
            Err(Failure::Failed) => {
                entry["stage"] = json!("failed");
                entry["error_text"] = json!("no answer, or one larger than 10 MiB");
            }
        }
        note(&self.log, &self.sequence, entry);
        // A redirect is handed back as it came, cookies and all: the browser follows it, and the next request is paused
        // and checked again.
        match fetched {
            Ok(fetched) => {
                let headers: Vec<Value> = fetched
                    .headers
                    .iter()
                    .filter_map(|header| Some(bidi::header(header["name"].as_str()?, header["value"].as_str()?)))
                    .collect();
                let reason = reqwest::StatusCode::from_u16(fetched.status)
                    .ok()
                    .and_then(|status| status.canonical_reason())
                    .unwrap_or("");
                let _ = self
                    .bidi
                    .call(
                        "network.provideResponse",
                        json!({
                            "request": id,
                            "statusCode": fetched.status,
                            "reasonPhrase": reason,
                            "headers": headers,
                            "body": {
                                "type": "base64",
                                "value": base64::engine::general_purpose::STANDARD.encode(&fetched.body),
                            },
                        }),
                    )
                    .await;
            }
            Err(Failure::Denied) => {
                let _ = fail("net::ERR_ACCESS_DENIED").await;
            }
            Err(Failure::Failed) => {
                let _ = fail("net::ERR_FAILED").await;
            }
        }
    }
}

/// Adds a request to a page's log, numbered, the oldest going when it is full.
fn note(log: &Log, sequence: &AtomicU64, mut entry: Value) {
    entry["seq"] = json!(sequence.fetch_add(1, Ordering::Relaxed));
    let mut log = log.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if log.len() >= LOG {
        log.pop_front();
    }
    log.push_back(entry);
}

/// What answering one request needs.
struct Answering {
    cdp: Cdp,
    http: EgressClient,
    session: String,
    gate: Arc<Semaphore>,
    log: Log,
    sequence: Arc<AtomicU64>,
    shared: Shared,
}

impl Answering {
    /// Answers one request the page made: refused, or fetched through the egress client and handed back; and notes it
    /// in the page's log.
    async fn answer(&self, paused: &Value, refused: bool) {
        let Some(id) = paused["requestId"].as_str() else { return };
        let kind = paused["resourceType"].as_str().unwrap_or("");
        let request = &paused["request"];
        let url = request["url"].as_str().unwrap_or("");
        let mut entry = json!({
            "url": url.chars().take(LOG_URL).collect::<String>(),
            "method": request["method"].as_str().unwrap_or("GET"),
            "resource_type": kind,
        });
        let fail = |reason: &'static str| {
            self.cdp.call(
                "Fetch.failRequest",
                json!({"requestId": id, "errorReason": reason}),
                Some(&self.session),
            )
        };
        if refused {
            entry["stage"] = json!("refused");
            entry["error_text"] = json!("refused by the page's network policy, or not needed");
            self.note(entry);
            let _ = fail("BlockedByClient").await;
            return;
        }
        let Ok(_permit) = self.gate.acquire().await else { return };
        let fetched = fetch(&self.http, request).await;
        match &fetched {
            Ok(fetched) => {
                entry["stage"] = json!("answered");
                entry["status_code"] = json!(fetched.status);
                if let Some(mime) = &fetched.mime {
                    entry["mime_type"] = json!(mime);
                }
            }
            Err(Failure::Denied) => {
                entry["stage"] = json!("denied");
                entry["error_text"] = json!("the egress policy does not allow it, or it is a local address");
            }
            Err(Failure::Failed) => {
                entry["stage"] = json!("failed");
                entry["error_text"] = json!("no answer, or one larger than 10 MiB");
            }
        }
        self.note(entry);
        let on = Some(self.session.as_str());
        // A redirect is handed back as it came (the client does not follow it), cookies and all: the browser follows it,
        // and the next request is paused and checked again.
        match fetched {
            Ok(fetched) => {
                // An attachment is a download: the browser announces it a moment later, and a wait rests on this mark
                // rather than on a delay, so a download that is coming is always waited for.
                if fetched.attachment {
                    self.shared.expect_download();
                }
                let _ = self
                    .cdp
                    .call(
                        "Fetch.fulfillRequest",
                        json!({
                            "requestId": id,
                            "responseCode": fetched.status,
                            "responseHeaders": fetched.headers,
                            "body": base64::engine::general_purpose::STANDARD.encode(&fetched.body),
                        }),
                        on,
                    )
                    .await;
            }
            Err(Failure::Denied) => {
                let _ = fail("AccessDenied").await;
            }
            Err(Failure::Failed) => {
                let _ = fail("Failed").await;
            }
        }
    }

    /// Adds a request to the log, numbered, the oldest going when it is full.
    fn note(&self, entry: Value) {
        note(&self.log, &self.sequence, entry);
    }
}

struct Fetched {
    status: u16,
    mime: Option<String>,
    headers: Vec<Value>,
    body: Vec<u8>,
    /// Whether the answer says it is a file to save rather than a page to show.
    attachment: bool,
}

enum Failure {
    Denied,
    Failed,
}

/// Headers the client sets itself, or that describe a connection and not the content.
fn hop(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "connection"
            | "keep-alive"
            | "transfer-encoding"
            | "upgrade"
            | "accept-encoding"
            | "content-encoding"
            | "proxy-connection"
            | "proxy-authorization"
    )
}

/// The request as the page made it, sent through the egress client.
async fn fetch(http: &EgressClient, request: &Value) -> Result<Fetched, Failure> {
    let url = request["url"].as_str().ok_or(Failure::Failed)?;
    let method =
        Method::from_bytes(request["method"].as_str().unwrap_or("GET").as_bytes()).map_err(|_| Failure::Failed)?;
    let mut headers = HeaderMap::new();
    if let Some(given) = request["headers"].as_object() {
        for (name, value) in given {
            if hop(name) {
                continue;
            }
            if let (Ok(name), Some(Ok(value))) = (
                HeaderName::from_bytes(name.as_bytes()),
                value.as_str().map(HeaderValue::from_str),
            ) {
                headers.insert(name, value);
            }
        }
    }
    let body: Option<Vec<u8>> = if let Some(text) = request["postData"].as_str() {
        Some(text.as_bytes().to_vec())
    } else {
        request["postDataBase64"]
            .as_str()
            .and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded).ok())
    };
    let send = |client: &EgressClient| {
        let mut outgoing = client
            .request(method.clone(), url)
            .headers(headers.clone())
            .timeout(Duration::from_secs(20));
        if let Some(body) = &body {
            outgoing = outgoing.body(body.clone());
        }
        outgoing.send()
    };
    let mut response = match send(http).await {
        Ok(response) => response,
        Err(SendError::Denied(_)) => return Err(Failure::Denied),
        Err(error) if error.is_http2_failure() => {
            // Some servers answer a recent browser's request in a way the HTTP/2 library refuses (YouTube's watch page: the
            // stream is reset with PROTOCOL_ERROR, and the page showed "This site can't be reached"); the same request over
            // HTTP/1.1 is answered normally. Everything else about the request, and the policy, stays.
            let h1 = http.http1_only().map_err(|_| Failure::Failed)?;
            match send(&h1).await {
                Ok(response) => response,
                Err(SendError::Denied(_)) => return Err(Failure::Denied),
                Err(_) => return Err(Failure::Failed),
            }
        }
        Err(_) => return Err(Failure::Failed),
    };
    let status = response.status().as_u16();
    let attachment = response
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim_start().to_ascii_lowercase().starts_with("attachment"));
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or(value).trim().to_owned());
    let headers = response
        .headers()
        .iter()
        .filter(|(name, _)| !hop(name.as_str()))
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| json!({"name": name.as_str(), "value": value}))
        })
        .collect();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Failed)? {
        if body.len() + chunk.len() > MAX_RESOURCE_BYTES {
            return Err(Failure::Failed);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Fetched {
        status,
        mime,
        headers,
        body,
        attachment,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        ANNOUNCEMENT, NetPolicy, NetworkPreset, Resources, Shared, as_a_person_sends_it, client_hints, glob, hop,
        navigation_error,
    };

    #[test]
    fn an_attachment_the_browser_never_announces_stops_being_waited_for() {
        use std::time::Duration;
        use tokio::time::Instant;
        let shared = Shared::of(Resources::Full);
        let now = Instant::now();
        shared.expect_download_at(now - ANNOUNCEMENT - Duration::from_secs(1));
        shared.expect_download_at(now - Duration::from_millis(500));
        assert_eq!(
            shared.expected_downloads_at(now),
            1,
            "the old one expired, the fresh one is still awaited"
        );
        assert_eq!(
            shared.expected_downloads_at(now + ANNOUNCEMENT),
            0,
            "and it expires in its turn"
        );
    }

    #[test]
    fn an_announcement_does_not_spend_itself_on_an_expired_attachment() {
        use std::time::Duration;
        use tokio::time::Instant;
        let now = Instant::now();
        let shared = Shared::of(Resources::Full);
        shared.expect_download_at(now - ANNOUNCEMENT - Duration::from_secs(1));
        shared.expect_download_at(now - Duration::from_millis(200));
        shared.download_began_at(now);
        assert_eq!(
            shared.expected_downloads_at(now),
            0,
            "the expired one went first, and the one that was coming was accounted for"
        );
        // Two awaited: an announcement takes the oldest, and the other is still awaited.
        let shared = Shared::of(Resources::Full);
        shared.expect_download_at(now - Duration::from_millis(300));
        shared.expect_download_at(now - Duration::from_millis(100));
        shared.download_began_at(now);
        assert_eq!(shared.expected_downloads_at(now), 1, "one of the two is still awaited");
        // Nothing awaited: an announcement has nothing to take.
        let shared = Shared::of(Resources::Full);
        shared.download_began_at(now);
        assert_eq!(
            shared.expected_downloads_at(now),
            0,
            "an announcement with nothing awaited is not an error"
        );
    }

    #[test]
    fn connection_headers_are_not_passed_on() {
        for name in [
            "Host",
            "content-length",
            "Accept-Encoding",
            "Content-Encoding",
            "Connection",
        ] {
            assert!(hop(name), "{name}");
        }
        for name in ["Accept", "Cookie", "Content-Type", "User-Agent", "Set-Cookie"] {
            assert!(!hop(name), "{name}");
        }
    }

    #[test]
    fn text_pages_refuse_what_is_seen_and_full_pages_only_reports_and_sockets() {
        let url = "https://example.test/x";
        for kind in ["Document", "Script", "XHR", "Fetch", "EventSource", "Other"] {
            assert!(
                !Resources::Text.refuses(kind, url) && !Resources::Full.refuses(kind, url),
                "{kind}"
            );
        }
        for kind in ["Image", "Media", "Font", "Stylesheet"] {
            assert!(
                Resources::Text.refuses(kind, url) && !Resources::Full.refuses(kind, url),
                "{kind}"
            );
        }
        for kind in ["Ping", "CSPViolationReport", "WebSocket"] {
            assert!(
                Resources::Text.refuses(kind, url) && Resources::Full.refuses(kind, url),
                "{kind}"
            );
        }
        let tracker = "https://www.google-analytics.com/collect?v=1";
        assert!(Resources::Lean.refuses("Script", tracker) && !Resources::Text.refuses("Script", tracker));
        assert!(!Resources::Lean.refuses("Script", "https://notgoogle-analytics.com/x"));
        assert_eq!(Resources::named("TEXT_ONLY"), Some(Resources::Text));
        assert_eq!(Resources::named("everything"), None);
        assert_eq!(Resources::Lean.name(), "aggressive");
    }

    #[test]
    fn patterns_match_with_stars_and_without_case() {
        assert!(glob("*.png*", "https://example.test/a/LOGO.PNG?v=2"));
        assert!(glob("*ads.example.com*", "https://ads.example.com/banner.js"));
        assert!(glob("https://example.test/*", "https://example.test/"));
        assert!(!glob("*.png", "https://example.test/a.png?v=2"), "the end must match");
        assert!(glob("https://example.test/exact", "https://example.test/exact"));
        assert!(!glob("https://example.test/exact", "https://example.test/exactly"));
        let mut policy = NetPolicy::of(Resources::Full);
        policy.blocked.push("*/private/*".to_owned());
        assert!(
            policy.refuses("XHR", "https://example.test/private/data")
                && !policy.refuses("XHR", "https://example.test/")
        );
    }

    #[test]
    fn network_presets_go_by_the_tools_names() {
        for preset in NetworkPreset::ALL {
            assert_eq!(NetworkPreset::named(preset.name()), Some(preset));
            assert_eq!(NetworkPreset::from(Resources::from(preset)), preset);
        }
        assert_eq!(NetworkPreset::named(" Text_Only "), Some(NetworkPreset::TextOnly));
        assert_eq!(NetworkPreset::named(""), Some(NetworkPreset::Default));
        assert_eq!(NetworkPreset::named("everything"), None);
        assert_eq!(Resources::from(NetworkPreset::Aggressive), Resources::Lean);
    }

    #[test]
    fn a_refused_address_says_why() {
        assert!(navigation_error("net::ERR_ACCESS_DENIED").contains("egress policy"));
        assert!(navigation_error("net::ERR_NAME_NOT_RESOLVED").contains("ERR_NAME_NOT_RESOLVED"));
    }

    #[test]
    fn the_headless_browsers_agent_is_given_as_a_persons_chromes_is() {
        let headless = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                        HeadlessChrome/157.0.4341.46 Safari/537.36";
        assert_eq!(
            as_a_person_sends_it(headless).as_deref(),
            Some(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/157.0.4341.46 Safari/537.36"
            ),
            "the same browser, the same version, the name a person's Chrome carries"
        );
        assert_eq!(
            as_a_person_sends_it("Mozilla/5.0 (X11; Linux x86_64) Chrome/157.0.0.0 Safari/537.36"),
            None,
            "a browser in a window sends a person's agent already"
        );
    }

    #[test]
    fn the_client_hints_say_chrome_and_not_headless_chrome() {
        let agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                     Chrome/157.0.4341.46 Safari/537.36";
        let hints = client_hints(agent, "157.0.8103.80");
        assert_eq!(hints["brands"][0]["brand"], "Chromium");
        assert_eq!(hints["brands"][1]["brand"], "Google Chrome");
        assert_eq!(hints["brands"][1]["version"], "157", "the major version in the brands");
        assert_eq!(
            hints["fullVersionList"][1]["version"], "157.0.8103.80",
            "the build the browser really is, not the 0.0.0 of its reduced agent"
        );
        assert_eq!(hints["fullVersion"], "157.0.8103.80");
        assert_eq!(hints["platform"], "Windows");
        assert_eq!(hints["bitness"], "64");
        assert!(
            !hints.to_string().contains("Headless"),
            "nothing left of the headless browser in the hints"
        );
        let mac = client_hints(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) \
             Chrome/157.0.0.0 Safari/537.36",
            "157.0.8103.80",
        );
        assert_eq!(mac["platform"], "macOS");
        assert_eq!(mac["architecture"], "x86");
    }
}
