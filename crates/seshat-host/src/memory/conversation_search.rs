//! `session_search` and `session_read` (20.1): the agent searches what was said in past conversations, to carry on a long job across sessions
//! ("what did we conclude about land titles in Senegal?"). The words of the person and of the agent are searched, the part
//! a compaction archived included; tool results are not. A search stays in the person's conversations; in a project's
//! conversation it stays in that project (and the conversations of no project) unless the agent asks for all of them. The
//! conversation the agent is in is never returned: it already has it.

use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_loop::session::{MessageHit, SessionId, SessionStore};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

/// The name of the search tool.
pub const SESSION_SEARCH_TOOL: &str = "session_search";
/// The name of the tool that reads the messages of a past conversation.
pub const SESSION_READ_TOOL: &str = "session_read";

/// How many passages of one conversation a search returns: more of the same conversation would crowd out the others.
const PER_SESSION: usize = 2;
/// How many messages a read returns by default and at most, and the most characters of one message it shows.
const READ_DEFAULT: usize = 4;
const READ_MAX: usize = 10;
const READ_CHARS: usize = 4_000;

/// How many passages a search returns by default and at most.
const DEFAULT_LIMIT: usize = 6;
const MAX_LIMIT: usize = 12;
/// How many more hits are fetched than asked for, so that those filtered out do not leave the answer short.
const OVERFETCH: usize = 6;

struct SessionSearch {
    spec: ToolSpec,
    store: Arc<dyn SessionStore>,
    /// The conversation the agent is in, and its project if it has one.
    current: SessionId,
    project: Option<String>,
}

/// The tool, for the conversation `current` (in `project`, if any).
#[must_use]
pub(crate) fn tool(store: Arc<dyn SessionStore>, current: SessionId, project: Option<String>) -> Arc<dyn Tool> {
    Arc::new(SessionSearch {
        spec: ToolSpec::new(
            SESSION_SEARCH_TOOL,
            "Search what was said in past conversations (the person's questions and your answers, even what a compaction took \
             out): to carry on a job started in an earlier conversation, or to find what was already concluded before you \
             redo it. Returns short passages with their conversation and message number (at most two per conversation). A hit \
             on a question is usually followed by its answer: read it with session_read (the conversation and the message \
             number) instead of searching again with other words; one search is usually enough. It does not search tool \
             results, files or this conversation. In a project's conversation it searches that project's conversations; pass \
             scope `all` to search every conversation of the person.",
            json!({"type": "object", "properties": {
                "query": {"type": "string", "description": "The words to look for: the subject, names, figures."},
                "scope": {"type": "string", "enum": ["project", "all"], "description": "project (default): this project's conversations, or all when this one has no project; all: every conversation."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 12, "description": "How many passages (6 by default)."}
            }, "required": ["query"]}),
        ),
        store,
        current,
        project,
    })
}

impl Tool for SessionSearch {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            let Some(query) = input
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|q| !q.is_empty())
            else {
                return ToolOutput::error("`query` is required");
            };
            let everywhere = match input.get("scope").and_then(Value::as_str) {
                None | Some("project") => false,
                Some("all") => true,
                Some(other) => return ToolOutput::error(format!("`{other}` is not a scope: use project or all")),
            };
            let limit = input.get("limit").and_then(Value::as_u64).map_or(DEFAULT_LIMIT, |n| {
                usize::try_from(n).unwrap_or(MAX_LIMIT).clamp(1, MAX_LIMIT)
            });
            let words = seshat_agent_memory::search_words(query);
            if words.is_empty() {
                return ToolOutput::error("the query has no word to look for");
            }
            let hits = match self.store.search(&words, limit * OVERFETCH).await {
                Ok(hits) => hits,
                Err(error) => return ToolOutput::error(error.message()),
            };
            let mut per_session: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
            let kept: Vec<&MessageHit> = hits
                .iter()
                .filter(|hit| hit.session != self.current)
                .filter(|hit| everywhere || self.in_scope(hit))
                .filter(|hit| {
                    let seen = per_session.entry(hit.session.as_str()).or_insert(0);
                    *seen += 1;
                    *seen <= PER_SESSION
                })
                .take(limit)
                .collect();
            if kept.is_empty() {
                return ToolOutput::text("No past conversation matches.");
            }
            ToolOutput::text(render(&kept))
        })
    }

    fn read_only(&self) -> bool {
        true
    }
}

impl SessionSearch {
    /// Whether a hit is in the conversation's project, or in a conversation of no project; any hit when this conversation has no
    /// project.
    fn in_scope(&self, hit: &MessageHit) -> bool {
        let Some(project) = &self.project else {
            return true;
        };
        match hit.metadata.get("project").and_then(Value::as_str) {
            None => true,
            Some(theirs) => theirs == project,
        }
    }
}

/// The messages of a past conversation, for the agent to read what a search found.
struct SessionRead {
    spec: ToolSpec,
    store: Arc<dyn SessionStore>,
    current: SessionId,
    project: Option<String>,
}

