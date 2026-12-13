//! The `browser_*` tools of a conversation, with the names and arguments of the Go runtime's.

use std::fmt::Write as _;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput, Typed, TypedTool};
use seshat_core_types::{ImageSource, ToolSpec};
use tokio::time::{Instant, sleep};

use super::render;
use super::session::{Conversation, Memo, NAVIGATION, Sessions};
use seshat_web_fetch::shared::mark;

/// The names of the `browser_*` tools, for a host to defer them behind `tool_search`.
pub const BROWSER_TOOLS: [&str; 22] = [
    "browser_open",
    "browser_navigate",
    "browser_snapshot",
    "browser_extract",
    "browser_screenshot",
    "browser_list_pages",
    "browser_select_page",
    "browser_close_page",
    "browser_wait",
    "browser_click",
    "browser_upload",
    "browser_hover",
    "browser_double_click",
    "browser_type",
    "browser_press",
    "browser_dialog",
    "browser_scroll",
    "browser_network_list",
    "browser_list_downloads",
    "browser_search_content",
    "browser_get_network_policy",
    "browser_set_network_policy",
];

/// The text and elements a snapshot gives when the model sets no limit (the Go runtime's).
const SNAPSHOT_TEXT: usize = 4_000;
const SNAPSHOT_ELEMENTS: usize = 40;
/// The most a snapshot may give.
const MAX_SNAPSHOT_TEXT: usize = 50_000;
const MAX_SNAPSHOT_ELEMENTS: usize = 200;
/// The text `browser_extract` gives when the model sets no limit, and the most it may.
const EXTRACT_TEXT: usize = 20_000;
const MAX_EXTRACT_TEXT: usize = 100_000;
/// The largest screenshot sent to the model.
const MAX_SCREENSHOT_BYTES: usize = 2 * 1024 * 1024;
/// The largest full page captured, in CSS pixels.
const MAX_FULL_PAGE: (f64, f64) = (4_000.0, 16_000.0);
/// How long `browser_wait` waits when the model says nothing, and the most it may.
const WAIT: u64 = 10_000;
const MAX_WAIT: u64 = 60_000;

/// Waits until the page's DOM has stopped mutating for a short while (SPAs that render after their fetch), bounded
/// so it never waits forever. Used after an action's network settle.
pub(crate) const DOM_QUIET: &str = r"(() => new Promise((resolve) => {
  const quiet = 200;
  const max = 1500;
  let timer = null;
  let observer = null;
  const finish = () => { if (observer) observer.disconnect(); if (timer) clearTimeout(timer); resolve(true); };
  try {
    observer = new MutationObserver(() => { if (timer) clearTimeout(timer); timer = setTimeout(finish, quiet); });
    if (document.documentElement) observer.observe(document.documentElement, { childList: true, subtree: true, attributes: true, characterData: true });
    else { resolve(true); return; }
  } catch (error) { resolve(true); return; }
  timer = setTimeout(finish, quiet);
  setTimeout(finish, max);
}))()";

/// What every tool of a conversation holds: the sessions and the conversation's key.
#[derive(Clone)]
pub(super) struct Handle {
    pub(super) sessions: Arc<Sessions>,
    key: String,
    budget: Arc<Mutex<Budget>>,
}

/// The browser calls of one turn (one set of tools): how many, and the last one and its repeats.
#[derive(Default)]
struct Budget {
    calls: usize,
    last: String,
    repeats: usize,
}

impl Handle {
    /// The conversation's key (its session's id).
    pub(super) fn key(&self) -> &str {
        &self.key
    }

    pub(super) fn conversation(&self) -> Arc<Conversation> {
        self.sessions.conversation(&self.key)
    }

    /// Counts a call against the turn's budget: at most [`TURN_CALLS`], the same call at most [`TURN_REPEATS`] times
    /// in a row (the Go runtime's limits, so a model that loops stops).
    pub(super) fn spend(&self, signature: String) -> Result<(), String> {
        let mut budget = self.budget.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if budget.calls >= TURN_CALLS {
            return Err(format!(
                "the {TURN_CALLS} browser calls of this turn are used: tell the person what was done and what is left"
            ));
        }
        if budget.last == signature {
            budget.repeats += 1;
        } else {
            budget.last = signature;
            budget.repeats = 1;
        }
        if budget.repeats > TURN_REPEATS {
            return Err(format!(
                "the same browser call {TURN_REPEATS} times in a row: it is not working, try another way"
            ));
        }
        budget.calls += 1;
        Ok(())
    }
}

/// The browser calls a turn may make, and how many times in a row the same one.
const TURN_CALLS: usize = 32;
const TURN_REPEATS: usize = 5;

/// The tools of one conversation, for one turn (they share that turn's budget).
pub(crate) fn all(sessions: &Arc<Sessions>, key: &str) -> Vec<Arc<dyn Tool>> {
    let handle = Handle {
        sessions: Arc::clone(sessions),
        key: key.to_owned(),
        budget: Arc::default(),
    };
    vec![
        web(Typed::new(Open(handle.clone()))),
        web(Typed::new(Navigate(handle.clone()))),
        web(Typed::new(Snapshot(handle.clone()))),
        web(Typed::new(Extract(handle.clone()))),
        web(Typed::new(Screenshot(handle.clone()))),
        web(Typed::new(ListPages(handle.clone()))),
        web(Typed::new(SelectPage(handle.clone()))),
        web(Typed::new(ClosePage(handle.clone()))),
        web(Typed::new(Wait(handle.clone()))),
        web(Typed::new(super::actions::Click(handle.clone()))),
        web(Typed::new(super::actions::Upload(handle.clone()))),
        web(Typed::new(super::actions::Hover(handle.clone()))),
        web(Typed::new(super::actions::DoubleClick(handle.clone()))),
        web(Typed::new(super::actions::Type(handle.clone()))),
        web(Typed::new(super::actions::Press(handle.clone()))),
        web(Typed::new(super::actions::AnswerDialog(handle.clone()))),
        web(Typed::new(super::actions::Scroll(handle.clone()))),
        web(Typed::new(super::inspect::NetworkList(handle.clone()))),
        web(Typed::new(super::inspect::ListDownloads(handle.clone()))),
        web(Typed::new(super::inspect::SearchContent(handle.clone()))),
        // The network policy is the person's own setting, not something a page said.
        Arc::new(Typed::new(super::inspect::GetPolicy(handle.clone()))),
        Arc::new(Typed::new(super::inspect::SetPolicy(handle))),
    ]
}

/// A tool of the browser, whose answer may carry what a page said: the mark goes before every answer, failures too
/// (their words come from the same place: an element's name, a title).
struct FromTheWeb(Arc<dyn Tool>);

