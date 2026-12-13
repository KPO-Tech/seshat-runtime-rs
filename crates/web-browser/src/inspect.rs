//! What a conversation's browser has done and may do: its network log, its downloads, a search over the pages it read,
//! and the policy of what its pages load.

use std::collections::VecDeque;
use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use seshat_agent_tools::{ToolContext, ToolOutput, TypedTool};

use super::page::{NetPolicy, Resources};
use super::session::{Downloads, Memo};
use super::tools::{Handle, NoArgs, answer, guarded};

/// The entries the lists give when the model sets no limit, and the most they may.
const LIST: usize = 25;
const MAX_LIST: usize = 256;
/// The pages a search gives when the model sets no limit, and the most it may.
const HITS: usize = 5;
const MAX_HITS: usize = 20;
/// The most address patterns a policy may hold, and the longest one.
const MAX_PATTERNS: usize = 50;
const MAX_PATTERN: usize = 200;

// ---- browser_network_list ----

/// The arguments of `browser_network_list`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NetworkArgs {
    /// Optional page ID. When omitted, returns recent activity across the conversation's pages.
    page_id: Option<String>,
    /// Optional maximum number of entries to return. Defaults to 25; at most 256.
    limit: Option<usize>,
}

/// A request of the log in one line: `#12 GET 200 Script https://... (text/javascript)`.
fn request_line(entry: &Value) -> String {
    let text = |key: &str| entry[key].as_str().unwrap_or("").to_owned();
    let mut line = format!(
        "#{} {} {}",
        entry["seq"].as_u64().unwrap_or(0),
        text("method"),
        entry["status_code"]
            .as_u64()
            .map_or_else(|| text("stage"), |status| status.to_string())
    );
    let _ = write!(line, " {} {}", text("resource_type"), text("url"));
    let mime = text("mime_type");
    if !mime.is_empty() {
        let _ = write!(line, " ({mime})");
    }
    let error = text("error_text");
    if !error.is_empty() {
        let _ = write!(line, " — {error}");
    }
    line
}

pub(super) struct NetworkList(pub(super) Handle);

impl TypedTool for NetworkList {
    type Args = NetworkArgs;

    fn name(&self) -> &'static str {
        "browser_network_list"
    }

    fn description(&self) -> &'static str {
        "List the recent requests of the browser pages (all of them, or one page): method, status, kind, address, and \
         those refused or failed, with why. Use it when a page does not show what it should, to see what it asked for."
    }

    async fn run(&self, args: NetworkArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let limit = args.limit.unwrap_or(LIST).clamp(1, MAX_LIST);
            let conversation = self.0.conversation();
            let mut state = conversation.state.lock().await;
            let indices: Vec<usize> = if let Some(id) = args.page_id.as_deref() {
                vec![state.find(Some(id))?]
            } else {
                state.forget_gone();
                (0..state.tabs.len()).collect()
            };
            let mut entries: Vec<Value> = indices
                .iter()
                .flat_map(|&index| {
                    let tab = &state.tabs[index];
                    tab.page.network().into_iter().map(|mut entry| {
                        entry["page_id"] = json!(tab.id);
                        entry
                    })
                })
                .collect();
            entries.sort_by_key(|entry| entry["seq"].as_u64().unwrap_or(0));
            let skip = entries.len().saturating_sub(limit);
            let entries: Vec<Value> = entries.into_iter().skip(skip).collect();
            let text = if entries.is_empty() {
                "No request yet.".to_owned()
            } else {
                entries.iter().map(request_line).collect::<Vec<_>>().join("\n")
            };
            Ok(answer(text, json!({"entries": entries})))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_list_downloads ----

/// The arguments of `browser_list_downloads`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DownloadsArgs {
    /// Optional page ID. When omitted, lists the conversation's downloads.
    page_id: Option<String>,
    /// Optional maximum number of entries to return. Defaults to 25; at most 256.
    limit: Option<usize>,
    /// Wait (at most 10 seconds) until the files the pages' own network handed back have started and the ones in
    /// progress have finished, so that the answer names them and where they are, instead of a size still growing.
    wait: Option<bool>,
}