/// The reading tool, for the conversation `current` (in `project`, if any).
#[must_use]
pub(crate) fn read_tool(store: Arc<dyn SessionStore>, current: SessionId, project: Option<String>) -> Arc<dyn Tool> {
    Arc::new(SessionRead {
        spec: ToolSpec::new(
            SESSION_READ_TOOL,
            "Read messages of a past conversation, as session_search showed them: give the conversation id and the message number \
             to start from, and how many messages (4 by default, 10 at most). Returns the words of the person and of the agent, \
             in order (not the tool results). Use it to read the answer after a question that a search found, or a whole \
             conclusion, instead of searching again. Set `archived` for a message a compaction took out of that conversation.",
            json!({"type": "object", "properties": {
                "session": {"type": "string", "description": "The conversation id, as session_search gives it (session-12)."},
                "from": {"type": "integer", "minimum": 1, "description": "The message number to start from (1 by default)."},
                "count": {"type": "integer", "minimum": 1, "maximum": 10, "description": "How many messages (4 by default)."},
                "archived": {"type": "boolean", "description": "Read the archived messages of that conversation instead of the live ones."},
                "scope": {"type": "string", "enum": ["project", "all"], "description": "As for session_search; `all` reads a conversation of another project."}
            }, "required": ["session"]}),
        ),
        store,
        current,
        project,
    })
}

impl Tool for SessionRead {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            let Some(id) = input
                .get("session")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return ToolOutput::error("`session` is required (session_search shows the ids)");
            };
            if id == self.current.as_str() {
                return ToolOutput::error("that is this conversation: you already have it");
            }
            let from = input
                .get("from")
                .and_then(Value::as_u64)
                .map_or(1, |n| usize::try_from(n).unwrap_or(1).max(1));
            let count = input.get("count").and_then(Value::as_u64).map_or(READ_DEFAULT, |n| {
                usize::try_from(n).unwrap_or(READ_MAX).clamp(1, READ_MAX)
            });
            let archived = input.get("archived").and_then(Value::as_bool).unwrap_or(false);
            let everywhere = input.get("scope").and_then(Value::as_str) == Some("all");
            let session = match self.store.load(&SessionId::new(id)).await {
                Ok(Some(session)) => session,
                Ok(None) => return ToolOutput::error(format!("there is no conversation `{id}`")),
                Err(error) => return ToolOutput::error(error.message()),
            };
            let theirs = session.metadata.get("project").and_then(Value::as_str);
            if !everywhere
                && self
                    .project
                    .as_deref()
                    .is_some_and(|mine| theirs.is_some_and(|theirs| theirs != mine))
            {
                return ToolOutput::error("that conversation belongs to another project: pass scope `all` to read it");
            }
            let messages = if archived { &session.archived } else { &session.messages };
            let shown: Vec<String> = messages
                .iter()
                .enumerate()
                .skip(from - 1)
                .filter_map(|(i, message)| {
                    let text = message.text();
                    let text = text.trim();
                    (!text.is_empty()).then(|| {
                        let role = match message.role {
                            seshat_core_types::Role::User => "user",
                            seshat_core_types::Role::Assistant => "assistant",
                        };
                        let cut: String = text.chars().take(READ_CHARS).collect();
                        let more = if text.chars().count() > READ_CHARS {
                            " […]"
                        } else {
                            ""
                        };
                        format!("[{} · message {}] {cut}{more}", role, i + 1)
                    })
                })
                .take(count)
                .collect();
            if shown.is_empty() {
                return ToolOutput::error(format!(
                    "no message to read from {from} in {} ({} {} messages)",
                    id,
                    messages.len(),
                    if archived { "archived" } else { "live" }
                ));
            }
            ToolOutput::text(shown.join("\n\n"))
        })
    }

    fn read_only(&self) -> bool {
        true
    }
}

