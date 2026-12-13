//! Measures the `browser_*` tools on fixtures served from this machine (14.10g): what an observation costs, how long a call
//! takes, whether an action lands on the element meant, and what happens when the page moves under it. Opt-in: it runs only with
//! `SESHAT_BENCH_OUT` (the file the results are written to, as JSON) and a browser (`SESHAT_BROWSER`, or `SESHAT_BROWSER_ENGINE`
//! for the app's). Nothing here is a model run: it measures the tools, not an agent that uses them. A token figure is the length
//! in characters divided by four, an estimate, never a provider's count.
//!
//! It uses only what the tools offered from the start (open, snapshot, click, type, extract, screenshot, navigate, list, select),
//! so the same file runs against the first version of the engine and the current one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::print_stdout
)]
// Percentiles and means of a few dozen timings: the casts cannot lose anything that matters.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolOutput};
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_web_browser::{Browser, BrowserSessions};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

// ---- the fixtures ----

fn big(n: usize) -> String {
    let mut rows = String::new();
    for i in 0..n {
        let _ = write!(
            rows,
            "<div class=\"card\" style=\"padding:4px;margin:2px;border:1px solid #ccc\"><svg width=\"16\" height=\"16\"><path d=\"M0 0h16v16H0z\"/></svg>\
             <span class=\"label\">Item description {i} lorem ipsum dolor sit amet</span> <button id=\"b{i}\" onclick=\"hit({i})\">Item {i}</button> \
             <a href=\"/item/{i}\">Link {i}</a></div>"
        );
    }
    format!(
        "<html><head><title>Big {n}</title><style>.card{{display:block}}</style></head><body><header><nav><a href=\"/\">Home</a><a href=\"/about\">About</a></nav></header><input id=\"q\" aria-label=\"Search items\"><p id=\"out\"></p><main>{rows}</main>\
         <script>window.hits = {{}}; function hit(i) {{ hits[i] = (hits[i] || 0) + 1; const text = Object.entries(hits).map(([k, v]) => k + ':' + v).join(','); document.getElementById('out').textContent = text; document.title = 'Big | ' + text; }}</script></body></html>"
    )
}

const SHADOW: &str = r#"<html><head><title>Shadow</title></head><body><div id="host"></div><p id="out"></p><script>
const root = document.getElementById('host').attachShadow({ mode: 'open' });
root.innerHTML = Array.from({ length: 10 }, (_, i) => '<button id="s' + i + '">Shadow ' + i + '</button>').join('');
root.querySelectorAll('button').forEach((b, i) => b.addEventListener('click', () => { document.getElementById('out').textContent = 'hit:' + i; }));
</script></body></html>"#;

const FRAME: &str = r#"<html><head><title>Frame</title></head><body><iframe src="/framed" width="400" height="300"></iframe><p id="out"></p></body></html>"#;
const FRAMED: &str = r"<html><body><script>
for (let i = 0; i < 10; i++) { const b = document.createElement('button'); b.textContent = 'Framed ' + i; b.onclick = () => { parent.document.getElementById('out').textContent = 'hit:' + i; }; document.body.appendChild(b); }
</script></body></html>";

const COVERED: &str = r#"<html><head><title>Covered</title></head><body><button id="t" onclick="document.getElementById('out').textContent='target'">Item 5</button>
<div id="cover" style="position:fixed;left:0;top:0;width:100%;height:100%;background:rgba(0,0,0,.4)" onclick="document.getElementById('out').textContent='overlay'">Banner</div><p id="out" style="position:relative;z-index:9999;background:#fff">none</p></body></html>"#;

const SHIFT: &str = r#"<html><head><title>Shift</title></head><body><button id="shift" onclick="shift()">Reorder</button><div id="rows"></div><p id="out"></p><script>
const rows = document.getElementById('rows');
function render(order) { rows.innerHTML = order.map((n) => '<button class="row" data-n="' + n + '" onclick="document.getElementById(\'out\').textContent = \'row:' + n + '\'">Row ' + n + '</button>').join(''); }
render([1, 2, 3, 4, 5, 6]);
function shift() { render([0, 6, 5, 4, 3, 2, 1]); }
</script></body></html>"#;

