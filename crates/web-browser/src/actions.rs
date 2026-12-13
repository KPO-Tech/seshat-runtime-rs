//! The actions on a page: click, type, press a key, scroll. They act as a person would, with real input events at the
//! element's place, on an element of the last snapshot named by its id and that snapshot's revision.

use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};
use tokio::time::{Instant, sleep};

use super::gate::{self, Verb};
use super::page::Page;
use super::session::{Sessions, State, Tab};
use super::tools::{DOM_QUIET, Handle, answer, guarded, node_with_ref, page_line, page_script};

/// How long the page may take to settle after a click or a key.
const ACTION: Duration = Duration::from_secs(10);
/// How far a scroll goes when the model says nothing.
const SCROLL: i64 = 600;

/// A script that re-identifies an element by its role and accessible name on a page that changed since the snapshot:
/// it re-marks the (single) matching element with `data-seshat-ref` and reports `found`, `not_found` or `ambiguous`
/// (more than one match: never act on a different element silently). It reads the page exactly as `SNAPSHOT` does —
/// the same selectors, the same name (`aria-labelledby` included, in the shadow root where the element lives), the
/// same walk through shadow roots and frames — so an element a snapshot named can always be found again.
const REIDENTIFY: &str = r#"(role, name, elementId) => {
__HELPERS__
  const seen = new Set();
  const matches = collect(document).filter((node) => {
    if (seen.has(node)) return false;
    seen.add(node);
    return visible(node) && roleOf(node) === role && normalize(label(node), 120) === name;
  });
  if (matches.length === 0) return { status: "not_found" };
  if (matches.length > 1) return { status: "ambiguous", count: matches.length };
  matches[0].setAttribute("data-seshat-ref", elementId);
  return { status: "found" };
}"#;

/// The element an action names, if the revision is the last snapshot's and the element was in it. When the revision is
/// stale but the element still exists with the same role and accessible name, it is re-identified (re-marked) instead
/// of forcing a full re-snapshot; a missing or ambiguous match is refused (never a different element).
async fn checked(tab: &Tab, element: &str, revision: &str) -> Result<(), String> {
    if tab.page.touched() {
        return Err(format!(
            "the person used page {} in the app's browser panel since your last snapshot: run browser_snapshot \
             again before acting on it",
            tab.id
        ));
    }
    let known = tab.elements.iter().find(|entry| entry.id == element).cloned();
    // Fresh snapshot and the element was in it: nothing to do.
    if tab.revision.as_deref() == Some(revision) && known.is_some() {
        return Ok(());
    }
    // No knowledge of this element at all: refuse.
    let Some(entry) = known else {
        return Err(format!(
            "there is no element {element} in any snapshot of page {}: use an id from browser_snapshot",
            tab.id
        ));
    };
    // Stale revision: try to re-identify by role + accessible name.
    if entry.role.is_empty() && entry.name.is_empty() {
        return Err(format!(
            "revision {revision} is stale (page {} is at {}): run browser_snapshot again",
            tab.id,
            tab.revision.as_deref().unwrap_or("none")
        ));
    }
    let script = format!(
        "({})({}, {}, {})",
        page_script(REIDENTIFY),
        serde_json::to_string(&entry.role).unwrap_or_default(),
        serde_json::to_string(&entry.name).unwrap_or_default(),
        serde_json::to_string(element).unwrap_or_default()
    );
    let result = tab.page.evaluate(&script).await?;
    match result["status"].as_str() {
        Some("found") => Ok(()),
        Some("not_found") => Err(format!(
            "element {element} ({} \"{}\") is no longer on page {}: run browser_snapshot again",
            entry.role, entry.name, tab.id
        )),
        Some("ambiguous") => Err(format!(
            "element {element} ({} \"{}\") matches several elements on page {}: run browser_snapshot again to disambiguate",
            entry.role, entry.name, tab.id
        )),
        _ => Err(format!(
            "could not re-identify element {element} on page {}: run browser_snapshot again",
            tab.id
        )),
    }
}