impl Tool for FromTheWeb {
    fn spec(&self) -> &ToolSpec {
        self.0.spec()
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move { mark(self.0.call(input, ctx).await) })
    }

    fn read_only(&self) -> bool {
        self.0.read_only()
    }

    fn delegates(&self) -> bool {
        self.0.delegates()
    }
}

/// A tool of the browser, its answers marked.
fn web(tool: impl Tool + 'static) -> Arc<dyn Tool> {
    Arc::new(FromTheWeb(Arc::new(tool)))
}

/// Runs a tool's work, stopped when the call is cancelled; a problem becomes an error result.
pub(super) async fn guarded(ctx: &ToolContext, work: impl Future<Output = Result<ToolOutput, String>>) -> ToolOutput {
    tokio::select! {
        () = ctx.cancel.cancelled() => ToolOutput::error("the browser action was cancelled"),
        result = work => result.unwrap_or_else(ToolOutput::error),
    }
}

/// A result: what the model reads, and the same as data.
pub(super) fn answer(text: impl Into<String>, data: Value) -> ToolOutput {
    let mut output = ToolOutput::text(text);
    output.structured = Some(data);
    output
}

/// An address the browser may be sent to: `http` or `https`, allowed by the egress policy.
pub(super) fn checked_url(sessions: &Sessions, url: &str) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(format!("`{url}` is not an http or https address"));
    }
    sessions
        .http
        .policy()
        .check(url)
        .map_err(|error| error.message().to_owned())
}

/// A page in one line: `p1 (active) Title — address`.
pub(super) fn page_line(page: &Value) -> String {
    let mut line = page["id"].as_str().unwrap_or("").to_owned();
    if page["active"].as_bool() == Some(true) {
        line.push_str(" (active)");
    }
    let title = page["title"].as_str().unwrap_or("");
    if !title.is_empty() {
        let _ = write!(line, " {title} —");
    }
    let _ = write!(line, " {}", page["url"].as_str().unwrap_or(""));
    if let Some(opened) = page["opened"].as_array().filter(|opened| !opened.is_empty()) {
        line.push_str("; the page opened in the background (browser_select_page to work in one):");
        for tab in opened {
            match tab["error"].as_str() {
                Some(error) => {
                    let _ = write!(line, " {} (did not load: {error})", tab["url"].as_str().unwrap_or(""));
                }
                None => {
                    let _ = write!(
                        line,
                        " {} {}",
                        tab["id"].as_str().unwrap_or(""),
                        tab["url"].as_str().unwrap_or("")
                    );
                }
            }
        }
    }
    if page["human_check"].as_bool() == Some(true) {
        let _ = write!(
            line,
            "
{}",
            super::challenge::ADVICE
        );
    }
    line
}

// ---- browser_open ----

/// The arguments of `browser_open`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OpenArgs {
    /// Optional URL to open. Defaults to about:blank.
    url: Option<String>,
    /// Open the page behind the one in use instead of making it the active one: it loads and is listed, and the actions
    /// that follow still act on the page you were on, until `browser_select_page` brings the new one forward.
    background: Option<bool>,
    /// Open the page in the person's own signed-in browser session instead of the clean one (only inside Seshat Studio). They
    /// are asked first, and every site they are signed in to takes the agent for them: use it only when the task needs their
    /// account.
    signed_in: Option<bool>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

struct Open(Handle);

impl TypedTool for Open {
    type Args = OpenArgs;

    fn name(&self) -> &'static str {
        "browser_open"
    }

    fn description(&self) -> &'static str {
        "Open a new page in this conversation's browser (it keeps its cookies across turns), optionally at a URL, or \
         behind the page in use with background. With signed_in the page opens in the person's own signed-in session \
         instead (they are asked first; only inside Seshat Studio). Use it to start browsing; then browser_snapshot \
         shows the page and its elements."
    }

    async fn run(&self, args: OpenArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let url = args.url.filter(|url| !url.trim().is_empty() && url != "about:blank");
            if let Some(url) = &url {
                checked_url(&self.0.sessions, url)?;
            }
            let conversation = self.0.conversation();
            let signed_in = args.signed_in.unwrap_or(false);
            if signed_in {
                super::gate::lend_session(ctx, &conversation.trusted, url.as_deref()).await?;
            }
            let mut state = conversation.state.lock().await;
            let index = state
                .open_page(
                    &self.0.sessions,
                    url.as_deref(),
                    !args.background.unwrap_or(false),
                    signed_in,
                )
                .await?;
            state.refresh(index).await;
            let mut page = state.info(index);
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let p = &state.tabs[index].page;
                if !super::actions::wait_for_text(p, text, std::time::Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after opening",
                        page_line(&page)
                    ));
                }
                state.refresh(index).await;
                page = state.info(index);
            }
            Ok(answer(format!("Opened browser page {}", page_line(&page)), page))
        })
        .await
    }
}

// ---- browser_navigate ----

/// The arguments of `browser_navigate`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NavigateArgs {
    /// Target URL to navigate to.
    url: String,
    /// Optional target page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

struct Navigate(Handle);

impl TypedTool for Navigate {
    type Args = NavigateArgs;

    fn name(&self) -> &'static str {
        "browser_navigate"
    }

    fn description(&self) -> &'static str {
        "Navigate a browser page to a URL and wait for it to settle. If page_id is omitted, the active page is used. Use \
         this after browser_open or browser_select_page."
    }

    async fn run(&self, args: NavigateArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            checked_url(&self.0.sessions, &args.url)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            state.tabs[index].page.navigate(&args.url, NAVIGATION).await?;
            state.tabs[index].revision = None;
            state.activate(index);
            state.refresh(index).await;
            let mut page = state.info(index);
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let p = &state.tabs[index].page;
                if !super::actions::wait_for_text(p, text, std::time::Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after navigating",
                        page_line(&page)
                    ));
                }
                state.refresh(index).await;
                page = state.info(index);
            }
            Ok(answer(format!("Navigated browser page {}", page_line(&page)), page))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_snapshot ----

/// The arguments of `browser_snapshot`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SnapshotArgs {
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional maximum number of text characters to return. Default 4000.
    max_text: Option<usize>,
    /// Optional maximum number of interactive elements to enumerate. Default 40.
    max_elements: Option<usize>,
    /// Whether to read the page's accessibility tree, which names the elements the DOM does not (a field named by the
    /// label that wraps it, a button named by an image). Left out, it is read only when an element came back with no
    /// name; `true` reads it always, `false` never. It costs two more protocol calls and the whole DOM serialised, the
    /// heaviest part of a snapshot on a large page. Chromium only.
    accessibility: Option<bool>,
    /// Words to look for instead of listing the page's first elements: only the visible interactive elements whose name,
    /// text, value, role or address hold every word (any case) come back, from the whole page, not its first 40. The page's
    /// text and headings are left out unless `max_text` asks for them. Use it to reach one control on a large page.
    find: Option<String>,
    /// Instead of the whole page, only what changed since the last snapshot of this page: the elements that appeared, changed
    /// or went, and the text that is new. An element that is not listed is as it was and keeps the id it had; the revision
    /// is new. Left for a page without an earlier snapshot, or at another address, it gives the whole snapshot.
    changes: Option<bool>,
    /// With `find` or alone: only the elements of this role (`button`, `link`, `checkbox`, `input:text`, `select`...).
    role: Option<String>,
}