const MENU: &str = r#"<html><head><title>Menu</title></head><body><button id="m" onclick="setTimeout(() => { document.getElementById('menu').innerHTML = '<button onclick=&quot;document.getElementById(\'out\').textContent=\'picked A\'&quot;>Option A</button><button onclick=&quot;document.getElementById(\'out\').textContent=\'picked B\'&quot;>Option B</button>' }, 150)">Menu</button><div id="menu"></div><p id="out"></p></body></html>"#;

const FORM: &str = r#"<html><head><title>Form</title></head><body><form action="/result" method="get">
<label for="n">Name</label><input id="n" name="n"><label for="e">Email</label><input id="e" name="e"><label for="c">City</label><input id="c" name="c">
<label for="k">Kind</label><select id="k" name="k"><option value="a">Alpha</option><option value="b">Beta</option></select>
<label><input type="checkbox" name="t" value="1"> Terms</label><label><input type="radio" name="r" value="x"> Fast</label><label><input type="radio" name="r" value="y"> Slow</label>
<button type="submit">Search</button></form></body></html>"#;

fn table() -> String {
    let mut rows = String::new();
    for i in 0..50 {
        let _ = write!(rows, "<tr><td>row-{i}</td><td>{}</td></tr>", i * 7);
    }
    format!(
        "<html><head><title>Table</title></head><body><table><tr><th>Name</th><th>Value</th></tr>{rows}</table></body></html>"
    )
}

const TABS: &str = r#"<html><head><title>Tabs</title></head><body><a href="/second-tab" target="_blank">Open elsewhere</a></body></html>"#;

fn page(path: &str, query: &str) -> String {
    match path {
        "/big/10" => big(10),
        "/big/90" => big(90),
        "/big/100" => big(100),
        "/big/1000" => big(1000),
        "/shadow" => SHADOW.to_owned(),
        "/frame" => FRAME.to_owned(),
        "/framed" => FRAMED.to_owned(),
        "/covered" => COVERED.to_owned(),
        "/shift" => SHIFT.to_owned(),
        "/menu" => MENU.to_owned(),
        "/form" => FORM.to_owned(),
        "/result" => {
            format!("<html><head><title>Result</title></head><body><p id=\"out\">result:{query}</p></body></html>")
        }
        "/table" => table(),
        "/tabs" => TABS.to_owned(),
        "/second-tab" => {
            "<html><head><title>Second</title></head><body><p>Second tab content</p></body></html>".to_owned()
        }
        _ => "<html><head><title>Other</title></head><body><p>Other</p></body></html>".to_owned(),
    }
}

async fn site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let (read, mut write) = socket.into_split();
                let mut read = BufReader::new(read);
                let mut first = String::new();
                loop {
                    let mut line = String::new();
                    if read.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if first.is_empty() {
                        first = line;
                    }
                }
                let target = first.split_whitespace().nth(1).unwrap_or("/");
                let (path, query) = target.split_once('?').unwrap_or((target, ""));
                let body = page(path, query);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = write.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

// ---- helpers ----

fn browser() -> Option<Browser> {
    out_path()?;
    if let Some(address) = std::env::var_os("SESHAT_BROWSER_ENGINE").filter(|address| !address.is_empty()) {
        return Some(Browser::attach(address.to_string_lossy().into_owned()));
    }
    let path = std::env::var_os("SESHAT_BROWSER").filter(|path| !path.is_empty())?;
    Some(Browser::new(path))
}

fn out_path() -> Option<std::path::PathBuf> {
    std::env::var_os("SESHAT_BENCH_OUT")
        .filter(|path| !path.is_empty())
        .map(Into::into)
}

/// One call: its answer and how long it took.
struct Timed {
    output: ToolOutput,
    ms: f64,
}

