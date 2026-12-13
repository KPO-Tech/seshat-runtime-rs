//! Deferred tools in a real run: hidden from the request until a search finds them, then in the very next call.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentOutcome, Stop};
use seshat_agent_tools::{Deferred, Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry, ToolSearch};
use seshat_core_types::{Message, ToolResultContent, ToolSpec};
use seshat_model_api::{CancellationToken, ModelRequest, ScriptedModel, Turn};

/// A tool that counts its runs.
struct Counted {
    spec: ToolSpec,
    ran: Arc<AtomicUsize>,
}

impl Tool for Counted {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, _input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        self.ran.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(ToolOutput::text(format!("{} ran", self.spec.name))))
    }

    fn read_only(&self) -> bool {
        true
    }
}

struct World {
    agent: Agent,
    model: Arc<ScriptedModel>,
    deferred: Deferred,
    calendar_ran: Arc<AtomicUsize>,
}

fn world(turns: Vec<Turn>, restore: &[&str]) -> World {
    let calendar_ran = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    let make = |name: &str, description: &str, ran: &Arc<AtomicUsize>| -> Arc<dyn Tool> {
        Arc::new(Counted {
            spec: ToolSpec::new(
                name,
                description,
                json!({"type": "object", "properties": {"title": {"type": "string"}}}),
            ),
            ran: Arc::clone(ran),
        })
    };
    let other = Arc::new(AtomicUsize::new(0));
    tools.register(make("look", "Looks around.", &other)).unwrap();
    tools
        .register(make(
            "calendar_create_event",
            "Creates an event in the calendar.",
            &calendar_ran,
        ))
        .unwrap();
    tools
        .register(make("git_diff", "Shows the changes of the working tree.", &other))
        .unwrap();
    tools
        .register(make("send_email", "Sends an email message.", &other))
        .unwrap();
    let deferred = Deferred::from_registry(&tools, ["calendar_create_event", "git_diff", "send_email"]);
    deferred.restore(restore);
    tools.register_typed(ToolSearch::new(&deferred)).unwrap();
    let model = Arc::new(ScriptedModel::new(turns));
    let agent = Agent::builder()
        .shared_model(Arc::clone(&model) as _)
        .tools(tools)
        .permissions(Policy::default())
        .deferred(&deferred)
        .build()
        .unwrap();
    World {
        agent,
        model,
        deferred,
        calendar_ran,
    }
}

async fn run(agent: &Agent) -> AgentOutcome {
    agent
        .run(vec![Message::user("go")], CancellationToken::new())
        .await
        .unwrap()
}

fn names(request: &ModelRequest) -> Vec<String> {
    let mut names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names
}

fn results(outcome: &AgentOutcome) -> Vec<(String, bool)> {
    outcome
        .messages
        .iter()
        .flat_map(Message::tool_results)
        .map(|result| {
            let text = result
                .content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            (text, result.is_error)
        })
        .collect()
}

#[tokio::test]
async fn a_tool_is_found_in_the_middle_of_a_run_and_works_in_the_next_call() {
    let w = world(
        vec![
            Turn::tool_call("c1", "tool_search", json!({"query": "calendar event"})),
            Turn::tool_call("c2", "calendar_create_event", json!({"title": "Review"})),
            Turn::text("Done."),
        ],
        &[],
    );
    let outcome = run(&w.agent).await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(outcome.denials, 0);

    let requests = w.model.requests();
    assert_eq!(
        names(&requests[0]),
        ["look", "tool_search"],
        "only the loaded tools are listed, the search among them"
    );
    assert_eq!(
        names(&requests[1]),
        ["calendar_create_event", "look", "tool_search"],
        "the tool that was found is in the very next call of the same run; the others stay hidden"
    );
    assert_eq!(w.calendar_ran.load(Ordering::SeqCst), 1);
    let r = results(&outcome);
    assert!(
        r[0].0
            .contains("calendar_create_event - Creates an event in the calendar."),
        "{r:?}"
    );
    assert_eq!(r[1], ("calendar_create_event ran".to_owned(), false));
    assert_eq!(w.deferred.loaded(), ["calendar_create_event"]);
    assert_eq!(
        w.deferred.hidden_names(),
        ["git_diff", "send_email"],
        "what the prompt still lists"
    );
}

#[tokio::test]
async fn a_hidden_tool_called_by_guess_is_refused_with_a_pointer_to_the_search() {
    let w = world(
        vec![
            Turn::tool_call("c1", "git_diff", json!({})),
            Turn::text("I will search for it."),
        ],
        &[],
    );
    let outcome = run(&w.agent).await;
    assert_eq!(outcome.denials, 1);
    let r = results(&outcome);
    assert!(
        r[0].1
            && r[0]
                .0
                .contains("`git_diff` is not loaded yet: find it with tool_search first"),
        "{r:?}"
    );
}

#[tokio::test]
async fn what_was_found_before_is_loaded_again_when_a_session_is_resumed() {
    let w = world(
        vec![Turn::tool_call("c1", "git_diff", json!({})), Turn::text("ok")],
        &["git_diff"],
    );
    let outcome = run(&w.agent).await;
    assert_eq!(
        names(&w.model.requests()[0]),
        ["git_diff", "look", "tool_search"],
        "listed from the first call"
    );
    assert_eq!(results(&outcome), [("git_diff ran".to_owned(), false)]);
    assert_eq!(outcome.denials, 0);
}

#[tokio::test]
async fn an_agent_with_nothing_deferred_lists_everything_as_before() {
    let mut tools = ToolRegistry::new();
    let ran = Arc::new(AtomicUsize::new(0));
    tools
        .register(Arc::new(Counted {
            spec: ToolSpec::new("look", "Looks around.", json!({"type": "object"})),
            ran,
        }))
        .unwrap();
    let model = Arc::new(ScriptedModel::new([Turn::text("hi")]));
    let agent = Agent::builder()
        .shared_model(Arc::clone(&model) as _)
        .tools(tools)
        .build()
        .unwrap();
    run(&agent).await;
    assert_eq!(names(&model.requests()[0]), ["look"]);
}

#[tokio::test]
async fn a_copy_for_a_child_leaves_the_hidden_tools_out_and_has_no_deferral() {
    let w = world(vec![Turn::text("hi")], &[]);
    let child = w.agent.with_tools_kept(|_, _| true).unwrap();
    assert!(
        child.tools().get("calendar_create_event").is_none(),
        "hidden, so not handed down"
    );
    assert!(child.tools().get("git_diff").is_none() && child.tools().get("send_email").is_none());
    assert!(child.tools().get("look").is_some());

    w.deferred.load(["send_email"]);
    let later = w.agent.with_tools_kept(|_, _| true).unwrap();
    assert!(
        later.tools().get("send_email").is_some(),
        "a tool that was loaded goes down with the copy"
    );
    assert!(later.tools().get("git_diff").is_none());
}