fn render(hits: &[&MessageHit]) -> String {
    let mut out = String::new();
    for hit in hits {
        let title = hit
            .metadata
            .get("title")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .unwrap_or("untitled");
        let _ = writeln!(
            out,
            "- {} \"{title}\" ({}, message {}{}): {}",
            hit.session.as_str(),
            hit.role,
            hit.position + 1,
            if hit.archived { ", archived" } else { "" },
            hit.passage.trim().replace('\n', " ")
        );
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;
    use seshat_agent_loop::session::MemoryStore;
    use seshat_core_types::Message;

    async fn world() -> (Arc<dyn SessionStore>, SessionId, SessionId, SessionId) {
        let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
        let make = |title: &str, project: Option<&str>, text: &str| {
            let mut meta = Map::new();
            meta.insert("title".into(), json!(title));
            if let Some(p) = project {
                meta.insert("project".into(), json!(p));
            }
            let store = Arc::clone(&store);
            let text = text.to_owned();
            async move {
                let session = store.create(meta).await.unwrap();
                store.append(&session.id, &[Message::user(text)]).await.unwrap();
                session.id
            }
        };
        let mine = make("Mine", Some("p1"), "Land titles in Dakar: current notes.").await;
        let same = make("Same project", Some("p1"), "Land titles conclusion for Dakar.").await;
        let other = make("Other project", Some("p2"), "Land titles in Accra.").await;
        let _free = make("No project", None, "Land titles general reading.").await;
        (store, mine, same, other)
    }

    async fn run(tool: &Arc<dyn Tool>, input: Value) -> String {
        let out = tool
            .call(
                input,
                &ToolContext::new(".", seshat_model_api::CancellationToken::new()),
            )
            .await;
        out.text_content()
    }

    #[tokio::test]
    async fn the_default_scope_is_the_project_and_the_current_conversation_is_never_returned() {
        let (store, mine, same, other) = world().await;
        let tool = tool(store, mine.clone(), Some("p1".into()));
        let text = run(&tool, json!({"query": "land titles"})).await;
        assert!(text.contains(same.as_str()) && text.contains("No project"), "{text}");
        assert!(!text.contains(other.as_str()), "another project stays out: {text}");
        assert!(
            !text.contains(&format!("{} \"Mine\"", mine.as_str())),
            "never the current conversation: {text}"
        );
        let all = run(&tool, json!({"query": "land titles", "scope": "all"})).await;
        assert!(all.contains(other.as_str()), "{all}");
    }

    #[tokio::test]
    async fn a_conversation_without_a_project_searches_every_conversation() {
        let (store, mine, _same, other) = world().await;
        let free = store.create(Map::new()).await.unwrap().id;
        let tool = tool(store, free, None);
        let text = run(&tool, json!({"query": "titles"})).await;
        assert!(text.contains(other.as_str()) && text.contains(mine.as_str()), "{text}");
    }

    #[tokio::test]
    async fn bad_queries_are_told() {
        let (store, mine, _, _) = world().await;
        let tool = tool(store, mine, None);
        assert!(run(&tool, json!({})).await.contains("`query` is required"));
        assert!(
            run(&tool, json!({"query": "titles", "scope": "world"}))
                .await
                .contains("not a scope")
        );
        assert!(run(&tool, json!({"query": "?!"})).await.contains("no word"));
        assert!(
            run(&tool, json!({"query": "zanzibar"}))
                .await
                .contains("No past conversation")
        );
    }

    #[tokio::test]
    async fn a_search_gives_at_most_two_passages_of_a_conversation_and_session_read_gives_the_answer() {
        let store: Arc<dyn SessionStore> = Arc::new(MemoryStore::new());
        let mut meta = Map::new();
        meta.insert("title".into(), json!("Risks"));
        let long = store.create(meta).await.unwrap().id;
        store
            .append(
                &long,
                &[
                    Message::user("Risks of buying land: what should I check?"),
                    Message::assistant(
                        "Check the land title first, then the boundary survey, then any dispute at the land registry.",
                    ),
                    Message::user("And the land price?"),
                    Message::assistant("Land prices vary a lot between districts."),
                ],
            )
            .await
            .unwrap();
        let other = store.create(Map::new()).await.unwrap().id;
        let search = tool(Arc::clone(&store), other.clone(), None);
        let found = run(&search, json!({"query": "land", "limit": 10})).await;
        assert_eq!(
            found.lines().count(),
            2,
            "two passages of one conversation at most: {found}"
        );
        let read = read_tool(Arc::clone(&store), other, None);
        let text = run(&read, json!({"session": long.as_str(), "from": 2, "count": 1})).await;
        assert!(
            text.starts_with("[assistant · message 2]") && text.contains("boundary survey"),
            "{text}"
        );
        let two = run(&read, json!({"session": long.as_str(), "from": 1, "count": 2})).await;
        assert!(
            two.contains("message 1") && two.contains("message 2") && !two.contains("message 3"),
            "{two}"
        );
        assert!(
            run(&read, json!({"session": long.as_str(), "from": 50}))
                .await
                .contains("no message to read")
        );
        assert!(
            run(&read, json!({"session": "session-999"}))
                .await
                .contains("no conversation")
        );
        assert!(run(&read, json!({})).await.contains("`session` is required"));
    }

    #[tokio::test]
    async fn session_read_keeps_to_the_project_and_never_reads_the_current_conversation() {
        let (store, mine, same, other) = world().await;
        let read = read_tool(store, mine.clone(), Some("p1".into()));
        assert!(
            run(&read, json!({"session": mine.as_str()}))
                .await
                .contains("you already have it")
        );
        assert!(
            run(&read, json!({"session": same.as_str()}))
                .await
                .contains("message 1")
        );
        assert!(
            run(&read, json!({"session": other.as_str()}))
                .await
                .contains("another project")
        );
        assert!(
            run(&read, json!({"session": other.as_str(), "scope": "all"}))
                .await
                .contains("message 1")
        );
    }
}