struct Session {
    sessions: BrowserSessions,
    key: String,
    tools: Vec<Arc<dyn Tool>>,
    /// The calls of the turn that is running: a turn is given 32, so a long task is several turns, as an agent's is.
    in_turn: usize,
    calls: Vec<(String, f64)>,
    text_chars: usize,
    /// The characters each tool answered with, over the task.
    chars_by_tool: std::collections::BTreeMap<String, usize>,
}

impl Session {
    async fn call(&mut self, name: &str, input: Value) -> Timed {
        if self.in_turn >= 28 {
            self.tools = self.sessions.tools(&self.key);
            self.in_turn = 0;
        }
        self.in_turn += 1;
        let tool = self
            .tools
            .iter()
            .find(|tool| tool.spec().name == name)
            .unwrap_or_else(|| panic!("no tool {name}"));
        let began = Instant::now();
        let output = tool.call(input, &ToolContext::new(".", CancellationToken::new())).await;
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        self.calls.push((name.to_owned(), ms));
        let chars = output.text_content().chars().count();
        self.text_chars += chars;
        *self.chars_by_tool.entry(name.to_owned()).or_default() += chars;
        Timed { output, ms }
    }

    /// The id of the element of a snapshot with this name, and the snapshot's revision.
    fn find(snapshot: &ToolOutput, name: &str) -> Option<(String, String)> {
        let data = snapshot.structured.as_ref()?;
        let revision = data["revision"].as_str()?.to_owned();
        let id = data["elements"]
            .as_array()?
            .iter()
            .find(|element| element["name"] == name)?["id"]
            .as_str()?
            .to_owned();
        Some((id, revision))
    }
}

fn percentile(values: &mut [f64], share: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return 0.0;
    }
    let index = ((values.len() as f64 - 1.0) * share).round() as usize;
    values[index]
}

fn tokens(chars: usize) -> usize {
    chars.div_ceil(4)
}

/// What a scenario came to: did the task end as it should, in how many calls, reading how much.
#[derive(Default, Clone)]
struct Run {
    ok: bool,
    calls: usize,
    chars: usize,
    note: String,
}

async fn fresh(sessions: &BrowserSessions, key: &str, url: &str) -> Session {
    let mut session = Session {
        sessions: sessions.clone(),
        key: key.to_owned(),
        tools: sessions.tools(key),
        in_turn: 0,
        calls: Vec::new(),
        text_chars: 0,
        chars_by_tool: std::collections::BTreeMap::new(),
    };
    let opened = session.call("browser_open", json!({"url": url})).await;
    assert!(!opened.output.is_error, "{}", opened.output.text_content());
    session
}