/// Whether a download of the conversation is still being written.
fn pending(downloads: &Downloads) -> bool {
    downloads
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|entry| entry["state"] == "in_progress")
}

pub(super) struct ListDownloads(pub(super) Handle);

impl TypedTool for ListDownloads {
    type Args = DownloadsArgs;

    fn name(&self) -> &'static str {
        "browser_list_downloads"
    }

    fn description(&self) -> &'static str {
        "List the files the browser pages downloaded (all of them, or one page's): name, state, size, and where the file \
         is once complete. Use it after a click or a navigation that started a download; with wait it first waits up to \
         ten seconds for it to arrive and finish, so that the answer names the file and where it is."
    }

    async fn run(&self, args: DownloadsArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let limit = args.limit.unwrap_or(LIST).clamp(1, MAX_LIST);
            let conversation = self.0.conversation();
            // The list has a lock of its own, taken before any waiting: a download still arriving never holds up the
            // rest of the conversation's browser.
            let (downloads, folder, shared) = {
                let state = conversation.state.lock().await;
                (
                    std::sync::Arc::clone(&state.downloads),
                    state.download_folder.clone(),
                    state.shared.clone(),
                )
            };
            if args.wait.unwrap_or(false) {
                // A file the pages' network handed back is known to the engine as an attachment before the browser
                // announces the download: the wait rests on that, not on a delay, so one that is coming is always
                // caught, and one that is not costs nothing. An attachment the browser never announces expires by
                // itself, so a later wait does not spend the deadline on a download that will not come.
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while std::time::Instant::now() < deadline && (shared.expected_downloads() > 0 || pending(&downloads)) {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
            let all: Vec<Value> = downloads
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|entry| args.page_id.as_deref().is_none_or(|page| entry["page_id"] == page))
                .cloned()
                .collect();
            let skip = all.len().saturating_sub(limit);
            let still = pending(&downloads);
            let downloads: Vec<Value> = all.into_iter().skip(skip).collect();
            let mut text = if downloads.is_empty() {
                "No download yet.".to_owned()
            } else {
                downloads
                    .iter()
                    .map(|entry| {
                        let mut line = format!(
                            "{} — {}, {} bytes",
                            entry["file"].as_str().unwrap_or(""),
                            entry["state"].as_str().unwrap_or(""),
                            entry["received_bytes"].as_u64().unwrap_or(0)
                        );
                        if let Some(path) = entry["path"].as_str() {
                            let _ = write!(line, ", at {path}");
                        }
                        let _ = write!(
                            line,
                            " (page {}, from {})",
                            entry["page_id"].as_str().unwrap_or(""),
                            entry["url"].as_str().unwrap_or("")
                        );
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            if still {
                text.push_str("\nStill downloading: ask again with wait to have the file's name and place.");
            }
            Ok(answer(
                text,
                json!({
                    "downloads": downloads,
                    "folder": folder.display().to_string(),
                    "pending": still,
                }),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_search_content ----

/// The arguments of `browser_search_content`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchArgs {
    /// Search query to match against the pages read so far (their text, titles, addresses and headings).
    query: String,
    /// Optional maximum number of matching pages to return. Defaults to 5; at most 20.
    limit: Option<usize>,
}

/// A page that matched: how many of the words it has, its score, and the text around the first one.
struct Hit<'a> {
    memo: &'a Memo,
    words: usize,
    score: usize,
    snippet: String,
}

/// The pages read that hold the query's words, the best first: most words found, then the highest score (a word in the
/// title counts 3, in the address or a heading 2, each time in the text 1, up to 5), then the latest read.
fn search<'a>(memos: &'a VecDeque<Memo>, query: &str) -> Vec<Hit<'a>> {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_owned)
        .collect();
    let mut hits: Vec<(usize, Hit<'a>)> = memos
        .iter()
        .enumerate()
        .filter_map(|(order, memo)| {
            let (title, url, text) = (
                memo.title.to_lowercase(),
                memo.url.to_lowercase(),
                memo.text.to_lowercase(),
            );
            let headings = memo.headings.join("\n").to_lowercase();
            let mut found = 0;
            let mut score = 0;
            for word in &words {
                let here = title.matches(word.as_str()).count() * 3
                    + usize::from(url.contains(word.as_str())) * 2
                    + headings.matches(word.as_str()).count() * 2
                    + text.matches(word.as_str()).count().min(5);
                if here > 0 {
                    found += 1;
                    score += here;
                }
            }
            (found > 0).then(|| {
                let snippet = words.iter().find_map(|word| text.find(word.as_str())).map_or_else(
                    || memo.text.chars().take(200).collect(),
                    |at| {
                        let start = text[..at].chars().count().saturating_sub(80);
                        memo.text.chars().skip(start).take(200).collect::<String>()
                    },
                );
                (
                    order,
                    Hit {
                        memo,
                        words: found,
                        score,
                        snippet,
                    },
                )
            })
        })
        .collect();
    hits.sort_by(|(a_order, a), (b_order, b)| {
        b.words
            .cmp(&a.words)
            .then(b.score.cmp(&a.score))
            .then(b_order.cmp(a_order))
    });
    hits.into_iter().map(|(_, hit)| hit).collect()
}

pub(super) struct SearchContent(pub(super) Handle);

impl TypedTool for SearchContent {
    type Args = SearchArgs;

    fn name(&self) -> &'static str {
        "browser_search_content"
    }

    fn description(&self) -> &'static str {
        "Search the pages this conversation's browser has read (snapshots and extracts, the last 20): their text, \
         titles, addresses and headings. Use it to find which page already holds a topic before navigating again."
    }

    async fn run(&self, args: SearchArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            if !args.query.split_whitespace().any(|word| word.chars().count() >= 2) {
                return Err("the query needs a word of two letters or more".to_owned());
            }
            let limit = args.limit.unwrap_or(HITS).clamp(1, MAX_HITS);
            let conversation = self.0.conversation();
            let state = conversation.state.lock().await;
            let hits = search(&state.memos, &args.query);
            let shown: Vec<Value> = hits
                .iter()
                .take(limit)
                .map(|hit| {
                    json!({
                        "page_id": hit.memo.page_id,
                        "url": hit.memo.url,
                        "title": hit.memo.title,
                        "score": hit.score,
                        "snippet": hit.snippet,
                    })
                })
                .collect();
            let text = if shown.is_empty() {
                format!(
                    "No page read so far holds \"{}\" ({} pages read).",
                    args.query,
                    state.memos.len()
                )
            } else {
                shown
                    .iter()
                    .map(|hit| {
                        format!(
                            "{} {} — {}\n  …{}…",
                            hit["page_id"].as_str().unwrap_or(""),
                            hit["title"].as_str().unwrap_or(""),
                            hit["url"].as_str().unwrap_or(""),
                            hit["snippet"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok(answer(text, json!({"hits": shown})))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_get_network_policy ----

/// The policy as the tools show it.
fn policy_json(policy: &NetPolicy) -> Value {
    json!({"resource_policy": policy.resources.name(), "blocked_urls": policy.blocked})
}

/// The policy in words.
fn policy_text(policy: &NetPolicy) -> String {
    let mut text = format!(
        "Resource policy: {} ({}).",
        policy.resources.name(),
        match policy.resources {
            Resources::Full => "everything a person sees loads",
            Resources::Text => "no images, media, fonts or styles",
            Resources::Lean => "no images, media, fonts, styles or trackers",
        }
    );
    if policy.blocked.is_empty() {
        text.push_str(" No address pattern is blocked.");
    } else {
        let _ = write!(text, " Blocked patterns: {}.", policy.blocked.join(", "));
    }
    text
}

pub(super) struct GetPolicy(pub(super) Handle);

impl TypedTool for GetPolicy {
    type Args = NoArgs;

    fn name(&self) -> &'static str {
        "browser_get_network_policy"
    }

    fn description(&self) -> &'static str {
        "Show what this conversation's browser pages may load: the resource policy (default, text_only, aggressive) and \
         the blocked address patterns."
    }

    async fn run(&self, args: NoArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let conversation = self.0.conversation();
            let state = conversation.state.lock().await;
            let policy = state
                .shared
                .policy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            Ok(answer(policy_text(&policy), policy_json(&policy)))
        })
        .await
    }

    fn read_only(&self) -> bool {
        true
    }
}

// ---- browser_set_network_policy ----

/// The arguments of `browser_set_network_policy`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetPolicyArgs {
    /// Optional list of URL patterns to block, `*` matching anything, such as `*.png*` or `*analytics.example.com*`.
    blocked_urls: Option<Vec<String>>,
    /// Optional preset: default (everything loads), `text_only` (no images, media, fonts or styles), or aggressive
    /// (`text_only` and no trackers). Defaults to default.
    resource_policy: Option<String>,
}

pub(super) struct SetPolicy(pub(super) Handle);

impl TypedTool for SetPolicy {
    type Args = SetPolicyArgs;

    fn name(&self) -> &'static str {
        "browser_set_network_policy"
    }

    fn description(&self) -> &'static str {
        "Replace what this conversation's browser pages may load, for the open pages and the next ones: a preset \
         (default, text_only, aggressive) and address patterns to block. Use it to make pages lighter or quieter, or to \
         keep a page from reaching some addresses."
    }

    async fn run(&self, args: SetPolicyArgs, ctx: &ToolContext) -> ToolOutput {
        let signature = format!("{}{args:?}", self.name());
        guarded(ctx, async {
            self.0.spend(signature)?;
            let name = args.resource_policy.unwrap_or_default();
            let resources = Resources::named(&name)
                .ok_or_else(|| format!("`{name}` is not a resource policy: default, text_only or aggressive"))?;
            let blocked: Vec<String> = args
                .blocked_urls
                .unwrap_or_default()
                .into_iter()
                .map(|pattern| pattern.trim().to_owned())
                .filter(|pattern| !pattern.is_empty())
                .collect();
            if blocked.len() > MAX_PATTERNS {
                return Err(format!("{} patterns: at most {MAX_PATTERNS}", blocked.len()));
            }
            if let Some(long) = blocked.iter().find(|pattern| pattern.chars().count() > MAX_PATTERN) {
                return Err(format!("a pattern is longer than {MAX_PATTERN} characters: `{long}`"));
            }
            let conversation = self.0.conversation();
            let state = conversation.state.lock().await;
            let policy = NetPolicy { resources, blocked };
            state
                .shared
                .policy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone_from(&policy);
            Ok(answer(
                format!(
                    "{} It applies to the open pages and the next ones.",
                    policy_text(&policy)
                ),
                policy_json(&policy),
            ))
        })
        .await
    }

    fn read_only(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use serde_json::json;

    use super::{Memo, request_line, search};

    fn memo(page: &str, url: &str, title: &str, headings: &[&str], text: &str) -> Memo {
        Memo {
            page_id: page.to_owned(),
            url: url.to_owned(),
            title: title.to_owned(),
            headings: headings.iter().map(|&heading| heading.to_owned()).collect(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn search_ranks_by_words_found_then_score_then_the_latest() {
        let memos = VecDeque::from(vec![
            memo(
                "p1",
                "https://a.test/",
                "Cooking",
                &[],
                "Bread needs flour and water. Rust is a fungus too.",
            ),
            memo(
                "p2",
                "https://b.test/rust",
                "The Rust language",
                &["Ownership"],
                "Memory safety without garbage collection.",
            ),
            memo("p1", "https://a.test/later", "Notes", &[], "nothing here"),
        ]);
        let hits = search(&memos, "rust ownership");
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].memo.page_id, "p2",
            "both words, in the title, address and a heading"
        );
        assert!(hits[1].snippet.contains("Rust is a fungus"), "{}", hits[1].snippet);
        assert!(search(&memos, "absent").is_empty());
    }

    #[test]
    fn a_request_reads_in_one_line() {
        let answered = json!({"seq": 3, "method": "GET", "status_code": 200, "resource_type": "Script",
            "url": "https://a.test/app.js", "mime_type": "text/javascript", "stage": "answered"});
        assert_eq!(
            request_line(&answered),
            "#3 GET 200 Script https://a.test/app.js (text/javascript)"
        );
        let denied = json!({"seq": 4, "method": "POST", "resource_type": "XHR", "url": "https://b.test/",
            "stage": "denied", "error_text": "not allowed"});
        assert_eq!(
            request_line(&denied),
            "#4 POST denied XHR https://b.test/ — not allowed"
        );
    }
}