/// The script that finds a marked element wherever it lives (the page, a shadow root, an embedded document), brings
/// it and the frames that hold it into view, and gives the point of a click on it in the page's own pixels — or why it
/// cannot be acted on: gone, disabled, hidden, or covered by what a click there would really reach (a modal, a banner,
/// another pane).
const LOCATE: &str = r#"(element) => {
__HELPERS__
  const hitAt = (root, x, y) => {
    let node = root.elementFromPoint ? root.elementFromPoint(x, y) : null;
    for (let depth = 0; depth < 10 && node && node.shadowRoot; depth++) {
      const inner = node.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === node) break;
      node = inner;
    }
    return node;
  };
  // What a click at (x, y) reaches, walking down from the page into the shadow root or the frame that holds the
  // element: `null` when it is the element itself (or something drawn in it), else the element that would take it.
  const covering = (target, x, y) => {
    const frames = [];
    let doc = target.ownerDocument;
    while (doc && doc.defaultView && doc.defaultView.frameElement && frames.length < 20) {
      const frame = doc.defaultView.frameElement;
      frames.unshift(frame);
      doc = frame.ownerDocument;
    }
    let current = doc;
    let cx = x;
    let cy = y;
    for (let level = 0; level <= frames.length; level++) {
      const hit = hitAt(current, cx, cy);
      if (!hit) return null;
      const frame = frames[level];
      if (frame) {
        if (hit !== frame && !frame.contains(hit)) return hit;
        const box = frame.getBoundingClientRect();
        cx -= box.left + frame.clientLeft;
        cy -= box.top + frame.clientTop;
        current = frame.contentDocument;
        continue;
      }
      if (hit === target || target.contains(hit) || hit.contains(target)) return null;
      return hit;
    }
    return null;
  };
  const describe = (node) => {
    const tag = node.tagName ? node.tagName.toLowerCase() : "element";
    const id = node.id ? '#' + node.id : "";
    const classes = typeof node.className === "string" && node.className.trim()
      ? "." + node.className.trim().split(/\s+/).slice(0, 2).join(".")
      : "";
    const text = String(node.innerText || (node.getAttribute && node.getAttribute("aria-label")) || "")
      .replace(/\s+/g, " ").trim().slice(0, 60);
    return tag + id + classes + (text ? " \"" + text + "\"" : "");
  };
  const node = marked(element);
  if (!node) return { problem: "gone" };
  if (node.disabled || node.getAttribute("aria-disabled") === "true") return { problem: "disabled" };
  node.scrollIntoView({ block: "center", inline: "center" });
  // A frame has pixels of its own: it is brought into view too, so that the point computed below is on the page.
  let doc = node.ownerDocument;
  for (let depth = 0; depth < 20 && doc && doc.defaultView && doc.defaultView.frameElement; depth++) {
    const frame = doc.defaultView.frameElement;
    frame.scrollIntoView({ block: "center", inline: "center" });
    doc = frame.ownerDocument;
  }
  const rect = node.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return { problem: "hidden" };
  const style = getComputedStyle(node);
  if (style.visibility === "hidden" || style.display === "none") return { problem: "hidden" };
  let x = rect.left + rect.width / 2;
  let y = rect.top + rect.height / 2;
  doc = node.ownerDocument;
  for (let depth = 0; depth < 20 && doc && doc.defaultView && doc.defaultView.frameElement; depth++) {
    const frame = doc.defaultView.frameElement;
    const box = frame.getBoundingClientRect();
    x += box.left + frame.clientLeft;
    y += box.top + frame.clientTop;
    doc = frame.ownerDocument;
  }
  const cover = covering(node, x, y);
  if (cover) return { problem: "covered", by: describe(cover) };
  return { x: x, y: y };
}"#;

/// Brings the marked element into view and gives its centre in the page's pixels, or why it cannot be acted on.
async fn locate(page: &Page, element: &str) -> Result<(f64, f64), String> {
    let script = format!(
        "({})({})",
        page_script(LOCATE),
        serde_json::to_string(element).unwrap_or_default()
    );
    let place = page.evaluate(&script).await?;
    match place["problem"].as_str() {
        Some("gone") => Err(format!(
            "element {element} is no longer on the page: run browser_snapshot again"
        )),
        Some("disabled") => Err(format!("element {element} is disabled")),
        Some("covered") => Err(format!(
            "element {element} is covered by {}: a click there would not reach it (close, dismiss or scroll past it \
             first)",
            place["by"].as_str().unwrap_or("another element")
        )),
        Some(_) => Err(format!("element {element} is not visible")),
        None => match (place["x"].as_f64(), place["y"].as_f64()) {
            (Some(x), Some(y)) => Ok((x, y)),
            _ => Err(format!("element {element} could not be found")),
        },
    }
}

/// After a click or a key (done at `acted`) the page may have changed: it settles, its snapshot no longer holds, its address and title
/// are read again.
async fn after_change(state: &mut State, sessions: &Sessions, index: usize, acted: Instant) -> Value {
    state.tabs[index].page.settle_since(Some(acted), ACTION).await;
    // Let a page that renders after its network goes quiet finish before the next action (bounded).
    let _ = state.tabs[index].page.evaluate(DOM_QUIET).await;
    state.tabs[index].revision = None;
    state.activate(index);
    state.refresh(index).await;
    let opened = state.open_asked(sessions, index).await;
    let mut info = state.info(index);
    if !opened.is_empty() {
        info["opened"] = Value::Array(opened);
    }
    info
}

/// Polls the page until its body contains `text`, or the deadline passes. Returns whether it appeared.
pub(crate) async fn wait_for_text(page: &Page, text: &str, limit: Duration) -> bool {
    let check = format!(
        "document.body ? document.body.innerText.includes({}) : false",
        serde_json::to_string(text).unwrap_or_default()
    );
    let deadline = Instant::now() + limit;
    loop {
        if page.evaluate(&check).await == Ok(json!(true)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(250)).await;
    }
}