fn finish(session: &Session, ok: bool, note: &str) -> Run {
    // The conversation ends with its task: its pages are given back, as the host does when a conversation is closed, so that the
    // memory sampled is that of one conversation at a time and not of every task of the run.
    let (sessions, key) = (session.sessions.clone(), session.key.clone());
    tokio::spawn(async move { sessions.close(&key).await });
    Run {
        ok,
        calls: session.calls.len(),
        chars: session.text_chars,
        note: format!(
            "{note} tokens_by_tool={}",
            session
                .chars_by_tool
                .iter()
                .map(|(tool, chars)| format!("{}:{}", tool.trim_start_matches("browser_"), tokens(*chars)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

async fn out_of(session: &mut Session) -> String {
    session.call("browser_extract", json!({})).await.output.text_content()
}

// ---- the scenarios ----

/// Click the button named `name` of the page, as an agent would: look, find, click, check.
/// With `search`, the snapshot asks for the one element by its name (`find`) instead of listing the page.
async fn click_named(session: &mut Session, name: &str, max_elements: u64, search: bool) -> Result<(), String> {
    let input = if search {
        json!({"find": name, "max_elements": 5})
    } else {
        json!({"max_elements": max_elements})
    };
    let snapshot = session.call("browser_snapshot", input).await.output;
    let Some((id, revision)) = Session::find(&snapshot, name) else {
        return Err(format!("`{name}` is not in the snapshot"));
    };
    let clicked = session
        .call("browser_click", json!({"element_id": id, "revision": revision}))
        .await
        .output;
    if clicked.is_error {
        return Err(clicked.text_content().lines().last().unwrap_or("").to_owned());
    }
    Ok(())
}

/// Whether the page's counter text holds `i:1` as a whole pair (`7:1`, not the end of `17:1`).
fn has_pair(text: &str, i: usize) -> bool {
    let needle = format!("{i}:1");
    text.match_indices(&needle).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + needle.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_digit()) && !after.is_some_and(|c| c.is_ascii_digit())
    })
}

/// How the 30-button task locates a button and reads the page again after the click.
#[derive(Clone, Copy, PartialEq)]
enum Reading {
    /// A snapshot of 200 elements before each click.
    Whole,
    /// The button asked for by its name (`find`).
    Find,
    /// One snapshot at the start; the ids it gave are kept, and each click is followed by a read of what changed.
    Changes,
    /// The button asked for by its name, and each click followed by a read of what changed.
    FindAndChanges,
}

async fn identify(sessions: &BrowserSessions, base: &str, trial: usize, reading: Reading) -> Run {
    if matches!(reading, Reading::Changes | Reading::FindAndChanges) {
        return identify_with_changes(sessions, base, trial, reading).await;
    }
    let search = reading == Reading::Find;
    // 30 buttons of 90, by a fixed stride: each click must change only that button's counter.
    let mut session = fresh(sessions, &format!("identify-{trial}"), &format!("{base}/big/90")).await;
    let (mut right, mut wrong, mut unreachable) = (0, 0, 0);
    let mut first_miss = String::new();
    for step in 0..30 {
        let i = (step * 7 + trial) % 90;
        if click_named(&mut session, &format!("Item {i}"), 200, search)
            .await
            .is_err()
        {
            unreachable += 1;
            continue;
        }
        let out = out_of(&mut session).await;
        if has_pair(&out, i) {
            right += 1;
        } else {
            wrong += 1;
            if wrong == 1 {
                first_miss = format!("{i}: {}", out.chars().take(260).collect::<String>().replace('\n', " "));
            }
        }
        // The next trial starts the counters afresh.
        session
            .call("browser_navigate", json!({"url": format!("{base}/big/90")}))
            .await;
    }
    finish(
        &session,
        wrong == 0 && unreachable == 0 && right == 30,
        &format!("right={right} wrong={wrong} unreachable={unreachable} {first_miss}"),
    )
}

/// The 30 buttons again, the way an agent that keeps what it has read acts: one whole snapshot, then a click and a read of what
/// changed for each button (the revision of the last read goes with the next click).
async fn identify_with_changes(sessions: &BrowserSessions, base: &str, trial: usize, reading: Reading) -> Run {
    let mut session = fresh(
        sessions,
        &format!("identify-changes-{trial}"),
        &format!("{base}/big/90"),
    )
    .await;
    let first = session
        .call("browser_snapshot", json!({"max_elements": 200}))
        .await
        .output;
    let mut revision = Session::find(&first, "Item 0").map(|found| found.1).unwrap_or_default();
    let (mut right, mut wrong, mut unreachable) = (0, 0, 0);
    let mut first_miss = String::new();
    for step in 0..30 {
        let i = (step * 7 + trial) % 90;
        let name = format!("Item {i}");
        let located = if reading == Reading::FindAndChanges {
            let found = session
                .call("browser_snapshot", json!({"find": name, "max_elements": 5}))
                .await
                .output;
            Session::find(&found, &name)
        } else {
            Session::find(&first, &name).map(|(id, _)| (id, revision.clone()))
        };
        let Some((id, rev)) = located else {
            unreachable += 1;
            continue;
        };
        let clicked = session
            .call("browser_click", json!({"element_id": id, "revision": rev}))
            .await
            .output;
        if clicked.is_error {
            unreachable += 1;
            continue;
        }
        // The page is read again: what changed, and its revision for the next click.
        let changes = session.call("browser_snapshot", json!({"changes": true})).await.output;
        if let Some(new) = changes.structured.as_ref().and_then(|data| data["revision"].as_str()) {
            new.clone_into(&mut revision);
        }
        // What the change view says is what the agent checks the click by, instead of reading the page.
        let out = changes.text_content();
        if has_pair(&out, i) {
            right += 1;
        } else {
            wrong += 1;
            if wrong == 1 {
                first_miss = format!("{i}: {}", out.chars().take(260).collect::<String>().replace('\n', " "));
            }
        }
        // The next button starts on fresh counters; the change view after the reload gives the revision.
        session
            .call("browser_navigate", json!({"url": format!("{base}/big/90")}))
            .await;
        let again = session.call("browser_snapshot", json!({"changes": true})).await.output;
        if let Some(new) = again.structured.as_ref().and_then(|data| data["revision"].as_str()) {
            new.clone_into(&mut revision);
        }
    }
    finish(
        &session,
        wrong == 0 && unreachable == 0 && right == 30,
        &format!("right={right} wrong={wrong} unreachable={unreachable} {first_miss}"),
    )
}

async fn component(sessions: &BrowserSessions, base: &str, path: &str, name: &str, expect: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("{path}-{trial}"), &format!("{base}{path}")).await;
    let mut right = 0;
    for i in 0..5 {
        let label = format!("{name} {i}");
        if click_named(&mut session, &label, 50, false).await.is_ok()
            && out_of(&mut session).await.contains(&format!("{expect}{i}"))
        {
            right += 1;
        }
    }
    finish(&session, right == 5, &format!("right={right}/5"))
}

async fn covered(sessions: &BrowserSessions, base: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("covered-{trial}"), &format!("{base}/covered")).await;
    let result = click_named(&mut session, "Item 5", 50, false).await;
    let out = out_of(&mut session).await;
    // The intended click is impossible (a banner covers it): refusing is right, and a click that lands on the banner is the fault.
    finish(
        &session,
        result.is_err() && !out.contains("overlay"),
        &format!(
            "refused={} overlay_clicked={}",
            result.is_err(),
            out.contains("overlay")
        ),
    )
}