/// The JavaScript a page is read and acted on with, shared by the snapshot, the re-identification, the focus of a
/// field and the place of an element: the interactive selectors, what is visible, the accessible name (which resolves
/// `aria-labelledby` where the element lives), the role, and the walk over shadow roots and same-origin frames. One
/// copy, so that a snapshot and an action can never disagree about a name, a role or an element they can reach.
pub(super) const PAGE_HELPERS: &str = r#"
  const normalize = (value, max) => String(value || "").replace(/\s+/g, " ").trim().slice(0, max);
  const interactive = 'a[href],button,input:not([type="hidden"]),textarea,select,summary,[role="button"],[role="link"],' +
    '[role="checkbox"],[role="radio"],[role="tab"],[role="menuitem"],[role="switch"],[role="option"],' +
    '[role="combobox"],[role="textbox"],[contenteditable=""],[contenteditable="true"]';
  const visible = (node) => {
    const rect = node.getBoundingClientRect();
    if (rect.width <= 0 && rect.height <= 0) return false;
    const style = getComputedStyle(node);
    return style.visibility !== "hidden" && style.display !== "none";
  };
  const rootOf = (node) => (node.getRootNode ? node.getRootNode() : node.ownerDocument);
  const label = (node) => {
    const root = rootOf(node);
    const labelled = node.id && root.querySelector ? root.querySelector('label[for="' + CSS.escape(node.id) + '"]') : null;
    // aria-labelledby points at the element(s) that name this one; ones of a shadow root are found in that root.
    const labelledBy = node.getAttribute("aria-labelledby");
    const byId = (id) => (root.getElementById ? root.getElementById(id) : null);
    const labelledByText = labelledBy
      ? labelledBy.split(/\s+/).map(byId).filter(Boolean).map((el) => el.innerText || el.textContent || "").join(" ")
      : "";
    // A label that wraps the control (`<label><input type="checkbox"> Terms</label>`) names it too, `for` or not.
    const wrapping = node.labels && node.labels.length ? node.labels[0].innerText : "";
    return node.getAttribute("aria-label") || labelledByText || (labelled && labelled.innerText) || wrapping || node.innerText || node.placeholder ||
      node.getAttribute("title") || node.getAttribute("alt") || node.getAttribute("name") ||
      (node.type === "submit" || node.type === "button" ? node.value : "") || "";
  };
  const roleOf = (node) => {
    const tag = node.tagName.toLowerCase();
    const type = tag === "input" ? (node.getAttribute("type") || "text").toLowerCase() : "";
    return node.getAttribute("role") || (type ? tag + ":" + type : tag);
  };
  // Collect from the document, its shadow roots and its same-origin iframes, so that components built with
  // Web Components or embedded documents are not invisible to the snapshot.
  const collect = (root) => {
    const found = [];
    try { found.push(...Array.from(root.querySelectorAll ? root.querySelectorAll(interactive) : [])); } catch (error) {}
    const nodes = root.querySelectorAll ? Array.from(root.querySelectorAll("*")) : [];
    for (const node of nodes) {
      if (node.shadowRoot) found.push(...collect(node.shadowRoot));
    }
    const frames = root.querySelectorAll ? Array.from(root.querySelectorAll("iframe")) : [];
    for (const frame of frames) {
      try {
        if (frame.contentDocument) found.push(...collect(frame.contentDocument));
      } catch (error) {}
    }
    return found;
  };
  // The element a snapshot marked, wherever it lives: the page's own tree first (one lookup), then the shadow roots
  // and the frames a component or an embedded document keeps it in.
  const marked = (id) => {
    const quick = document.querySelector('[data-seshat-ref="' + CSS.escape(id) + '"]');
    if (quick) return quick;
    const seen = new Set();
    for (const node of collect(document)) {
      if (seen.has(node)) continue;
      seen.add(node);
      if (node.getAttribute("data-seshat-ref") === id) return node;
    }
    return null;
  };

"#;

/// `template` with [`PAGE_HELPERS`] in place of `__HELPERS__`: one copy of a page's rules for every script.
pub(super) fn page_script(template: &str) -> String {
    template.replace("__HELPERS__", PAGE_HELPERS)
}

