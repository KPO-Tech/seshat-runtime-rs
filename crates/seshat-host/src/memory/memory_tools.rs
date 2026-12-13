//! Memory tools (18.11): the agent searches, saves and forgets memories itself, in the same records the host recalls into a
//! new conversation and the person reads in Settings. The Go runtime offered a knowledge graph (entities, observations,
//! relations); here a memory is a record with a category, a kind and an optional key, so the tools speak that: a memory
//! with a key that already exists replaces the old one, and a forgotten memory is retired, not erased.

use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Value, json};
use seshat_agent_memory::{Category, Memories, Memory, MemoryId, NewMemory, Origin, Scope};
use seshat_agent_tools::{Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::ToolSpec;

/// The names of the memory tools, for a host that defers them behind `tool_search`.
pub const MEMORY_TOOLS: &[&str] = &["memory_search", "memory_save", "memory_forget"];

/// How many memories a search returns at most.
const FOUND: usize = 8;
/// The longest memory the agent saves, in characters.
const MAX_CHARS: usize = 1_000;

#[derive(Clone, Copy)]
enum Which {
    Search,
    Save,
    Forget,
}

struct MemoryTool {
    spec: ToolSpec,
    which: Which,
    store: Arc<dyn Memories>,
    /// The person's scope, and the project's when the conversation is in one.
    user: Scope,
    project: Option<Scope>,
    session: String,
}

/// The three tools for a conversation of `user`, in `project` if any.
#[must_use]
pub(crate) fn tools(
    store: &Arc<dyn Memories>,
    user: &Scope,
    project: Option<&Scope>,
    session: &str,
) -> Vec<Arc<dyn Tool>> {
    let make = |which: Which, name: &str, description: &str, schema: Value| -> Arc<dyn Tool> {
        Arc::new(MemoryTool {
            spec: ToolSpec::new(name, description, schema),
            which,
            store: Arc::clone(store),
            user: user.clone(),
            project: project.cloned(),
            session: session.to_owned(),
        })
    };
    vec![
        make(
            Which::Search,
            "memory_search",
            "Search the long-term memory: what the person or the project asked you to remember or that was learned in earlier \
             conversations (preferences, facts, decisions, procedures). Use it before you ask the person something they may \
             already have told you. Returns the best matches with their ids.",
            json!({"type": "object", "properties": {
                "query": {"type": "string", "description": "Words to look for."}
            }, "required": ["query"]}),
        ),
        make(
            Which::Save,
            "memory_save",
            "Save one memory for later conversations: a lasting preference, fact, decision or procedure, in one self-contained \
             sentence. Save what will matter again (the person's language, a project convention, a pitfall found), not what is \
             only about this task. Give a `key` for a setting that has one (`answer_language`): a memory with that key replaces \
             the old one. Do not save secrets.",
            json!({"type": "object", "properties": {
                "content": {"type": "string", "description": "The memory, one self-contained sentence (at most 1000 characters)."},
                "category": {"type": "string", "enum": ["semantic", "episodic", "procedural", "project"], "description": "semantic: a fact or preference (default); episodic: something that happened; procedural: how to do or avoid something; project: a project decision or convention."},
                "kind": {"type": "string", "description": "A finer kind: preference, fact, decision, procedure, pitfall… (default fact)."},
                "key": {"type": "string", "description": "A name for a setting or preference, so a later memory replaces this one."},
                "scope": {"type": "string", "enum": ["user", "project"], "description": "user: for this person everywhere (default); project: only for this project (when the conversation is in one)."},
                "stated": {"type": "boolean", "description": "True when the person said it themselves, false when you drew it from the conversation (default)."}
            }, "required": ["content"]}),
        ),
        make(
            Which::Forget,
            "memory_forget",
            "Forget a memory by its id (from memory_search): it is retired, no longer recalled, and stays in the history. Use it \
             when the person asks to forget something or when a memory is wrong.",
            json!({"type": "object", "properties": {
                "id": {"type": "integer", "description": "The id of the memory."}
            }, "required": ["id"]}),
        ),
    ]
}

impl Tool for MemoryTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match self.which {
                Which::Search => self.search(&input).await,
                Which::Save => self.save(&input).await,
                Which::Forget => self.forget(&input).await,
            }
        })
    }

    /// Searching changes nothing; saving and forgetting change what the person's memory holds, so they ask like any change.
    fn read_only(&self) -> bool {
        matches!(self.which, Which::Search)
    }
}

impl MemoryTool {
    fn scopes(&self) -> Vec<Scope> {
        std::iter::once(self.user.clone()).chain(self.project.clone()).collect()
    }

    async fn search(&self, input: &Value) -> ToolOutput {
        let Some(query) = text(input, "query") else {
            return ToolOutput::error("`query` is required");
        };
        match self.store.search(&self.scopes(), query, FOUND).await {
            Ok(found) if found.is_empty() => ToolOutput::text("No memory matches."),
            Ok(found) => ToolOutput::text(found.iter().map(line).collect::<Vec<_>>().join("\n")),
            Err(error) => ToolOutput::error(error.message()),
        }
    }