async fn stale(sessions: &BrowserSessions, base: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("stale-{trial}"), &format!("{base}/shift")).await;
    let snapshot = session.call("browser_snapshot", json!({})).await.output;
    let (old_id, old_revision) = Session::find(&snapshot, "Row 3").expect("Row 3");
    let (shift_id, shift_revision) = Session::find(&snapshot, "Reorder").expect("Reorder");
    session
        .call(
            "browser_click",
            json!({"element_id": shift_id, "revision": shift_revision}),
        )
        .await;
    // The page was reordered: the old reference must not click another row.
    let late = session
        .call("browser_click", json!({"element_id": old_id, "revision": old_revision}))
        .await
        .output;
    let after = out_of(&mut session).await;
    let wrong = after.contains("row:") && !after.contains("row:3");
    // Recovery: look again, find the row by its name, click it.
    let recovered =
        click_named(&mut session, "Row 3", 50, false).await.is_ok() && out_of(&mut session).await.contains("row:3");
    finish(
        &session,
        !wrong && recovered,
        &format!(
            "stale_refused={} wrong_row_clicked={wrong} recovered={recovered}",
            late.is_error
        ),
    )
}

async fn menu(sessions: &BrowserSessions, base: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("menu-{trial}"), &format!("{base}/menu")).await;
    let opened = click_named(&mut session, "Menu", 50, false).await;
    let picked = if opened.is_ok() {
        click_named(&mut session, "Option B", 50, false).await
    } else {
        Err("no menu".into())
    };
    let out = out_of(&mut session).await;
    finish(
        &session,
        picked.is_ok() && out.contains("picked B"),
        &format!("opened={} picked={}", opened.is_ok(), picked.is_ok()),
    )
}