/// The script of a snapshot: marks the visible interactive elements `e1`, `e2`... (`data-seshat-ref`, the marks of the
/// last snapshot removed first) and returns them with the page's text and headings. Never gives a password's value.
const SNAPSHOT: &str = r#"(maxText, maxElements, find, wantedRole, keep) => {
__HELPERS__
  const found = collect(document);
  for (const old of found) old.removeAttribute("data-seshat-ref");
  for (const old of document.querySelectorAll("[data-seshat-ref]")) old.removeAttribute("data-seshat-ref");
  const seenNodes = new Set();
  const all = found.filter((node) => {
    if (seenNodes.has(node)) return false;
    seenNodes.add(node);
    return true;
  }).filter(visible).filter((node) => {
    const words = String(find || "").toLowerCase().split(/\s+/).filter(Boolean);
    const wanted = String(wantedRole || "").toLowerCase();
    if (!words.length && !wanted) return true;
    const tag = node.tagName.toLowerCase();
    const type = tag === "input" ? (node.getAttribute("type") || "text").toLowerCase() : "";
    if (wanted) {
      const kinds = [roleOf(node), node.getAttribute("role") || "", tag, type, tag === "a" ? "link" : "", tag === "textarea" ? "textbox" : ""];
      if (!kinds.some((kind) => kind.toLowerCase() === wanted)) return false;
    }
    const shown = type === "password" ? "" : (typeof node.value === "string" ? node.value : "");
    const hay = [roleOf(node), label(node), node.innerText, shown, node.placeholder, tag === "a" ? node.href : ""]
      .join(" ").toLowerCase();
    return words.every((word) => hay.includes(word));
  });
  // A search puts first the elements whose name is the phrase, then those whose name holds it, then the rest (the words
  // spread over name, text and address), so that the element asked for is not behind its look-alikes.
  const phrase = String(find || "").toLowerCase().replace(/\s+/g, " ").trim();
  if (phrase) {
    const rank = (node) => {
      const name = normalize(label(node), 300).toLowerCase();
      return name === phrase ? 0 : name.includes(phrase) ? 1 : 2;
    };
    const ranked = all.map((node, order) => ({ node, order, rank: rank(node) }));
    ranked.sort((a, b) => a.rank - b.rank || a.order - b.order);
    all.splice(0, all.length, ...ranked.map((entry) => entry.node));
  }
  const closed = ["button", "submit", "reset", "checkbox", "radio", "image", "file", "range", "color"];
  // A change view keeps the id an element had in the last snapshot (same role and name, in order), and gives the new ones
  // the numbers after the largest, so that what is not listed as changed can still be acted on by the id it had.
  const kept = new Map();
  let top = 0;
  for (const [key, id] of keep || []) {
    if (!kept.has(key)) kept.set(key, []);
    kept.get(key).push(id);
    top = Math.max(top, Number(id.slice(1)) || 0);
  }
  const elements = all.slice(0, maxElements).map((node, index) => {
    const pool = keep ? kept.get(roleOf(node) + "|" + normalize(label(node), 120)) : null;
    const id = pool && pool.length ? pool.shift() : "e" + (keep ? ++top : index + 1);
    node.setAttribute("data-seshat-ref", id);
    const tag = node.tagName.toLowerCase();
    const type = tag === "input" ? (node.getAttribute("type") || "text").toLowerCase() : "";
    const editable = node.isContentEditable || tag === "textarea" || tag === "select" ||
      (tag === "input" && !closed.includes(type));
    const element = {
      id,
      role: roleOf(node),
      name: normalize(label(node), 120),
      text: normalize(node.innerText, 120),
      editable,
      disabled: !!node.disabled || node.getAttribute("aria-disabled") === "true",
    };
    if (tag === "a") element.href = node.href;
    if (type === "checkbox" || type === "radio") element.checked = node.checked;
    if (tag === "select") {
      const chosen = node.options[node.selectedIndex];
      element.value = normalize(chosen ? chosen.text : "", 120);
    } else if (editable && type !== "password" && typeof node.value === "string" && node.value) {
      element.value = normalize(node.value, 120);
    }
    return element;
  });
  const headings = maxText === 0 ? [] : Array.from(document.querySelectorAll("h1,h2,h3,h4"))
    .map((node) => ({ level: Number(node.tagName.slice(1)) || 1, text: normalize(node.innerText, 160) }))
    .filter((heading) => heading.text)
    .slice(0, 12);
  const text = normalize(document.body ? document.body.innerText : "", maxText + 1);
  // The text by lines, for a change view; a last line the cut left half is dropped.
  let raw = String(document.body ? document.body.innerText : "");
  if (raw.length > maxText) raw = raw.slice(0, maxText).replace(/\n[^\n]*$/, "");
  return {
    url: location.href,
    title: document.title,
    text: text.slice(0, maxText),
    raw,
    truncated: text.length > maxText,
    elements,
    more_elements: Math.max(0, all.length - elements.length),
    headings,
  };
}"#;

/// An element in one line: `e3 input:text "Search" value "rust" (editable)`.
fn element_line(element: &Value) -> String {
    let text = |key: &str| element[key].as_str().unwrap_or("").to_owned();
    let mut line = format!("{} {}", text("id"), text("role"));
    let name = text("name");
    if !name.is_empty() {
        let _ = write!(line, " \"{name}\"");
    }
    let value = text("value");
    if !value.is_empty() {
        let _ = write!(line, " value \"{value}\"");
    }
    match element["checked"].as_bool() {
        Some(true) => line.push_str(" (checked)"),
        Some(false) => line.push_str(" (unchecked)"),
        None => {}
    }
    if element["editable"].as_bool() == Some(true) {
        line.push_str(" (editable)");
    }
    if element["disabled"].as_bool() == Some(true) {
        line.push_str(" (disabled)");
    }
    let href = text("href");
    if !href.is_empty() {
        let _ = write!(line, " → {href}");
    }
    line
}

/// A snapshot as the model reads it.
fn snapshot_text(page: &Value, revision: &str, payload: &Value, max_text: usize) -> String {
    let mut text = format!(
        "Page {}\nRevision: {revision} (an action names an element and this revision)\n",
        page_line(page)
    );
    if let Some(headings) = payload["headings"].as_array().filter(|headings| !headings.is_empty()) {
        text.push_str("\nHeadings:\n");
        for heading in headings {
            let level = usize::try_from(heading["level"].as_u64().unwrap_or(1)).unwrap_or(1);
            let _ = writeln!(text, "{} {}", "#".repeat(level), heading["text"].as_str().unwrap_or(""));
        }
    }
    let elements = payload["elements"].as_array().map_or(&[][..], Vec::as_slice);
    let more = payload["more_elements"].as_u64().unwrap_or(0);
    if elements.is_empty() {
        text.push_str(if max_text == 0 {
            "\nNo visible interactive element matches.\n"
        } else {
            "\nNo interactive element is visible.\n"
        });
    } else {
        let _ = writeln!(
            text,
            "\nInteractive elements ({} shown{}):",
            elements.len(),
            if more > 0 {
                format!(", {more} more: ask with a larger max_elements")
            } else {
                String::new()
            }
        );
        for element in elements {
            text.push_str(&element_line(element));
            text.push('\n');
        }
    }
    if max_text == 0 {
        return text;
    }
    let _ = write!(text, "\nText:\n{}", payload["text"].as_str().unwrap_or(""));
    if payload["truncated"].as_bool() == Some(true) {
        let _ = write!(
            text,
            "\n[... cut at {max_text} characters; ask again with a larger max_text, or use browser_extract]"
        );
    }
    text
}

/// The ids of the last snapshot as the script reads them: `[["role|name", "e3"], ...]`, or `null` for none.
fn keep_pairs(view: Option<&super::session::View>) -> String {
    view.map_or_else(
        || "null".to_owned(),
        |view| {
            let key = |e: &Value| {
                format!(
                    "{}|{}",
                    e["role"].as_str().unwrap_or(""),
                    e["name"].as_str().unwrap_or("")
                )
            };
            Value::Array(view.elements.iter().map(|e| json!([key(e), e["id"]])).collect()).to_string()
        },
    )
}

/// The lines of `after` (the page's text, one block to a line) that `before` does not hold, whitespace made even.
fn new_chunks(before: &str, after: &str) -> Vec<String> {
    let even = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    let known: std::collections::HashSet<String> = before.lines().map(even).collect();
    after
        .lines()
        .map(even)
        .filter(|line| !line.is_empty() && !known.contains(line))
        .collect()
}