// ---- browser_click ----

/// The arguments of `browser_click`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ClickArgs {
    /// Element ID from `browser_snapshot`, such as e1.
    element_id: String,
    /// Snapshot revision returned by `browser_snapshot`. Required to guard against stale DOM actions.
    revision: String,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

pub(super) struct Click(pub(super) Handle);

impl TypedTool for Click {
    type Args = ClickArgs;

    fn name(&self) -> &'static str {
        "browser_click"
    }

    fn description(&self) -> &'static str {
        "Click an element of the latest browser_snapshot, named by its element_id and the snapshot's revision, as a \
         person would (the mouse at its place). The page then settles; take a new snapshot before the next action on it."
    }

    async fn run(&self, args: ClickArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            checked(&state.tabs[index], &args.element_id, &args.revision).await?;
            let page = &state.tabs[index].page;
            let (x, y) = locate(page, &args.element_id).await?;
            gate::confirm(
                ctx,
                &conversation.trusted,
                self.name(),
                Verb::Click,
                &state.tabs[index],
                Some(&args.element_id),
                &[],
            )
            .await?;
            let page = &state.tabs[index].page;
            let acted = Instant::now();
            page.click(x, y).await?;
            let info = after_change(&mut state, &self.0.sessions, index, acted).await;
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let page = &state.tabs[index].page;
                if !wait_for_text(page, text, Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after the click",
                        page_line(&info)
                    ));
                }
                state.refresh(index).await;
            }
            let info = info_keeping_opened(&state, index, &info);
            Ok(answer(
                format!("Clicked {} on page {}", args.element_id, page_line(&info)),
                json!({"page": info, "element_id": args.element_id}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_hover ----

/// The arguments of `browser_hover`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct HoverArgs {
    /// Element ID from `browser_snapshot`, such as e1.
    element_id: String,
    /// Snapshot revision returned by `browser_snapshot`. Required to guard against stale DOM actions.
    revision: String,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

pub(super) struct Hover(pub(super) Handle);

impl TypedTool for Hover {
    type Args = HoverArgs;

    fn name(&self) -> &'static str {
        "browser_hover"
    }

    fn description(&self) -> &'static str {
        "Move the pointer over an element of the latest browser_snapshot, named by its element_id and the snapshot's \
         revision, as a person would (the mouse at its place). Use it to open menus or trigger tooltips. The page then \
         settles; take a new snapshot before the next action on it."
    }

    async fn run(&self, args: HoverArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            checked(&state.tabs[index], &args.element_id, &args.revision).await?;
            let page = &state.tabs[index].page;
            let (x, y) = locate(page, &args.element_id).await?;
            let acted = Instant::now();
            page.hover(x, y).await?;
            let mut info = after_change(&mut state, &self.0.sessions, index, acted).await;
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let page = &state.tabs[index].page;
                if !wait_for_text(page, text, Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after hovering",
                        page_line(&info)
                    ));
                }
                state.refresh(index).await;
                info = info_keeping_opened(&state, index, &info);
            }
            Ok(answer(
                format!("Hovered {} on page {}", args.element_id, page_line(&info)),
                json!({"page": info, "element_id": args.element_id}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_double_click ----

/// The arguments of `browser_double_click`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DoubleClickArgs {
    /// Element ID from `browser_snapshot`, such as e1.
    element_id: String,
    /// Snapshot revision returned by `browser_snapshot`. Required to guard against stale DOM actions.
    revision: String,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

pub(super) struct DoubleClick(pub(super) Handle);

impl TypedTool for DoubleClick {
    type Args = DoubleClickArgs;

    fn name(&self) -> &'static str {
        "browser_double_click"
    }

    fn description(&self) -> &'static str {
        "Double-click an element of the latest browser_snapshot, named by its element_id and the snapshot's revision, \
         as a person would (two clicks at its place). The page then settles; take a new snapshot before the next action \
         on it."
    }

    async fn run(&self, args: DoubleClickArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            checked(&state.tabs[index], &args.element_id, &args.revision).await?;
            let page = &state.tabs[index].page;
            let (x, y) = locate(page, &args.element_id).await?;
            gate::confirm(
                ctx,
                &conversation.trusted,
                self.name(),
                Verb::DoubleClick,
                &state.tabs[index],
                Some(&args.element_id),
                &[],
            )
            .await?;
            let page = &state.tabs[index].page;
            let acted = Instant::now();
            page.double_click(x, y).await?;
            let mut info = after_change(&mut state, &self.0.sessions, index, acted).await;
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let page = &state.tabs[index].page;
                if !wait_for_text(page, text, Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after the double-click",
                        page_line(&info)
                    ));
                }
                state.refresh(index).await;
                info = info_keeping_opened(&state, index, &info);
            }
            Ok(answer(
                format!("Double-clicked {} on page {}", args.element_id, page_line(&info)),
                json!({"page": info, "element_id": args.element_id}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_upload ----

/// The arguments of `browser_upload`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UploadArgs {
    /// Element ID from `browser_snapshot`, such as e1 (a file input).
    element_id: String,
    /// Snapshot revision returned by `browser_snapshot`. Required to guard against stale DOM actions.
    revision: String,
    /// Files to upload, as paths on this machine.
    files: Vec<String>,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

/// The most files one `browser_upload` hands to a page.
const MAX_UPLOAD_FILES: usize = 10;
/// The largest file `browser_upload` hands to a page, in bytes.
const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;

/// The files a page may be given, as the paths the browser takes. A file leaves the machine when a page receives it, so
/// the rule is the file tools' own and a little stricter: the path stays inside the working directory (links resolved),
/// is a regular file within the size cap, and is neither in a `.git` folder nor a file that holds secrets.
fn uploadable(working_dir: &std::path::Path, files: &[String]) -> Result<Vec<String>, String> {
    if files.is_empty() {
        return Err("at least one file is needed".to_owned());
    }
    if files.len() > MAX_UPLOAD_FILES {
        return Err(format!("at most {MAX_UPLOAD_FILES} files at a time"));
    }
    let mut paths = Vec::with_capacity(files.len());
    for file in files {
        let target = seshat_tools_files::paths::resolve(working_dir, file)?;
        let relative = target.path.strip_prefix(&target.root).unwrap_or(&target.path);
        let name = target
            .path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let secret = name == ".env"
            || name.starts_with(".env.")
            || name.starts_with("id_rsa")
            || name.starts_with("id_ed25519")
            || name.starts_with("id_ecdsa")
            || std::path::Path::new(&name)
                .extension()
                .is_some_and(|ext| ext == "pem" || ext == "key")
            || name == ".netrc"
            || name == "credentials.json";
        let in_git = relative.components().any(|part| part.as_os_str() == ".git");
        if secret || in_git {
            return Err(format!(
                "`{file}` holds secrets or repository data: a page is not given it"
            ));
        }
        let meta = std::fs::metadata(&target.path).map_err(|_| format!("`{file}` is not a file"))?;
        if !meta.is_file() {
            return Err(format!("`{file}` is not a file"));
        }
        if meta.len() > MAX_UPLOAD_BYTES {
            return Err(format!(
                "`{file}` is {} bytes: a page is given at most {MAX_UPLOAD_BYTES}",
                meta.len()
            ));
        }
        let text = target.path.display().to_string();
        // Windows' canonical form (`\\?\C:\...`) is not one the browser takes.
        paths.push(text.strip_prefix(r"\\?\").map_or(text.clone(), str::to_owned));
    }
    Ok(paths)
}

/// Whether a `DOM.describeNode` answer is an `input` of type `file`.
fn is_file_input(described: &Value) -> bool {
    let node = &described["node"];
    if !node["nodeName"]
        .as_str()
        .is_some_and(|name| name.eq_ignore_ascii_case("input"))
    {
        return false;
    }
    node["attributes"].as_array().is_some_and(|attributes| {
        attributes.chunks(2).any(|pair| {
            pair.first().and_then(Value::as_str) == Some("type")
                && pair
                    .get(1)
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("file"))
        })
    })
}

#[cfg(test)]
mod upload_tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("seshat-up-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_inside_the_working_directory_is_given() {
        let dir = folder("ok");
        std::fs::write(dir.join("a.csv"), "x").unwrap();
        let got = uploadable(&dir, &["a.csv".to_owned()]).unwrap();
        assert!(got[0].ends_with("a.csv"), "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_path_outside_or_a_secret_is_refused() {
        let dir = folder("no");
        let other = folder("elsewhere");
        std::fs::write(other.join("out.txt"), "x").unwrap();
        std::fs::write(dir.join(".env"), "KEY=1").unwrap();
        std::fs::write(dir.join("id_rsa"), "k").unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git").join("config"), "c").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for bad in [
            other.join("out.txt").display().to_string(),
            "../nowhere.txt".to_owned(),
            ".env".to_owned(),
            "id_rsa".to_owned(),
            ".git/config".to_owned(),
            "sub".to_owned(),
            "missing.txt".to_owned(),
        ] {
            assert!(
                uploadable(&dir, std::slice::from_ref(&bad)).is_err(),
                "{bad} must be refused"
            );
        }
        assert!(uploadable(&dir, &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn too_many_or_too_large_files_are_refused() {
        let dir = folder("size");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let many = vec!["a.txt".to_owned(); MAX_UPLOAD_FILES + 1];
        assert!(uploadable(&dir, &many).is_err());
        let big = std::fs::File::create(dir.join("big.bin")).unwrap();
        big.set_len(MAX_UPLOAD_BYTES + 1).unwrap();
        assert!(uploadable(&dir, &["big.bin".to_owned()]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_an_input_of_type_file_is_a_file_input() {
        let file = json!({"node": {"nodeName": "INPUT", "attributes": ["id", "a", "type", "file"]}});
        let text = json!({"node": {"nodeName": "INPUT", "attributes": ["type", "text"]}});
        let div = json!({"node": {"nodeName": "DIV", "attributes": ["type", "file"]}});
        assert!(is_file_input(&file));
        assert!(!is_file_input(&text));
        assert!(!is_file_input(&div));
    }
}

pub(super) struct Upload(pub(super) Handle);

impl TypedTool for Upload {
    type Args = UploadArgs;

    fn name(&self) -> &'static str {
        "browser_upload"
    }

    fn description(&self) -> &'static str {
        "Upload files into a file input of the latest browser_snapshot, named by its element_id and the snapshot's \
         revision. The files are paths inside the working directory (at most 10, 25 MiB each; secrets and `.git` are refused). The page then settles; take a new snapshot before the next action \
         on it."
    }

    async fn run(&self, args: UploadArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            if args.files.is_empty() {
                return Err("at least one file is needed".to_owned());
            }
            let files = uploadable(ctx.working_dir(), &args.files)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            checked(&state.tabs[index], &args.element_id, &args.revision).await?;
            gate::confirm(
                ctx,
                &conversation.trusted,
                self.name(),
                Verb::Upload,
                &state.tabs[index],
                Some(&args.element_id),
                &files,
            )
            .await?;
            let page = &state.tabs[index].page;
            // Chromium only: Firefox file upload is not implemented yet. The tree is pierced (shadow roots, content
            // documents): `DOM.querySelector` alone would not reach a file input inside a component or a frame.
            let result = page
                .call("DOM.getDocument", serde_json::json!({"depth": -1, "pierce": true}))
                .await?;
            let Some(node_id) = result
                .get("root")
                .and_then(|root| node_with_ref(root, &args.element_id))
            else {
                return Err(format!(
                    "element {} is no longer on the page: run browser_snapshot again",
                    args.element_id
                ));
            };
            let described = page
                .call("DOM.describeNode", serde_json::json!({"nodeId": node_id}))
                .await?;
            if !is_file_input(&described) {
                return Err(format!(
                    "element {} is not a file input: browser_upload only fills `input[type=file]`",
                    args.element_id
                ));
            }
            page.call(
                "DOM.setFileInputFiles",
                serde_json::json!({"files": files, "nodeId": node_id}),
            )
            .await?;
            let acted = Instant::now();
            let mut info = after_change(&mut state, &self.0.sessions, index, acted).await;
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let page = &state.tabs[index].page;
                if !wait_for_text(page, text, Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after the upload",
                        page_line(&info)
                    ));
                }
                state.refresh(index).await;
                info = info_keeping_opened(&state, index, &info);
            }
            Ok(answer(
                format!(
                    "Uploaded {} file(s) into {} on page {}",
                    args.files.len(),
                    args.element_id,
                    page_line(&info)
                ),
                json!({"page": info, "element_id": args.element_id, "files": args.files}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_type ----

/// The arguments of `browser_type`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct TypeArgs {
    /// Element ID from `browser_snapshot`, such as e1.
    element_id: String,
    /// Snapshot revision returned by `browser_snapshot`. Required to guard against stale DOM actions.
    revision: String,
    /// Text to type into the element. For a select, the text or value of the option to choose.
    text: String,
    /// Whether to clear existing text first.
    clear: Option<bool>,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

pub(super) struct Type(pub(super) Handle);

/// Focuses the marked element, clears it when asked, and says what it is: `select` (an option was chosen, or
/// `missing`), or `text` (ready for the keyboard).
const FOCUS: &str = r#"(element, clear, choice) => {
__HELPERS__
  const node = marked(element);
  if (!node) return "gone";
  node.scrollIntoView({ block: "center" });
  if (node.tagName === "SELECT") {
    const option = Array.from(node.options).find((option) =>
      option.text.trim() === choice.trim() || option.value === choice);
    if (!option) return "missing";
    node.value = option.value;
    node.dispatchEvent(new Event("input", { bubbles: true }));
    node.dispatchEvent(new Event("change", { bubbles: true }));
    return "select";
  }
  const editable = node.isContentEditable || node.tagName === "TEXTAREA" ||
    (node.tagName === "INPUT" && !["button", "submit", "reset", "checkbox", "radio", "image", "file"].includes(node.type));
  if (!editable) return "closed";
  node.focus();
  if (clear) {
    if (node.isContentEditable) {
      document.execCommand("selectAll");
      document.execCommand("delete");
    } else {
      node.select();
      document.execCommand("delete");
      if (node.value) { node.value = ""; node.dispatchEvent(new Event("input", { bubbles: true })); }
    }
  } else if (!node.isContentEditable && typeof node.setSelectionRange === "function") {
    try { node.setSelectionRange(node.value.length, node.value.length); } catch (error) {}
  }
  return "text";
}"#;

impl TypedTool for Type {
    type Args = TypeArgs;

    fn name(&self) -> &'static str {
        "browser_type"
    }

    fn description(&self) -> &'static str {
        "Type text into an editable element of the latest browser_snapshot (an input, a text area, an editable area), \
         or choose an option of a select by its text. Typing keeps the snapshot valid, so several fields can be filled \
         in a row; then browser_click the button, or browser_press Enter."
    }

    async fn run(&self, args: TypeArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{:?}{:?}{:?}", self.name(), args.page_id, args.element_id, args.text);
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            checked(&state.tabs[index], &args.element_id, &args.revision).await?;
            let page = &state.tabs[index].page;
            let script = format!(
                "({})({}, {}, {})",
                page_script(FOCUS),
                serde_json::to_string(&args.element_id).unwrap_or_default(),
                args.clear.unwrap_or(false),
                serde_json::to_string(&args.text).unwrap_or_default()
            );
            let what = page.evaluate(&script).await?;
            let element = &args.element_id;
            let done = match what.as_str() {
                Some("text") => {
                    page.insert_text(&args.text).await?;
                    format!("Typed {} characters into {element}", args.text.chars().count())
                }
                Some("select") => format!("Chose \"{}\" in {element}", args.text),
                Some("missing") => return Err(format!("{element} has no option \"{}\"", args.text)),
                Some("closed") => return Err(format!("{element} cannot be typed into: browser_click it instead")),
                _ => {
                    return Err(format!(
                        "element {element} is no longer on the page: run browser_snapshot again"
                    ));
                }
            };
            state.refresh(index).await;
            let mut info = state.info(index);
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let page = &state.tabs[index].page;
                if !wait_for_text(page, text, Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after typing",
                        page_line(&info)
                    ));
                }
                state.refresh(index).await;
                info = state.info(index);
            }
            Ok(answer(
                format!("{done} on page {}", page_line(&info)),
                json!({"page": info, "element_id": element}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_press ----

/// The arguments of `browser_press`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PressArgs {
    /// Keyboard key to press, such as Enter, Tab, Escape, `ArrowDown`, or `PageDown`.
    key: String,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
    /// Optional text that must appear on the page afterwards; the action fails if it does not show up.
    expect_text: Option<String>,
}

/// A key as the browser's input events name it: its name, its code, its Windows key code, and the text it types.
pub(super) fn key(name: &str) -> Option<(&'static str, &'static str, u32, &'static str)> {
    let found = match name.trim().to_ascii_lowercase().as_str() {
        "enter" | "return" => ("Enter", "Enter", 13, "\r"),
        "tab" => ("Tab", "Tab", 9, ""),
        "escape" | "esc" => ("Escape", "Escape", 27, ""),
        "backspace" => ("Backspace", "Backspace", 8, ""),
        "delete" | "del" => ("Delete", "Delete", 46, ""),
        "space" | " " => (" ", "Space", 32, " "),
        "arrowup" | "up" => ("ArrowUp", "ArrowUp", 38, ""),
        "arrowdown" | "down" => ("ArrowDown", "ArrowDown", 40, ""),
        "arrowleft" | "left" => ("ArrowLeft", "ArrowLeft", 37, ""),
        "arrowright" | "right" => ("ArrowRight", "ArrowRight", 39, ""),
        "pageup" => ("PageUp", "PageUp", 33, ""),
        "pagedown" => ("PageDown", "PageDown", 34, ""),
        "home" => ("Home", "Home", 36, ""),
        "end" => ("End", "End", 35, ""),
        _ => return None,
    };
    Some(found)
}

/// The clipboard combination a key name asks for, when it is one: `select` (all of the field or the page), `copy` (the
/// page's selection into this conversation's clipboard) or `paste` (that text where the focus is). Control, Ctrl, Meta,
/// Cmd and Command all count, so a key name from either kind of machine works.
pub(super) fn clipboard_key(name: &str) -> Option<&'static str> {
    let cleaned = name.trim().to_ascii_lowercase().replace(' ', "");
    let letter = ["control+", "ctrl+", "meta+", "cmd+", "command+"]
        .into_iter()
        .find_map(|prefix| cleaned.strip_prefix(prefix))?;
    match letter {
        "a" | "selectall" => Some("select"),
        "c" | "copy" => Some("copy"),
        "v" | "paste" => Some("paste"),
        _ => None,
    }
}

/// The text the page holds as selected: in the field the focus is in, else in the document it belongs to (a field of a
/// shadow root or of a frame included).
const SELECTION: &str = r#"() => {
  let node = document.activeElement;
  for (let depth = 0; depth < 10 && node && node.shadowRoot && node.shadowRoot.activeElement; depth++) {
    node = node.shadowRoot.activeElement;
  }
  if (node && typeof node.selectionStart === "number" && typeof node.selectionEnd === "number"
      && node.selectionEnd > node.selectionStart) {
    return String(node.value || "").slice(node.selectionStart, node.selectionEnd);
  }
  const doc = node && node.ownerDocument ? node.ownerDocument : document;
  const selection = doc.getSelection ? doc.getSelection() : null;
  return selection ? String(selection).slice(0, 100000) : "";
}"#;

/// Selects everything in the field the focus is in, or else in the page: what a copy then keeps.
const SELECT_ALL: &str = r#"() => {
  let node = document.activeElement;
  for (let depth = 0; depth < 10 && node && node.shadowRoot && node.shadowRoot.activeElement; depth++) {
    node = node.shadowRoot.activeElement;
  }
  const doc = node && node.ownerDocument ? node.ownerDocument : document;
  if (node && typeof node.select === "function" && (node.isContentEditable || typeof node.value === "string")) {
    node.select();
    return "field";
  }
  const body = doc.body || doc.documentElement;
  const range = doc.createRange();
  range.selectNodeContents(node && node !== body ? node : body);
  const selection = doc.getSelection();
  if (!selection) return "nothing";
  selection.removeAllRanges();
  selection.addRange(range);
  return "page";
}"#;

pub(super) struct Press(pub(super) Handle);

impl TypedTool for Press {
    type Args = PressArgs;

    fn name(&self) -> &'static str {
        "browser_press"
    }

    fn description(&self) -> &'static str {
        "Press a key on a browser page, where the focus is: Enter (send a form), Tab, Escape, Backspace, Delete, Space, \
         the arrows, PageUp, PageDown, Home, End. Control+A, Control+C and Control+V (Cmd on macOS) select everything \
         and copy the page's selection into this conversation's clipboard, then paste it where the focus is; the \
         machine's clipboard is never read or written. To type text, use browser_type."
    }

    // The clipboard keys and the gate make it longer than the other actions; they share its guard and its settle.
    #[allow(clippy::too_many_lines)]
    async fn run(&self, args: PressArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            // The clipboard is the conversation's own (see `State::clipboard`): the page's selection is copied there and
            // pasted by the engine, so the person's clipboard is never touched, and a paste works in a headless browser
            // that has no clipboard of the machine's.
            if let Some(kind) = clipboard_key(&args.key) {
                match kind {
                    "select" => {
                        state.tabs[index].page.evaluate(&format!("({SELECT_ALL})()")).await?;
                        state.refresh(index).await;
                        let info = state.info(index);
                        return Ok(answer(
                            format!("Selected everything on page {}", page_line(&info)),
                            json!({"page": info, "key": args.key}),
                        ));
                    }
                    "copy" => {
                        let selected = state.tabs[index].page.evaluate(&format!("({SELECTION})()")).await?;
                        let selected = selected.as_str().unwrap_or("").to_owned();
                        if selected.is_empty() {
                            return Err(
                                "nothing is selected on the page: put the caret in a field with browser_type \
                                        (or select all of it with Control+A), then copy"
                                    .to_owned(),
                            );
                        }
                        let count = selected.chars().count();
                        state.clipboard = selected;
                        state.refresh(index).await;
                        let info = state.info(index);
                        return Ok(answer(
                            format!(
                                "Copied {count} characters from page {} into this conversation's clipboard",
                                page_line(&info)
                            ),
                            json!({"page": info, "key": args.key, "characters": count}),
                        ));
                    }
                    _ => {
                        if state.clipboard.is_empty() {
                            return Err(
                                "this conversation's clipboard is empty: copy something from a page first \
                                        (Control+C)"
                                    .to_owned(),
                            );
                        }
                        let text = state.clipboard.clone();
                        let count = text.chars().count();
                        let acted = Instant::now();
                        state.tabs[index].page.insert_text(&text).await?;
                        let info = after_change(&mut state, &self.0.sessions, index, acted).await;
                        return Ok(answer(
                            format!("Pasted {count} characters into page {}", page_line(&info)),
                            json!({"page": info, "key": args.key, "characters": count}),
                        ));
                    }
                }
            }
            let Some(pressed) = key(&args.key) else {
                return Err(format!(
                    "`{}` is not a key this tool presses: Enter, Tab, Escape, Backspace, Delete, Space, ArrowUp, \
                     ArrowDown, ArrowLeft, ArrowRight, PageUp, PageDown, Home, End, Control+A, Control+C, Control+V \
                     (browser_type types text)",
                    args.key
                ));
            };
            gate::confirm(
                ctx,
                &conversation.trusted,
                self.name(),
                Verb::Press(pressed.0),
                &state.tabs[index],
                None,
                &[],
            )
            .await?;
            let page = &state.tabs[index].page;
            let name = pressed.0;
            let acted = Instant::now();
            page.press(pressed).await?;
            let mut info = after_change(&mut state, &self.0.sessions, index, acted).await;
            if let Some(text) = args.expect_text.as_deref().filter(|t| !t.is_empty()) {
                let page = &state.tabs[index].page;
                if !wait_for_text(page, text, Duration::from_secs(5)).await {
                    return Err(format!(
                        "\"{text}\" did not appear on page {} after pressing {name}",
                        page_line(&info)
                    ));
                }
                state.refresh(index).await;
                info = info_keeping_opened(&state, index, &info);
            }
            Ok(answer(
                format!("Pressed {name} on page {}", page_line(&info)),
                json!({"page": info, "key": name}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_dialog ----

/// The arguments of `browser_dialog`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DialogArgs {
    /// `accept` (OK, Yes; the default) or `dismiss` (Cancel, No).
    action: Option<String>,
    /// For a prompt: the text to answer with.
    text: Option<String>,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
}

pub(super) struct AnswerDialog(pub(super) Handle);

impl TypedTool for AnswerDialog {
    type Args = DialogArgs;

    fn name(&self) -> &'static str {
        "browser_dialog"
    }

    fn description(&self) -> &'static str {
        "Answer the JavaScript dialog (alert, confirm, prompt) that a page has open: accept it or dismiss it, with a text for a \
         prompt. A click that opens one says so; until it is answered the page does nothing else. Then read the page again."
    }

    async fn run(&self, args: DialogArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let accept = match args
                .action
                .as_deref()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                None | Some("" | "accept" | "ok" | "yes") => true,
                Some("dismiss" | "cancel" | "no") => false,
                Some(other) => return Err(format!("action `{other}`: use accept or dismiss")),
            };
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            let page = &state.tabs[index].page;
            let acted = Instant::now();
            let dialog = page.answer_dialog(accept, args.text.as_deref()).await?;
            let info = after_change(&mut state, &self.0.sessions, index, acted).await;
            Ok(answer(
                format!(
                    "{} the {} dialog (\"{}\") on page {}",
                    if accept { "Accepted" } else { "Dismissed" },
                    dialog.kind,
                    dialog.message,
                    page_line(&info)
                ),
                json!({"page": info, "dialog": dialog.kind, "accepted": accept}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

// ---- browser_scroll ----

/// The arguments of `browser_scroll`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ScrollArgs {
    /// Scroll direction: down, up, left, or right. Defaults to down.
    direction: Option<String>,
    /// Optional scroll amount in pixels. Defaults to 600.
    amount: Option<i64>,
    /// Optional page ID. Defaults to the active page.
    page_id: Option<String>,
}

pub(super) struct Scroll(pub(super) Handle);

impl TypedTool for Scroll {
    type Args = ScrollArgs;

    fn name(&self) -> &'static str {
        "browser_scroll"
    }

    fn description(&self) -> &'static str {
        "Scroll a browser page down, up, left or right (600 pixels by default), to bring more of it into view; the \
         snapshot stays valid. Then browser_snapshot or browser_screenshot shows what came."
    }

    async fn run(&self, args: ScrollArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let amount = args.amount.unwrap_or(SCROLL).clamp(1, 100_000);
            let direction = args.direction.as_deref().unwrap_or("down").trim().to_ascii_lowercase();
            let (dx, dy) = match direction.as_str() {
                "down" => (0, amount),
                "up" => (0, -amount),
                "right" => (amount, 0),
                "left" => (-amount, 0),
                other => return Err(format!("`{other}` is not a direction: down, up, left or right")),
            };
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let index = state.find(args.page_id.as_deref())?;
            let place = state.tabs[index]
                .page
                // What a wheel over the middle of the page would move, as the person's does: a page that scrolls in its
                // `body`, or in a pane, is scrolled too (the window alone left such a page where it was, "at 0").
                .evaluate(&super::live::scroll_script("innerWidth / 2", "innerHeight / 2", dx, dy))
                .await?;
            state.refresh(index).await;
            let info = state.info(index);
            let (y, height, view) = (
                place["y"].as_i64().unwrap_or(0),
                place["height"].as_i64().unwrap_or(0),
                place["view"].as_i64().unwrap_or(0),
            );
            let end = if y + view >= height {
                " (the bottom of the page)"
            } else {
                ""
            };
            Ok(answer(
                format!(
                    "Scrolled {direction} on page {}: now at {y} of {height} pixels{end}",
                    page_line(&info)
                ),
                json!({"page": info, "x": place["x"], "y": y, "height": height}),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn keys_are_named_as_the_browser_wants_them() {
        assert_eq!(key("enter"), Some(("Enter", "Enter", 13, "\r")));
        assert_eq!(key(" PageDown "), Some(("PageDown", "PageDown", 34, "")));
        assert_eq!(key("Esc").map(|key| key.0), Some("Escape"));
        assert_eq!(key("F13"), None);
    }
}

/// The page's info as it is now, with the tabs the action opened (read by [`after_change`]) kept from `before`.
fn info_keeping_opened(state: &State, index: usize, before: &Value) -> Value {
    let mut info = state.info(index);
    if !before["opened"].is_null() {
        info["opened"] = before["opened"].clone();
    }
    info
}