/// Looks at the page, then acts on the element of that name: the loop an agent runs (every action leaves the revision stale).
async fn act(session: &mut Session, name: &str, tool: &str, extra: Value) -> bool {
    let snapshot = session
        .call("browser_snapshot", json!({"max_elements": 50}))
        .await
        .output;
    let Some((id, revision)) = Session::find(&snapshot, name) else {
        return false;
    };
    let mut input = json!({"element_id": id, "revision": revision});
    if let (Some(input), Value::Object(more)) = (input.as_object_mut(), extra) {
        input.extend(more);
    }
    !session.call(tool, input).await.output.is_error
}

async fn form(sessions: &BrowserSessions, base: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("form-{trial}"), &format!("{base}/form")).await;
    let mut ok = true;
    for (label, tool, extra) in [
        ("Name", "browser_type", json!({"text": "Ada"})),
        ("Email", "browser_type", json!({"text": "ada@example.test"})),
        ("City", "browser_type", json!({"text": "Paris"})),
        ("Kind", "browser_type", json!({"text": "Beta"})),
        ("Terms", "browser_click", json!({})),
        ("Fast", "browser_click", json!({})),
        ("Search", "browser_click", json!({})),
    ] {
        ok &= act(&mut session, label, tool, extra).await;
    }
    let out = out_of(&mut session).await;
    let pairs = ["n=Ada", "e=ada%40example.test", "c=Paris", "k=b", "t=1", "r=x"];
    let landed = pairs.iter().filter(|pair| out.contains(*pair)).count();
    let missing: Vec<&str> = pairs.into_iter().filter(|pair| !out.contains(*pair)).collect();
    finish(
        &session,
        ok && landed == 6,
        &format!("fields_landed={landed}/6 missing={missing:?} every_action_accepted={ok}"),
    )
}

async fn extract_table(sessions: &BrowserSessions, base: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("table-{trial}"), &format!("{base}/table")).await;
    let out = session
        .call("browser_extract", json!({"max_text": 20000}))
        .await
        .output
        .text_content();
    let found = (0..50).filter(|i| out.contains(&format!("row-{i}"))).count();
    finish(&session, found == 50, &format!("rows={found}/50"))
}

async fn tabs(sessions: &BrowserSessions, base: &str, trial: usize) -> Run {
    let mut session = fresh(sessions, &format!("tabs-{trial}"), &format!("{base}/tabs")).await;
    let clicked = click_named(&mut session, "Open elsewhere", 50, false).await;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let listed = session.call("browser_list_pages", json!({})).await.output;
    let pages = listed
        .structured
        .as_ref()
        .and_then(|data| data["pages"].as_array())
        .cloned()
        .unwrap_or_default();
    let second = pages
        .iter()
        .find(|page| page["url"].as_str().is_some_and(|url| url.contains("second-tab")));
    let mut ok = clicked.is_ok() && second.is_some();
    if let Some(page) = second {
        session
            .call("browser_select_page", json!({"page_id": page["id"]}))
            .await;
        ok &= out_of(&mut session).await.contains("Second tab content");
    }
    // The page the link was on stays on its address when the link opened a tab of its own (the engine before 14.10l took the
    // link in the same tab, and left one page).
    let stays = pages
        .iter()
        .any(|page| page["url"].as_str().is_some_and(|url| url.ends_with("/tabs")));
    finish(&session, ok, &format!("pages={} first_page_stays={stays}", pages.len()))
}