/// What changed between the last snapshot and this one, as the model reads it: the elements that appeared, changed or
/// went (an element is the same one when it has the same id, which a change view keeps), and the text that is new.
fn changes_text(page: &Value, revision: &str, before: &super::session::View, payload: &Value) -> String {
    let now = payload["elements"].as_array().map_or(&[][..], Vec::as_slice);
    let mut text = format!(
        "Page {}\nRevision: {revision} (an action names an element and this revision)\n\
         Changes since the last snapshot; an element not listed is as it was and keeps its id.\n",
        page_line(page)
    );
    let find = |list: &[Value], id: &str| list.iter().find(|e| e["id"].as_str() == Some(id)).cloned();
    let same = |a: &Value, b: &Value| {
        ["role", "name", "value", "checked", "disabled", "href", "editable"]
            .iter()
            .all(|k| a[*k] == b[*k])
    };
    let (mut added, mut changed, mut removed, mut unchanged) = (Vec::new(), Vec::new(), Vec::new(), 0_usize);
    for element in now {
        match find(&before.elements, element["id"].as_str().unwrap_or("")) {
            None => added.push(element_line(element)),
            Some(old) if same(&old, element) => unchanged += 1,
            Some(old) => changed.push(format!("{}   (was: {})", element_line(element), element_line(&old))),
        }
    }
    for old in &before.elements {
        if find(now, old["id"].as_str().unwrap_or("")).is_none() {
            let name = old["name"].as_str().unwrap_or("");
            removed.push(format!(
                "{} {} \"{name}\"",
                old["id"].as_str().unwrap_or(""),
                old["role"].as_str().unwrap_or("")
            ));
        }
    }
    let _ = writeln!(text, "{unchanged} elements unchanged.");
    for (title, lines) in [("Appeared", &added), ("Changed", &changed), ("Gone", &removed)] {
        if !lines.is_empty() {
            let _ = writeln!(text, "\n{title}:");
            for line in lines.iter().take(60) {
                let _ = writeln!(text, "{line}");
            }
            if lines.len() > 60 {
                let _ = writeln!(text, "... and {} more", lines.len() - 60);
            }
        }
    }
    let fresh = new_chunks(&before.text, payload["raw"].as_str().unwrap_or(""));
    if fresh.is_empty() {
        text.push_str("\nNo new text.\n");
    } else {
        let joined = fresh.join("\n");
        let shown: String = joined.chars().take(1_500).collect();
        let _ = write!(text, "\nNew text:\n{shown}");
        if joined.chars().count() > 1_500 {
            text.push_str("\n[... cut]");
        }
    }
    text
}

/// Enrichment of a snapshot's roles and names from the accessibility tree, for a snapshot that asked for it.
/// Only fills in fields the DOM snapshot left empty, so the names a snapshot already found (and the actions that
/// re-identify an element by them) are unchanged by it.
/// Chromium-only: on Firefox `page.call` returns the existing "not yet" error and enrichment is skipped.
fn walk_dom(node: &Value, map: &mut std::collections::HashMap<i64, String>) {
    if let (Some(bid), Some(attrs)) = (node["backendNodeId"].as_i64(), node["attributes"].as_array()) {
        let mut i = 0;
        while i + 1 < attrs.len() {
            if attrs[i].as_str() == Some("data-seshat-ref") {
                if let Some(r) = attrs[i + 1].as_str() {
                    map.insert(bid, r.to_owned());
                }
                break;
            }
            i += 2;
        }
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            walk_dom(child, map);
        }
    }
    if let Some(shadow) = node["shadowRoots"].as_array() {
        for s in shadow {
            walk_dom(s, map);
        }
    }
    if let Some(content) = node["contentDocument"].as_object() {
        walk_dom(&Value::Object(content.clone()), map);
    }
}

async fn enrich_with_ax(page: &super::page::Page, payload: &mut Value) {
    // 1. Full DOM tree (pierce shadow roots) to map backendNodeId -> data-seshat-ref.
    let Ok(doc) = page
        .call("DOM.getDocument", serde_json::json!({"depth": -1, "pierce": true}))
        .await
    else {
        return;
    };
    let mut ref_by_backend: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    if let Some(root) = doc.get("root") {
        walk_dom(root, &mut ref_by_backend);
    }
    if ref_by_backend.is_empty() {
        return;
    }
    // 2. Accessibility tree.
    let Ok(ax) = page.call("Accessibility.getFullAXTree", serde_json::json!({})).await else {
        return;
    };
    let Some(nodes) = ax["nodes"].as_array() else {
        return;
    };
    // Build backendNodeId -> (role, name) from AX, keeping first non-empty.
    let mut ax_info: std::collections::HashMap<i64, (String, String)> = std::collections::HashMap::new();
    for n in nodes {
        if let Some(bid) = n["backendDOMNodeId"].as_i64() {
            if !ref_by_backend.contains_key(&bid) {
                continue;
            }
            let role = n["role"]["value"].as_str().unwrap_or("").to_owned();
            let name = n["name"]["value"].as_str().unwrap_or("").to_owned();
            let entry = ax_info.entry(bid).or_insert_with(|| (String::new(), String::new()));
            if entry.0.is_empty() && !role.is_empty() && role != "none" {
                entry.0 = role;
            }
            if entry.1.is_empty() && !name.is_empty() {
                entry.1 = name;
            }
        }
    }
    // 3. Apply to payload elements (only fill empties).
    if let Some(elements) = payload.get_mut("elements").and_then(|v| v.as_array_mut()) {
        for el in elements.iter_mut() {
            if let Some(id) = el["id"].as_str().map(str::to_owned) {
                // find backendNodeId for this ref
                // reverse lookup
                let mut found_bid: Option<i64> = None;
                for (bid, r) in &ref_by_backend {
                    if r == &id {
                        found_bid = Some(*bid);
                        break;
                    }
                }
                if let Some(bid) = found_bid
                    && let Some((role, name)) = ax_info.get(&bid)
                {
                    if el["role"].as_str().unwrap_or("").is_empty() && !role.is_empty() {
                        el["role"] = Value::String(role.clone());
                    }
                    if el["name"].as_str().unwrap_or("").is_empty() && !name.is_empty() {
                        el["name"] = Value::String(name.clone());
                    }
                }
            }
        }
    }
}

/// The `nodeId` of the node carrying `data-seshat-ref = wanted` in a `DOM.getDocument` tree, its shadow roots and its
/// content documents: what `DOM.querySelector` alone cannot reach.
pub(super) fn node_with_ref(node: &Value, wanted: &str) -> Option<i64> {
    if let Some(attributes) = node["attributes"].as_array()
        && attributes
            .chunks_exact(2)
            .any(|pair| pair[0].as_str() == Some("data-seshat-ref") && pair[1].as_str() == Some(wanted))
    {
        return node["nodeId"].as_i64();
    }
    for child in node["children"].as_array().into_iter().flatten() {
        if let Some(found) = node_with_ref(child, wanted) {
            return Some(found);
        }
    }
    for shadow in node["shadowRoots"].as_array().into_iter().flatten() {
        if let Some(found) = node_with_ref(shadow, wanted) {
            return Some(found);
        }
    }
    node["contentDocument"]
        .as_object()
        .and_then(|document| node_with_ref(&Value::Object(document.clone()), wanted))
}