    async fn save(&self, input: &Value) -> ToolOutput {
        let Some(content) = text(input, "content") else {
            return ToolOutput::error("`content` is required");
        };
        if content.chars().count() > MAX_CHARS {
            return ToolOutput::error(format!(
                "a memory is at most {MAX_CHARS} characters: save one fact at a time"
            ));
        }
        let category = match text(input, "category").unwrap_or("semantic") {
            "semantic" => Category::Semantic,
            "episodic" => Category::Episodic,
            "procedural" => Category::Procedural,
            "project" => Category::Project,
            other => {
                return ToolOutput::error(format!(
                    "`{other}` is not a category: use semantic, episodic, procedural or project"
                ));
            }
        };
        let scope = match text(input, "scope").unwrap_or("user") {
            "user" => self.user.clone(),
            "project" => match &self.project {
                Some(project) => project.clone(),
                None => return ToolOutput::error("this conversation is not in a project: use scope user"),
            },
            other => return ToolOutput::error(format!("`{other}` is not a scope: use user or project")),
        };
        let origin = if input.get("stated").and_then(Value::as_bool).unwrap_or(false) {
            Origin::Stated
        } else {
            Origin::Inferred
        };
        let mut new = NewMemory::new(
            scope.clone(),
            category,
            text(input, "kind").unwrap_or("fact"),
            content,
            origin,
        );
        new.key = text(input, "key").map(str::to_owned);
        new.session = Some(self.session.clone());
        let saved = match &new.key {
            Some(key) => match self.store.by_key(&scope, key).await {
                Ok(Some(old)) => self.store.supersede(old.id, new).await,
                Ok(None) => self.store.add(new).await,
                Err(error) => Err(error),
            },
            None => self.store.add(new).await,
        };
        match saved {
            Ok(memory) => ToolOutput::text(format!("Saved memory {}: {}", memory.id.0, memory.content)),
            Err(error) => ToolOutput::error(error.message()),
        }
    }

    async fn forget(&self, input: &Value) -> ToolOutput {
        let Some(id) = input.get("id").and_then(Value::as_u64) else {
            return ToolOutput::error("`id` is required (memory_search shows the ids)");
        };
        let id = MemoryId(id);
        for scope in self.scopes() {
            match self.store.retire(&scope, id).await {
                Ok(true) => return ToolOutput::text(format!("Forgot memory {}.", id.0)),
                Ok(false) => {}
                Err(error) => return ToolOutput::error(error.message()),
            }
        }
        ToolOutput::error(format!("there is no active memory {} for this person or project", id.0))
    }
}

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn line(memory: &Memory) -> String {
    let mut out = format!("[{}] ({}, {}", memory.id.0, memory.category.as_str(), memory.kind);
    if let Some(key) = &memory.key {
        let _ = write!(out, ", key {key}");
    }
    let _ = write!(out, ", {}) {}", memory.scope.kind(), memory.content);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use seshat_agent_memory::MemoryRecords;

    fn tools_for(project: bool) -> (Arc<dyn Memories>, Vec<Arc<dyn Tool>>) {
        let store: Arc<dyn Memories> = Arc::new(MemoryRecords::new());
        let project = project.then(|| Scope::Project("p1".into()));
        let tools = tools(&store, &Scope::User("ana".into()), project.as_ref(), "session-1");
        (store, tools)
    }

    async fn call(tools: &[Arc<dyn Tool>], name: &str, input: Value) -> (bool, String) {
        let tool = tools.iter().find(|t| t.spec().name == name).unwrap();
        let out = tool
            .call(
                input,
                &ToolContext::new(".", seshat_model_api::CancellationToken::new()),
            )
            .await;
        (out.is_error, format!("{:?}", out.content))
    }

    #[tokio::test]
    async fn a_memory_is_saved_found_replaced_by_its_key_and_forgotten() {
        let (store, tools) = tools_for(true);
        let (error, said) = call(
            &tools,
            "memory_save",
            json!({"content": "Answer in French.", "key": "answer_language", "kind": "preference", "stated": true}),
        )
        .await;
        assert!(!error, "{said}");
        let (_, found) = call(&tools, "memory_search", json!({"query": "French"})).await;
        assert!(found.contains("Answer in French."), "{found}");
        let (error, _) = call(
            &tools,
            "memory_save",
            json!({"content": "Answer in English.", "key": "Answer_Language"}),
        )
        .await;
        assert!(!error);
        let (_, found) = call(&tools, "memory_search", json!({"query": "Answer"})).await;
        assert!(
            found.contains("English") && !found.contains("French"),
            "the key replaced the old one: {found}"
        );
        let id = store.search(&[Scope::User("ana".into())], "English", 1).await.unwrap()[0]
            .id
            .0;
        assert!(!call(&tools, "memory_forget", json!({"id": id})).await.0);
        let (_, found) = call(&tools, "memory_search", json!({"query": "English"})).await;
        assert!(found.contains("No memory matches"), "{found}");
        assert!(
            call(&tools, "memory_forget", json!({"id": id})).await.0,
            "already forgotten"
        );
    }

    #[tokio::test]
    async fn the_scope_and_the_category_are_checked() {
        let (_store, alone) = tools_for(false);
        let (error, said) = call(&alone, "memory_save", json!({"content": "x", "scope": "project"})).await;
        assert!(error && said.contains("not in a project"), "{said}");
        let (error, said) = call(&alone, "memory_save", json!({"content": "x", "category": "mood"})).await;
        assert!(error && said.contains("not a category"), "{said}");
        let (error, _) = call(&alone, "memory_save", json!({"content": "x".repeat(1001)})).await;
        assert!(error);
        let (_store, with_project) = tools_for(true);
        assert!(
            !call(
                &with_project,
                "memory_save",
                json!({"content": "Use metric units.", "scope": "project"})
            )
            .await
            .0
        );
    }
}