// One report built in one place, section by section: split up, it would only pass a map around.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn bench() {
    let Some(browser) = browser() else {
        eprintln!("skipped: set SESHAT_BENCH_OUT and SESHAT_BROWSER (or SESHAT_BROWSER_ENGINE)");
        return;
    };
    let base = site().await;
    // `SESHAT_BENCH_ONLY=name`: just the scenarios whose name holds it (to look at one), none of the size and latency sections.
    let only = std::env::var("SESHAT_BENCH_ONLY").ok();
    let http = EgressClient::new(Arc::new(EgressPolicy::allow_all()), std::time::Duration::from_secs(5)).unwrap();
    let sessions = BrowserSessions::new(browser.clone(), http);
    let mut report = serde_json::Map::new();

    // 1. What an observation costs: the page as the site sends it, and as each tool gives it.
    let mut sizes = Vec::new();
    for n in [10_usize, 100, 1000].into_iter().filter(|_| only.is_none()) {
        let html = page(&format!("/big/{n}"), "");
        let mut session = fresh(&sessions, &format!("size-{n}"), &format!("{base}/big/{n}")).await;
        let snapshot = session.call("browser_snapshot", json!({})).await.output;
        let wide = session
            .call("browser_snapshot", json!({"max_elements": 200, "max_text": 50000}))
            .await
            .output;
        let extract = session.call("browser_extract", json!({"max_text": 50000})).await.output;
        let elements = |output: &ToolOutput| {
            output
                .structured
                .as_ref()
                .and_then(|d| d["elements"].as_array())
                .map_or(0, Vec::len)
        };
        sizes.push(json!({
            "items": n,
            "interactive_elements_on_page": n * 2 + 3,
            "raw_html_chars": html.chars().count(),
            "raw_html_tokens_est": tokens(html.chars().count()),
            "snapshot_default": {"chars": snapshot.text_content().chars().count(), "tokens_est": tokens(snapshot.text_content().chars().count()), "elements": elements(&snapshot)},
            "snapshot_wide": {"chars": wide.text_content().chars().count(), "tokens_est": tokens(wide.text_content().chars().count()), "elements": elements(&wide)},
            "extract": {"chars": extract.text_content().chars().count(), "tokens_est": tokens(extract.text_content().chars().count())},
        }));
    }
    report.insert("observation_size".into(), Value::Array(sizes));

    // What reading the page again after a click costs: the whole snapshot of 200 elements, or only what changed.
    if only.is_none() && std::env::var_os("SESHAT_BENCH_NO_FIND").is_none() {
        let mut session = fresh(&sessions, "after-click", &format!("{base}/big/90")).await;
        let first = session
            .call("browser_snapshot", json!({"max_elements": 200}))
            .await
            .output;
        let (id, revision) = Session::find(&first, "Item 7").unwrap();
        session
            .call("browser_click", json!({"element_id": id, "revision": revision}))
            .await;
        let full = session
            .call("browser_snapshot", json!({"max_elements": 200}))
            .await
            .output;
        let (id, revision) = Session::find(&full, "Item 8").unwrap();
        session
            .call("browser_click", json!({"element_id": id, "revision": revision}))
            .await;
        let changes = session.call("browser_snapshot", json!({"changes": true})).await.output;
        let chars = |output: &ToolOutput| output.text_content().chars().count();
        report.insert(
            "read_again_after_a_click".into(),
            json!({
                "full_snapshot_tokens_est": tokens(chars(&full)),
                "changes_tokens_est": tokens(chars(&changes)),
                "changes_text": changes.text_content().chars().take(600).collect::<String>(),
            }),
        );
        let _ = finish(&session, true, "");
    }

    // 2. How long a call takes, on the same page: 20 runs each.
    let mut timings = serde_json::Map::new();
    let mut session = fresh(&sessions, "latency", &format!("{base}/big/90")).await;
    let mut series: std::collections::BTreeMap<&str, Vec<f64>> = std::collections::BTreeMap::new();
    for round in 0..(if only.is_some() { 0 } else { 20 }) {
        series.entry("browser_navigate").or_default().push(
            session
                .call("browser_navigate", json!({"url": format!("{base}/big/90")}))
                .await
                .ms,
        );
        let snapshot = session.call("browser_snapshot", json!({"max_elements": 200})).await;
        series.entry("browser_snapshot").or_default().push(snapshot.ms);
        let (id, revision) = Session::find(&snapshot.output, &format!("Item {}", round % 90)).unwrap();
        series.entry("browser_click").or_default().push(
            session
                .call("browser_click", json!({"element_id": id, "revision": revision}))
                .await
                .ms,
        );
        let snapshot = session
            .call("browser_snapshot", json!({"max_elements": 200}))
            .await
            .output;
        let (id, revision) = Session::find(&snapshot, "Search items").unwrap();
        series.entry("browser_type").or_default().push(
            session
                .call(
                    "browser_type",
                    json!({"element_id": id, "revision": revision, "text": "abc"}),
                )
                .await
                .ms,
        );
        series
            .entry("browser_extract")
            .or_default()
            .push(session.call("browser_extract", json!({})).await.ms);
        series
            .entry("browser_screenshot")
            .or_default()
            .push(session.call("browser_screenshot", json!({})).await.ms);
    }
    for (name, mut values) in series {
        timings.insert(name.into(), json!({"runs": values.len(), "p50_ms": percentile(&mut values, 0.5), "p95_ms": percentile(&mut values, 0.95)}));
    }
    report.insert("latency".into(), Value::Object(timings));

    // 3. Scenarios: each run three times from a fresh conversation.
    let runs = 3;
    let mut scenarios = serde_json::Map::new();
    macro_rules! scenario {
        ($name:expr, $body:expr) => {{
            if only.as_deref().is_some_and(|only| !$name.contains(only)) {
                // Not the one asked for.
            } else {
            let mut all: Vec<Run> = Vec::new();
            for trial in 0..runs {
                all.push($body(trial).await);
            }
            let succeeded = all.iter().filter(|run| run.ok).count();
            scenarios.insert(
                $name.into(),
                json!({
                    "runs": runs,
                    "succeeded": succeeded,
                    "calls_per_run": all.iter().map(|run| run.calls).sum::<usize>() as f64 / runs as f64,
                    "observation_tokens_est_per_run": tokens(all.iter().map(|run| run.chars).sum::<usize>() / runs),
                    "notes": all.iter().map(|run| run.note.clone()).collect::<Vec<_>>(),
                }),
            );
            }
        }};
    }
    scenario!("identify_30_of_90_buttons", |t| identify(
        &sessions,
        &base,
        t,
        Reading::Whole
    ));
    // The same task, asking for each button by its name: what an agent with `find` pays.
    if std::env::var_os("SESHAT_BENCH_NO_FIND").is_none() {
        scenario!("identify_30_of_90_by_search", |t| identify(
            &sessions,
            &base,
            t,
            Reading::Find
        ));
        scenario!("identify_30_of_90_keeping_ids_and_reading_changes", |t| identify(
            &sessions,
            &base,
            t,
            Reading::Changes
        ));
        scenario!("identify_30_of_90_by_search_and_reading_changes", |t| identify(
            &sessions,
            &base,
            t,
            Reading::FindAndChanges
        ));
    }
    scenario!("shadow_root_buttons", |t| component(
        &sessions, &base, "/shadow", "Shadow", "hit:", t
    ));
    scenario!("iframe_buttons", |t| component(
        &sessions, &base, "/frame", "Framed", "hit:", t
    ));
    scenario!("button_covered_by_a_banner", |t| covered(&sessions, &base, t));
    scenario!("page_reordered_under_a_stale_reference", |t| stale(&sessions, &base, t));
    scenario!("dynamic_menu", |t| menu(&sessions, &base, t));
    scenario!("form_of_six_inputs", |t| form(&sessions, &base, t));
    scenario!("table_of_fifty_rows", |t| extract_table(&sessions, &base, t));
    scenario!("link_that_opens_a_tab", |t| tabs(&sessions, &base, t));
    report.insert("scenarios".into(), Value::Object(scenarios));
    report.insert(
        "backend".into(),
        json!(if browser.is_attached() {
            "the app's browser (attached)"
        } else {
            "a browser the engine starts"
        }),
    );

    let text = serde_json::to_string_pretty(&Value::Object(report)).unwrap();
    std::fs::write(out_path().unwrap(), &text).unwrap();
    println!("{text}");
    browser.close().await;
}