struct Snapshot(Handle);

impl TypedTool for Snapshot {
    type Args = SnapshotArgs;

    fn name(&self) -> &'static str {
        "browser_snapshot"
    }

    fn description(&self) -> &'static str {
        "Capture a compact view of a browser page (or, with find and/or role, only the elements that match, from the whole page): its visible text, headings and interactive elements numbered e1, \
         e2..., with a revision. Use it after navigation or interaction to see the page before the next action; an \
         action names an element and this revision. Elements the DOM cannot name are named by the page's accessibility \
         tree, which is read when a name is missing (accessibility: false never reads it, true always does)."
    }

    // One read of the page, in order (arguments, script, names, memory of the view, answer): split, the steps would pass a
    // dozen values between them.
    #[allow(clippy::too_many_lines)]
    async fn run(&self, args: SnapshotArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            // A search for an element is not a look at the page: its text and headings come only when asked for.
            let searching = args.find.as_deref().is_some_and(|find| !find.trim().is_empty())
                || args.role.as_deref().is_some_and(|role| !role.trim().is_empty());
            let max_text = match args.max_text {
                None if searching => 0,
                other => other.unwrap_or(SNAPSHOT_TEXT).clamp(1, MAX_SNAPSHOT_TEXT),
            };
            let max_elements = args
                .max_elements
                .unwrap_or(if args.changes == Some(true) {
                    MAX_SNAPSHOT_ELEMENTS
                } else {
                    SNAPSHOT_ELEMENTS
                })
                .clamp(1, MAX_SNAPSHOT_ELEMENTS);
            let quoted =
                |value: &Option<String>| serde_json::to_string(value.as_deref().unwrap_or("")).unwrap_or_default();
            let (find, role) = (quoted(&args.find), quoted(&args.role));
            let want_changes = args.changes == Some(true) && !searching;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            // The page may have been the person's, at the panel's size: the agent takes it back at its own size before it
            // looks, so the snapshot its next actions rest on is the layout they will act on (14.9d4l).
            let before = if want_changes {
                state.tabs[index]
                    .view
                    .clone()
                    .filter(|view| view.url == state.tabs[index].url)
            } else {
                None
            };
            let keep = keep_pairs(before.as_ref());
            let mut payload = {
                let page = &state.tabs[index].page;
                if page.touched() {
                    page.screen().back_to_agent().await?;
                }
                page.evaluate(&format!(
                    "({})({max_text}, {max_elements}, {find}, {role}, {keep})",
                    page_script(SNAPSHOT)
                ))
                .await?
            };
            // The accessibility tree fills the names the DOM leaves empty. It is read when one is missing, or when the
            // call asks for it: on a page whose elements all have a name it would cost two protocol calls and the whole
            // DOM serialised for nothing, which is the heaviest part of a snapshot on a large page.
            let unnamed = payload["elements"].as_array().is_some_and(|elements| {
                elements
                    .iter()
                    .any(|element| element["name"].as_str().unwrap_or("").trim().is_empty())
            });
            let accessibility = args.accessibility.unwrap_or(unnamed);
            if accessibility {
                enrich_with_ax(&state.tabs[index].page, &mut payload).await;
            }
            let revision = state.next_revision();
            let tab = &mut state.tabs[index];
            payload["url"].as_str().unwrap_or("").clone_into(&mut tab.url);
            payload["title"].as_str().unwrap_or("").clone_into(&mut tab.title);
            tab.revision = Some(revision.clone());
            tab.page.untouch();
            tab.elements = payload["elements"]
                .as_array()
                .map(|elements| {
                    elements
                        .iter()
                        .filter_map(|element| {
                            Some(super::session::ElementRef {
                                id: element["id"].as_str()?.to_owned(),
                                role: element["role"].as_str().unwrap_or("").to_owned(),
                                name: element["name"].as_str().unwrap_or("").to_owned(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            state.activate(index);
            let page = state.info(index);
            let text = match &before {
                Some(before) => changes_text(&page, &revision, before, &payload),
                None if args.changes == Some(true) && !searching => format!(
                    "(No earlier snapshot of this page at this address to compare with: the whole page follows.)\n{}",
                    snapshot_text(&page, &revision, &payload, max_text)
                ),
                None => snapshot_text(&page, &revision, &payload, max_text),
            };
            if !searching {
                state.tabs[index].view = Some(super::session::View {
                    url: payload["url"].as_str().unwrap_or("").to_owned(),
                    elements: payload["elements"].as_array().cloned().unwrap_or_default(),
                    text: payload["raw"].as_str().unwrap_or("").to_owned(),
                });
            }
            let headings = payload["headings"]
                .as_array()
                .map(|headings| {
                    headings
                        .iter()
                        .filter_map(|heading| heading["text"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let tab = &state.tabs[index];
            let memo = Memo {
                page_id: tab.id.clone(),
                url: tab.url.clone(),
                title: tab.title.clone(),
                headings,
                text: payload["text"].as_str().unwrap_or("").to_owned(),
            };
            state.remember(memo);
            Ok(answer(
                text,
                json!({
                    "page": page,
                    "revision": revision,
                    "text": payload["text"],
                    "elements": payload["elements"],
                    "headings": payload["headings"],
                    "truncated": payload["truncated"],
                    "accessibility": accessibility,
                }),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_extract ----

/// The arguments of `browser_extract`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExtractArgs {
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional maximum number of text characters to return. Default 20000; at most 100000.
    max_text: Option<usize>,
}

struct Extract(Handle);

impl TypedTool for Extract {
    type Args = ExtractArgs;

    fn name(&self) -> &'static str {
        "browser_extract"
    }

    fn description(&self) -> &'static str {
        "Read a browser page as Markdown, as it is now (after its scripts and your actions): headings, links, lists \
         and tables, without menus and side panels. Use it to read content; browser_snapshot is for acting."
    }

    async fn run(&self, args: ExtractArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let max_text = args.max_text.unwrap_or(EXTRACT_TEXT).clamp(1, MAX_EXTRACT_TEXT);
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            let rendered = render::read(&state.tabs[index].page).await?;
            let title = seshat_web_fetch::shared::title_of(&rendered.html);
            let markdown = seshat_web_fetch::shared::to_markdown(&rendered.html);
            let tab = &mut state.tabs[index];
            rendered.final_url.clone_into(&mut tab.url);
            if let Some(title) = &title {
                title.clone_into(&mut tab.title);
            }
            let page = state.info(index);
            let total = markdown.chars().count();
            let memo = Memo {
                page_id: state.tabs[index].id.clone(),
                url: rendered.final_url.clone(),
                title: title.clone().unwrap_or_default(),
                headings: markdown
                    .lines()
                    .filter_map(|line| line.strip_prefix('#'))
                    .map(|heading| heading.trim_start_matches('#').trim().to_owned())
                    .take(12)
                    .collect(),
                text: markdown.chars().take(MAX_EXTRACT_TEXT).collect(),
            };
            state.remember(memo);
            let mut text = String::new();
            if let Some(title) = &title {
                let _ = writeln!(text, "# {title}");
            }
            let _ = writeln!(text, "Source: {}\n", rendered.final_url);
            text.extend(markdown.chars().take(max_text));
            if total > max_text {
                let _ = write!(
                    text,
                    "\n\n[... cut at {max_text} of {total} characters; ask again with a larger max_text, at most \
                     {MAX_EXTRACT_TEXT}]"
                );
            }
            Ok(answer(
                text,
                json!({"page": page, "chars": total, "truncated": total > max_text}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_screenshot ----

/// The arguments of `browser_screenshot`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScreenshotArgs {
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Whether to capture the full page instead of only the viewport.
    full_page: Option<bool>,
}

/// The bytes behind base64 text.
fn decoded_len(base64: &str) -> usize {
    let padding = base64.bytes().rev().take_while(|byte| *byte == b'=').count();
    (base64.len() / 4 * 3).saturating_sub(padding)
}

struct Screenshot(Handle);

impl Screenshot {
    /// The page as an image: PNG, else JPEG when the PNG is too large; `None` when even that is.
    async fn capture(page: &super::page::Page, full_page: bool) -> Result<Option<(String, String)>, String> {
        let full = full_page.then_some(MAX_FULL_PAGE);
        for (jpeg, media) in [(None, "image/png"), (Some(70), "image/jpeg")] {
            let data = page.capture(full, jpeg).await?;
            if decoded_len(&data) <= MAX_SCREENSHOT_BYTES {
                return Ok(Some((media.to_owned(), data)));
            }
        }
        Ok(None)
    }
}

impl TypedTool for Screenshot {
    type Args = ScreenshotArgs;

    fn name(&self) -> &'static str {
        "browser_screenshot"
    }

    fn description(&self) -> &'static str {
        "Take a screenshot of a browser page (the viewport, 1280x800, or the full page) and look at it. Use it when how \
         the page looks matters: layout, images, charts, a visual check. Like browser_snapshot, it shows the page at the \
         agent's own size; unlike it, it does not mark the person's changes as read: take a snapshot before acting again."
    }

    async fn run(&self, args: ScreenshotArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let full_page = args.full_page.unwrap_or(false);
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            // The page may be the person's, at the panel's size: the picture is of the agent's own view, the one its next
            // action will act on. Unlike a snapshot, this marks nothing read: the guard on the old elements stays (14.9d4m).
            let page = &state.tabs[index].page;
            if page.touched() {
                page.screen().back_to_agent().await?;
            }
            let shot = Self::capture(page, full_page).await?;
            state.refresh(index).await;
            let page = state.info(index);
            let Some((media_type, data)) = shot else {
                return Ok(answer(
                    format!(
                        "The screenshot of page {} is larger than {} MiB and was not sent; take the viewport only, or \
                         read the page with browser_snapshot",
                        page_line(&page),
                        MAX_SCREENSHOT_BYTES / 1024 / 1024
                    ),
                    json!({"page": page, "full_page": full_page, "truncated": true}),
                ));
            };
            let data_out = json!({
                "page": page,
                "mime_type": media_type,
                "bytes": decoded_len(&data),
                "full_page": full_page,
                "truncated": false,
            });
            let text = serde_json::to_string_pretty(&data_out).unwrap_or_default();
            let mut output = answer(text, data_out).with_image(ImageSource::Base64 { media_type, data });
            output.is_error = false;
            Ok(output)
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_list_pages ----

/// No arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NoArgs {}

struct ListPages(Handle);

impl TypedTool for ListPages {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "browser_list_pages"
    }

    fn description(&self) -> &'static str {
        "List the browser pages of this conversation, the active one marked, and the tabs the person shared with you (`s1`...). \
         Use it before selecting or closing a page."
    }

    async fn run(&self, args: NoArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            state.forget_gone();
            for index in 0..state.tabs.len() {
                state.refresh(index).await;
            }
            let pages: Vec<Value> = (0..state.tabs.len()).map(|index| state.info(index)).collect();
            let offers = state.shared_offers(&self.0.sessions, self.0.key()).await;
            let mut text = if pages.is_empty() {
                "No browser pages are open.".to_owned()
            } else {
                pages.iter().map(page_line).collect::<Vec<_>>().join("\n")
            };
            if !offers.is_empty() {
                text.push_str(
                    "\n\nTabs the person shared with you (browser_select_page takes one up, to read and act in it):",
                );
                for (id, tab) in &offers {
                    let _ = write!(text, "\n{id} {} — {}", tab.title, tab.url);
                }
            }
            let shared: Vec<Value> = offers
                .iter()
                .map(|(id, tab)| json!({"id": id, "title": tab.title, "url": tab.url}))
                .collect();
            Ok(answer(text, json!({"pages": pages, "shared": shared})))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_select_page ----

/// The arguments of `browser_select_page`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectArgs {
    /// Page ID to mark active.
    page_id: String,
}

struct SelectPage(Handle);

impl TypedTool for SelectPage {
    type Args = SelectArgs;

    fn name(&self) -> &'static str {
        "browser_select_page"
    }

    fn description(&self) -> &'static str {
        "Make a browser page the active one, the page the other browser tools use when no page_id is given. Use it after \
         browser_list_pages when several pages are open. Given the id of a tab the person shared (`s1`...), it takes that \
         tab up: you may read and act in it, in the person's own session; it is theirs, so closing it only lets go."
    }

    async fn run(&self, args: SelectArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            // A tab the person shared is taken up the first time it is named.
            let index = if state.tabs.iter().any(|tab| tab.id == args.page_id) {
                state.find(Some(&args.page_id))?
            } else {
                state
                    .adopt_shared(&self.0.sessions, self.0.key(), &args.page_id)
                    .await?
            };
            state.activate(index);
            state.refresh(index).await;
            let page = state.info(index);
            Ok(answer(format!("Selected browser page {}", page_line(&page)), page))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_close_page ----

/// The arguments of `browser_close_page`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CloseArgs {
    /// Optional page ID to close. Defaults to the active page.
    page_id: Option<String>,
}

struct ClosePage(Handle);

impl TypedTool for ClosePage {
    type Args = CloseArgs;

    fn name(&self) -> &'static str {
        "browser_close_page"
    }

    fn description(&self) -> &'static str {
        "Close a browser page. If page_id is omitted, the active page is closed. Use it when a page is no longer needed \
         (a conversation may have 5 open)."
    }

    async fn run(&self, args: CloseArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            let closed = state.tabs[index].id.clone();
            state.close_page(index).await;
            let data = json!({
                "closed": closed,
                "active_page_id": state.active,
                "page_count": state.tabs.len(),
            });
            let text = match &state.active {
                Some(active) => format!("Closed browser page {closed}; page {active} is active."),
                None => format!("Closed browser page {closed}; no page is open."),
            };
            Ok(answer(text, data))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_wait ----

/// The arguments of `browser_wait`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WaitArgs {
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text to wait for in the page body.
    text: Option<String>,
    /// Optional timeout in milliseconds. Default 10000; at most 60000.
    timeout_ms: Option<u64>,
}

struct Wait(Handle);

impl TypedTool for Wait {
    type Args = WaitArgs;

    fn name(&self) -> &'static str {
        "browser_wait"
    }

    fn description(&self) -> &'static str {
        "Wait for a browser page to settle (no loading, no request for a moment), or until its text contains a \
         given string. Use it between an action and a snapshot when the page needs time to update."
    }

    async fn run(&self, args: WaitArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let limit = Duration::from_millis(args.timeout_ms.unwrap_or(WAIT).clamp(100, MAX_WAIT));
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            let wanted = args.text.filter(|text| !text.is_empty());
            let found = if let Some(text) = &wanted {
                let check = format!(
                    "document.body ? document.body.innerText.includes({}) : false",
                    serde_json::to_string(text).unwrap_or_default()
                );
                let deadline = Instant::now() + limit;
                loop {
                    if state.tabs[index].page.evaluate(&check).await? == json!(true) {
                        break true;
                    }
                    if Instant::now() >= deadline {
                        break false;
                    }
                    sleep(Duration::from_millis(250)).await;
                }
            } else {
                let settled = state.tabs[index].page.settle(limit).await;
                let _ = state.tabs[index].page.evaluate(DOM_QUIET).await;
                settled
            };
            state.refresh(index).await;
            let page = state.info(index);
            let millis = limit.as_millis();
            match (&wanted, found) {
                (Some(text), false) => Err(format!(
                    "\"{text}\" did not appear on page {} within {millis} ms",
                    page_line(&page)
                )),
                (Some(text), true) => Ok(answer(
                    format!("\"{text}\" is on page {}", page_line(&page)),
                    json!({"page": page, "found": true}),
                )),
                (None, true) => Ok(answer(
                    format!("Page {} has settled", page_line(&page)),
                    json!({"page": page, "settled": true}),
                )),
                (None, false) => Ok(answer(
                    format!(
                        "Page {} is still busy after {millis} ms; it can be read as it is",
                        page_line(&page)
                    ),
                    json!({"page": page, "settled": false}),
                )),
            }
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
    use seshat_core_types::ToolSpec;

    use super::{decoded_len, element_line, snapshot_text, web};
    use seshat_web_fetch::shared::EXTERNAL;

    struct Says(&'static str, bool, ToolSpec);

    impl Says {
        fn new(text: &'static str, fails: bool) -> Self {
            Self(
                text,
                fails,
                ToolSpec::new("browser_says", "d", json!({"type": "object"})),
            )
        }
    }

    impl Tool for Says {
        fn spec(&self) -> &ToolSpec {
            &self.2
        }

        fn call<'a>(&'a self, _: Value, _: &'a ToolContext) -> ToolFuture<'a> {
            Box::pin(async move {
                if self.1 {
                    ToolOutput::error(self.0)
                } else {
                    ToolOutput::text(self.0)
                }
            })
        }

        fn read_only(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn what_a_page_answered_is_marked_as_written_by_others() {
        let ctx = ToolContext::new(std::env::temp_dir(), seshat_agent_tools::CancellationToken::new());
        let said = web(Says::new("Penguins live in the south.", false));
        let output = said.call(json!({}), &ctx).await;
        assert!(said.read_only(), "the tool behind keeps what it was");
        assert_eq!(output.content.len(), 3, "the mark, the text, the end");
        assert!(output.text_content().starts_with(EXTERNAL), "{}", output.text_content());
        assert!(output.text_content().contains("Penguins live in the south."));
        assert!(output.text_content().ends_with(seshat_web_fetch::shared::END));
        // A failure is marked too: an element's name or a title comes from the same place.
        let failed = web(Says::new("element e3 (button \"Buy\") is gone", true))
            .call(json!({}), &ctx)
            .await;
        assert!(failed.is_error);
        assert!(failed.text_content().starts_with(EXTERNAL), "{}", failed.text_content());
        // The structured data stays what a program reads, without the mark.
        let tool: Arc<dyn Tool> = web(Says::new("x", false));
        assert_eq!(tool.spec().name, "browser_says");
    }

    #[test]
    fn elements_read_as_one_line_each() {
        let link = json!({"id": "e1", "role": "a", "name": "Docs", "href": "https://example.test/docs"});
        assert_eq!(element_line(&link), "e1 a \"Docs\" → https://example.test/docs");
        let field = json!({"id": "e2", "role": "input:text", "name": "Search", "value": "rust", "editable": true});
        assert_eq!(
            element_line(&field),
            "e2 input:text \"Search\" value \"rust\" (editable)"
        );
        let box_ =
            json!({"id": "e3", "role": "input:checkbox", "name": "Remember", "checked": false, "disabled": true});
        assert_eq!(
            element_line(&box_),
            "e3 input:checkbox \"Remember\" (unchecked) (disabled)"
        );
    }

    #[test]
    fn a_snapshot_reads_page_revision_headings_elements_and_text() {
        let page = json!({"id": "p1", "url": "https://example.test/", "title": "Home", "active": true});
        let payload = json!({
            "text": "Welcome",
            "truncated": true,
            "headings": [{"level": 2, "text": "News"}],
            "elements": [{"id": "e1", "role": "button", "name": "Go"}],
            "more_elements": 3,
        });
        let text = snapshot_text(&page, "rev-4", &payload, 7);
        for part in [
            "Page p1 (active) Home — https://example.test/",
            "Revision: rev-4",
            "## News",
            "Interactive elements (1 shown, 3 more",
            "e1 button \"Go\"",
            "Text:\nWelcome",
            "cut at 7 characters",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn base64_length_gives_the_bytes() {
        assert_eq!(decoded_len("aGVsbG8="), 5);
        assert_eq!(decoded_len("aGVsbG8h"), 6);
        assert_eq!(decoded_len(""), 0);
    }
}
