//! Sub-agent tools: a parent starts children in the foreground or the background, reads their results, cancels one,
//! and the limits hold. Models are scripted; time is paused, so waits and delays cost nothing.
// Test code, helpers included: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream;
use serde_json::{Value, json};
use seshat_agent_loop::permissions::Policy;
use seshat_agent_loop::{Agent, AgentOutcome, Limits, Stop};
use seshat_agent_team::{AgentType, ChildEvent, ChildObserver, RunningChildren, SubAgentLimits, SubAgents, ToolAccess};
use seshat_agent_tools::{Switch, Tool, ToolContext, ToolFuture, ToolOutput, ToolRegistry};
use seshat_core_types::{
    ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolResultContent, ToolSpec, Usage,
};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest, ScriptedModel, Turn};

/// A tool the template has: `look` reads, `change` writes.
struct Plain {
    spec: ToolSpec,
    read_only: bool,
    ran: Arc<Mutex<u32>>,
}

impl Tool for Plain {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, _input: Value, _ctx: &'a ToolContext) -> ToolFuture<'a> {
        *self.ran.lock().unwrap() += 1;
        Box::pin(std::future::ready(ToolOutput::text("ok")))
    }

    fn read_only(&self) -> bool {
        self.read_only
    }
}

fn plain(name: &str, read_only: bool, ran: &Arc<Mutex<u32>>) -> Arc<dyn Tool> {
    Arc::new(Plain {
        spec: ToolSpec::new(name, "A tool.", json!({"type": "object"})),
        read_only,
        ran: Arc::clone(ran),
    })
}

/// A model that answers the children: it picks a script by the task, the first message of the conversation.
#[derive(Default)]
struct ByTask {
    scripts: Mutex<HashMap<String, Arc<ScriptedModel>>>,
    requests: Mutex<Vec<ModelRequest>>,
}

impl ByTask {
    fn on(&self, task: &str, turns: impl IntoIterator<Item = Turn>) {
        self.scripts
            .lock()
            .unwrap()
            .insert(task.to_owned(), Arc::new(ScriptedModel::new(turns)));
    }

    fn seen(&self, task: &str) -> Vec<ModelRequest> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.messages.first().is_some_and(|m| m.text() == task))
            .cloned()
            .collect()
    }
}

impl Model for ByTask {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        self.requests.lock().unwrap().push(request.clone());
        let task = request.messages.first().map(Message::text).unwrap_or_default();
        let script = self.scripts.lock().unwrap().get(&task).cloned();
        match script {
            Some(model) => model.stream(request, cancel),
            None => Box::pin(stream::iter([Err(Error::new(
                ErrorKind::InvalidInput,
                format!("no script for `{task}`"),
            ))])),
        }
    }
}

/// A turn that calls several tools at once.
fn calls(list: &[(&str, Value)]) -> Turn {
    let content = list
        .iter()
        .enumerate()
        .map(|(index, (name, input))| ContentBlock::ToolUse {
            id: format!("c{index}").into(),
            name: (*name).to_owned(),
            input: input.clone(),
            provider_data: None,
        })
        .collect();
    Turn::new().event(Event::MessageFinished {
        message: Message::new(Role::Assistant, content),
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    })
}

fn call(name: &str, input: Value) -> Turn {
    calls(&[(name, input)])
}

/// A child's answer after `seconds` of work.
fn slow(text: &str, seconds: u64) -> Turn {
    Turn::new()
        .delay(Duration::from_secs(seconds))
        .event(Event::MessageFinished {
            message: Message::assistant(text),
            stop_reason: StopReason::EndTurn,
            usage: Usage::default(),
        })
}

struct World {
    children: Arc<ByTask>,
    /// How many times the template's tools ran.
    ran: Arc<Mutex<u32>>,
    parent: Agent,
}

/// A parent with the sub-agent tools, over a template with `look` (read-only) and `change`, whose children answer by task.
fn world(parent_turns: Vec<Turn>, configure: impl FnOnce(SubAgents) -> SubAgents, limits: Limits) -> World {
    world_under(parent_turns, configure, limits, Policy::auto())
}

/// The same, with the policy of the parent given.
fn world_under(
    parent_turns: Vec<Turn>,
    configure: impl FnOnce(SubAgents) -> SubAgents,
    limits: Limits,
    parent_policy: Policy,
) -> World {
    let ran = Arc::new(Mutex::new(0));
    let mut tools = ToolRegistry::new();
    tools.register(plain("look", true, &ran)).unwrap();
    tools.register(plain("change", false, &ran)).unwrap();
    let children = Arc::new(ByTask::default());
    let template = Agent::builder()
        .shared_model(Arc::clone(&children) as Arc<dyn Model>)
        .tools(tools.clone())
        .permissions(Policy::auto())
        .limits(limits)
        .build()
        .unwrap();
    let sub = configure(SubAgents::new(template)).into_tools();
    let parent = Agent::builder()
        .model(ScriptedModel::new(parent_turns))
        .tools(tools)
        .permissions(parent_policy)
        .limits(limits)
        .build()
        .unwrap()
        .with_tools(sub)
        .unwrap();
    World { children, ran, parent }
}

async fn run(parent: &Agent) -> AgentOutcome {
    parent
        .run(vec![Message::user("go")], CancellationToken::new())
        .await
        .unwrap()
}

/// What the tool results of the run say, in order, with whether each was an error.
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

fn tool_names(request: &ModelRequest) -> Vec<String> {
    let mut names: Vec<String> = request.tools.iter().map(|spec| spec.name.clone()).collect();
    names.sort();
    names
}

#[tokio::test(start_paused = true)]
async fn a_child_runs_with_the_instructions_and_the_read_only_tools_of_its_type() {
    let w = world(
        vec![
            call("agent", json!({"type": "explore", "task": "map the code"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children
        .on("map the code", [Turn::text("It is a workspace of 15 crates.")]);
    let outcome = run(&w.parent).await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(
        results(&outcome),
        [("It is a workspace of 15 crates.".to_owned(), false)]
    );
    let seen = &w.children.seen("map the code")[0];
    assert!(
        seen.system.as_deref().unwrap().contains("Explore sub-agent"),
        "the instructions of the type"
    );
    assert_eq!(
        tool_names(seen),
        ["look"],
        "read-only tools only: no `change`, no agent tools"
    );
}

#[tokio::test(start_paused = true)]
async fn a_general_purpose_child_gets_every_tool_but_the_agent_tools() {
    let w = world(
        vec![
            call("agent", json!({"type": "general-purpose", "task": "t"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("t", [Turn::text("ok")]);
    run(&w.parent).await;
    assert_eq!(tool_names(&w.children.seen("t")[0]), ["change", "look"]);
}

#[tokio::test(start_paused = true)]
async fn the_tools_argument_only_narrows_the_surface() {
    let w = world(
        vec![
            call(
                "agent",
                json!({"type": "general-purpose", "task": "t", "tools": ["look", "write_everything"]}),
            ),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("t", [Turn::text("ok")]);
    run(&w.parent).await;
    assert_eq!(
        tool_names(&w.children.seen("t")[0]),
        ["look"],
        "a name the template lacks gives nothing, and `change` was left out"
    );
    let w = world(
        vec![
            call(
                "agent",
                json!({"type": "general-purpose", "task": "t", "tools": ["l*"]}),
            ),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("t", [Turn::text("ok")]);
    run(&w.parent).await;
    assert_eq!(tool_names(&w.children.seen("t")[0]), ["look"], "a prefix ending in `*`");
}

#[tokio::test(start_paused = true)]
async fn a_parent_starts_two_children_reads_their_results_and_cancels_a_third() {
    let w = world(
        vec![
            call(
                "spawn_agent",
                json!({"task": "task a", "type": "explore", "name": "Orion", "role": "reader"}),
            ),
            call("spawn_agent", json!({"task": "task b"})),
            call("spawn_agent", json!({"task": "task c"})),
            calls(&[
                ("wait_agent", json!({"agent_id": "agent-1"})),
                ("wait_agent", json!({"agent_id": "agent-2"})),
            ]),
            call("list_agents", json!({})),
            call("close_agent", json!({"agent_id": "agent-3"})),
            call("wait_agent", json!({"agent_id": "agent-3"})),
            call("list_agents", json!({"status": "running"})),
            Turn::text("all read"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("task a", [slow("A found three files.", 5)]);
    w.children.on("task b", [slow("B changed one.", 10)]);
    w.children.on("task c", [slow("C never answers in time.", 3600)]);
    let outcome = run(&w.parent).await;
    assert_eq!(outcome.stop, Stop::Finished);
    let r = results(&outcome);
    assert!(
        r[0].0.contains("agent_id: agent-1") && r[0].0.contains("status: running") && !r[0].1,
        "{:?}",
        r[0]
    );
    assert!(r[1].0.contains("agent_id: agent-2"), "{:?}", r[1]);
    assert!(r[2].0.contains("agent_id: agent-3"), "{:?}", r[2]);
    assert!(
        r[3].0.contains("A found three files.") && !r[3].1,
        "the first child's result: {:?}",
        r[3]
    );
    assert!(
        r[4].0.contains("B changed one.") && !r[4].1,
        "the second child's result: {:?}",
        r[4]
    );
    assert!(
        r[5].0.contains("agent-1 | explore | finished")
            && r[5].0.contains("name: Orion")
            && r[5].0.contains("role: reader"),
        "{}",
        r[5].0
    );
    assert!(
        r[5].0.contains("agent-3 | general-purpose | running"),
        "the long one still runs: {}",
        r[5].0
    );
    assert!(
        r[6].0.contains("was running") && r[6].0.contains("cancelled"),
        "{:?}",
        r[6]
    );
    assert!(
        r[7].1 && r[7].0.contains("no agent `agent-3`"),
        "a closed agent is gone: {:?}",
        r[7]
    );
    assert_eq!(
        r[8].0, "no agents",
        "the long child was stopped, the others finished: {:?}",
        r[8]
    );
    assert_eq!(outcome.final_text(), "all read");
}

#[tokio::test(start_paused = true)]
async fn waiting_gives_up_after_the_timeout_and_the_agent_goes_on() {
    let w = world(
        vec![
            call("spawn_agent", json!({"task": "slow"})),
            call("wait_agent", json!({"agent_id": "agent-1", "timeout_seconds": 5})),
            call("wait_agent", json!({"agent_id": "agent-1", "timeout_seconds": 600})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("slow", [slow("finally", 60)]);
    let r = results(&run(&w.parent).await);
    assert!(
        r[1].0.contains("still running after 5 seconds") && !r[1].1,
        "{:?}",
        r[1]
    );
    assert!(r[2].0.contains("finally") && r[2].0.contains("finished"), "{:?}", r[2]);
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_fails_or_hits_its_limit_is_an_error_the_parent_can_read() {
    let w = world(
        vec![
            call("agent", json!({"type": "explore", "task": "fails"})),
            call("agent", json!({"type": "explore", "task": "loops", "maxTurns": 1})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children
        .on("fails", [Turn::new().error(ErrorKind::Provider, "the model is down")]);
    w.children.on("loops", [call("look", json!({})), Turn::text("never")]);
    let r = results(&run(&w.parent).await);
    assert!(
        r[0].1 && r[0].0.contains("failed") && r[0].0.contains("the model is down"),
        "{:?}",
        r[0]
    );
    assert!(
        r[1].1 && r[1].0.contains("stopped before it finished") && r[1].0.contains("MaxTurns"),
        "{:?}",
        r[1]
    );
}

#[tokio::test(start_paused = true)]
async fn the_number_of_agents_running_and_registered_is_limited() {
    let w = world(
        vec![
            call("spawn_agent", json!({"task": "one"})),
            call("spawn_agent", json!({"task": "two"})),
            call("close_agent", json!({"agent_id": "agent-1"})),
            call("spawn_agent", json!({"task": "two"})),
            Turn::text("done"),
        ],
        |s| s.with_limits(SubAgentLimits::default().with_max_running(1)),
        Limits::default(),
    );
    w.children.on("one", [slow("1", 100)]);
    w.children.on("two", [slow("2", 100)]);
    let r = results(&run(&w.parent).await);
    assert!(r[0].0.contains("agent-1"));
    assert!(
        r[1].1 && r[1].0.contains("1 agents are already running"),
        "the second does not start: {:?}",
        r[1]
    );
    assert!(
        r[3].0.contains("agent_id: agent-2"),
        "closing one makes room: {:?}",
        r[3]
    );

    let w = world(
        vec![
            call("spawn_agent", json!({"task": "one"})),
            call("spawn_agent", json!({"task": "two"})),
            Turn::text("done"),
        ],
        |s| s.with_limits(SubAgentLimits::default().with_max_registered(1)),
        Limits::default(),
    );
    w.children.on("one", [Turn::text("1")]);
    w.children.on("two", [Turn::text("2")]);
    let r = results(&run(&w.parent).await);
    assert!(
        r[1].1 && r[1].0.contains("1 agents are registered"),
        "a finished agent still counts until it is closed: {:?}",
        r[1]
    );
}

#[tokio::test(start_paused = true)]
async fn the_nesting_limit_of_the_chain_holds() {
    let w = world(
        vec![
            call("agent", json!({"type": "explore", "task": "t"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default().with_max_depth(0),
    );
    w.children.on("t", [Turn::text("never runs")]);
    let r = results(&run(&w.parent).await);
    assert!(r[0].1 && r[0].0.contains("nesting limit"), "{:?}", r[0]);
    assert!(w.children.seen("t").is_empty(), "the child never started");
}

#[tokio::test(start_paused = true)]
async fn a_message_continues_a_finished_agent_with_its_transcript_and_not_a_running_one() {
    let w = world(
        vec![
            call("spawn_agent", json!({"task": "draft"})),
            call(
                "send_agent_message",
                json!({"agent_id": "agent-1", "message": "too early"}),
            ),
            call("wait_agent", json!({"agent_id": "agent-1"})),
            call(
                "send_agent_message",
                json!({"agent_id": "agent-1", "message": "now shorten it"}),
            ),
            call("wait_agent", json!({"agent_id": "agent-1"})),
            call("send_agent_message", json!({"agent_id": "agent-9", "message": "hello"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children
        .on("draft", [slow("A long draft.", 10), Turn::text("A short draft.")]);
    let r = results(&run(&w.parent).await);
    assert!(r[1].1 && r[1].0.contains("still running"), "{:?}", r[1]);
    assert!(r[2].0.contains("A long draft."), "{:?}", r[2]);
    assert!(r[3].0.contains("carries on in the background"), "{:?}", r[3]);
    assert!(r[4].0.contains("A short draft."), "{:?}", r[4]);
    assert!(r[5].1 && r[5].0.contains("no agent `agent-9`"), "{:?}", r[5]);
    let second = &w.children.seen("draft")[1];
    let said: Vec<String> = second.messages.iter().map(Message::text).collect();
    assert_eq!(said[0], "draft");
    assert!(
        said.iter().any(|m| m == "A long draft."),
        "its earlier answer is in view: {said:?}"
    );
    assert_eq!(said.last().unwrap(), "now shorten it");
}

#[tokio::test(start_paused = true)]
async fn cancelling_the_run_stops_a_wait_and_the_children() {
    let w = world(
        vec![
            call("spawn_agent", json!({"task": "forever"})),
            call("wait_agent", json!({"agent_id": "agent-1"})),
            Turn::text("unreached"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("forever", [slow("never", 100_000)]);
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let parent = w.parent.clone();
        let cancel = cancel.clone();
        async move { parent.run(vec![Message::user("go")], cancel).await.unwrap() }
    });
    tokio::time::sleep(Duration::from_secs(30)).await;
    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the run ends")
        .unwrap();
    assert_eq!(outcome.stop, Stop::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn a_continued_agent_is_observed_under_the_call_that_started_it_as_the_same_child() {
    let seen: Arc<Mutex<Vec<(String, ChildEvent)>>> = Arc::default();
    let log = Arc::clone(&seen);
    let observer: ChildObserver = Arc::new(move |call, event| {
        log.lock().unwrap().push((call.as_str().to_owned(), event));
    });
    let w = world(
        vec![
            Turn::tool_call("s1", "spawn_agent", json!({"task": "draft"})),
            Turn::tool_call("w1", "wait_agent", json!({"agent_id": "agent-1"})),
            Turn::tool_call(
                "m1",
                "send_agent_message",
                json!({"agent_id": "agent-1", "message": "now shorten it"}),
            ),
            Turn::tool_call("w2", "wait_agent", json!({"agent_id": "agent-1"})),
            Turn::text("done"),
        ],
        |s| s.with_observer(observer),
        Limits::default(),
    );
    w.children
        .on("draft", [Turn::text("A long draft."), Turn::text("A short draft.")]);
    let outcome = run(&w.parent).await;
    assert_eq!(outcome.stop, Stop::Finished);

    let seen = seen.lock().unwrap();
    let starts: Vec<(&str, &ChildEvent)> = seen
        .iter()
        .filter(|(_, event)| matches!(event, ChildEvent::Started { .. }))
        .map(|(call, event)| (call.as_str(), event))
        .collect();
    assert_eq!(
        starts,
        [
            (
                "s1",
                &ChildEvent::Started {
                    agent_type: "general-purpose".into(),
                    task: "draft".into(),
                    agent_id: Some("agent-1".into()),
                    resumed: false,
                }
            ),
            (
                "s1",
                &ChildEvent::Started {
                    agent_type: "general-purpose".into(),
                    task: "now shorten it".into(),
                    agent_id: Some("agent-1".into()),
                    resumed: true,
                }
            ),
        ],
        "the continuation is the same child, under the call that started it"
    );
    assert!(
        seen.iter().all(|(call, _)| call == "s1"),
        "nothing under the message's own call: {seen:?}"
    );
    // Carried on, it tells its whole conversation again: the first exchange and the second.
    let transcripts: Vec<&Vec<Message>> = seen
        .iter()
        .filter_map(|(_, event)| match event {
            ChildEvent::Transcript(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(transcripts.len(), 2, "{seen:?}");
    let texts: Vec<String> = transcripts[1].iter().map(Message::text).collect();
    assert_eq!(texts, ["draft", "A long draft.", "now shorten it", "A short draft."]);
}

#[tokio::test(start_paused = true)]
async fn a_person_stops_a_child_from_outside_the_run_by_its_call_or_its_agent_id_and_the_parent_goes_on() {
    let running = RunningChildren::new();
    let w = world(
        vec![
            // c0 runs a child to its end; c1 starts one in the background, then the parent waits for it.
            call("agent", json!({"task": "forever"})),
            call("spawn_agent", json!({"task": "forever too"})),
            call("wait_agent", json!({"agent_id": "agent-1"})),
            Turn::text("carried on"),
        ],
        |s| s.with_running(running.clone()),
        Limits::default(),
    );
    w.children.on("forever", [slow("never", 100_000)]);
    w.children.on("forever too", [slow("never", 100_000)]);
    let run = tokio::spawn({
        let parent = w.parent.clone();
        async move {
            parent
                .run(vec![Message::user("go")], CancellationToken::new())
                .await
                .unwrap()
        }
    });
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(running.is_running("c0"), "{running:?}");
    assert!(!running.cancel("c9"), "nothing runs under that id");
    assert!(running.cancel("c0"));
    tokio::time::sleep(Duration::from_secs(30)).await;
    // The test's calls are numbered per message: the background child is under `c0` too, and under its agent id.
    assert!(running.is_running("agent-1") && running.is_running("c0"), "{running:?}");
    assert!(running.cancel("agent-1"));
    let outcome = tokio::time::timeout(Duration::from_secs(5), run)
        .await
        .expect("the run ends")
        .unwrap();
    assert_eq!(outcome.stop, Stop::Finished);
    let r = results(&outcome);
    assert!(r[0].1 && r[0].0.contains("cancelled"), "{r:?}");
    assert!(r[2].0.contains("cancelled"), "{r:?}");
    assert!(
        !running.is_running("agent-1") && !running.is_running("c0"),
        "{running:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_bad_call_is_an_error_result_and_never_starts_a_child() {
    let w = world(
        vec![
            call("agent", json!({"type": "wizard", "task": "t"})),
            call("agent", json!({"type": "explore"})),
            call("spawn_agent", json!({})),
            call("wait_agent", json!({})),
            call("wait_agent", json!({"agent_id": "agent-42"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    let r = results(&run(&w.parent).await);
    assert!(
        r[0].1 && r[0].0.contains("`wizard` is not an agent type") && r[0].0.contains("explore, general-purpose"),
        "{:?}",
        r[0]
    );
    assert!(r[1].1 && r[1].0.contains("`task` is required"), "{:?}", r[1]);
    assert!(r[2].1 && r[2].0.contains("`task` is required"), "{:?}", r[2]);
    assert!(r[3].1 && r[3].0.contains("`agent_id` is required"), "{:?}", r[3]);
    assert!(r[4].1 && r[4].0.contains("no agent `agent-42`"), "{:?}", r[4]);
    assert_eq!(*w.ran.lock().unwrap(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_host_adds_a_type_and_the_model_is_told() {
    let reviewer = AgentType::new(
        "reviewer",
        "Reviews a change for style.",
        "You review code for style.\n",
    )
    .with_tools(ToolAccess::ReadOnly);
    let w = world(
        vec![
            call("agent", json!({"type": "reviewer", "task": "t"})),
            Turn::text("done"),
        ],
        |s| s.with_type(reviewer),
        Limits::default(),
    );
    w.children.on("t", [Turn::text("looks fine")]);
    let outcome = run(&w.parent).await;
    assert_eq!(results(&outcome), [("looks fine".to_owned(), false)]);
    assert_eq!(
        w.children.seen("t")[0].system.as_deref(),
        Some("You review code for style.")
    );
    assert_eq!(tool_names(&w.children.seen("t")[0]), ["look"]);
}

#[tokio::test(start_paused = true)]
async fn the_tools_have_the_go_names_schemas_and_flags() {
    let reviewer = AgentType::new("reviewer", "Reviews a change for style.", "x");
    let w = world(vec![Turn::text("hi")], |s| s.with_type(reviewer), Limits::default());
    let tools = w.parent.tools();
    for name in [
        "agent",
        "spawn_agent",
        "wait_agent",
        "list_agents",
        "close_agent",
        "send_agent_message",
    ] {
        assert!(tools.get(name).is_some(), "{name}");
    }
    for name in [
        "agent",
        "spawn_agent",
        "wait_agent",
        "list_agents",
        "close_agent",
        "send_agent_message",
    ] {
        assert!(
            tools.is_read_only(name),
            "{name}: starting a child changes nothing by itself, its calls are checked in turn"
        );
    }
    assert!(tools.delegates("agent") && tools.delegates("spawn_agent") && tools.delegates("send_agent_message"));
    assert!(!tools.delegates("wait_agent"));
    let agent = tools.specs().iter().find(|s| s.name == "agent").unwrap();
    let schema = agent.input_schema.to_string();
    for field in [
        "maxTurns",
        "run_in_background",
        "\"tools\"",
        "reviewer",
        "general-purpose",
        "verify",
    ] {
        assert!(schema.contains(field), "{field}: {schema}");
    }
    assert!(
        agent.description.contains("## Additional agent types")
            && agent.description.contains("`reviewer`: Reviews a change for style.")
    );
    assert!(
        !agent.description.contains("fork") && !agent.description.contains("worktree"),
        "what is not offered is not described"
    );
}

#[tokio::test]
async fn outside_an_agent_run_a_sub_agent_tool_says_so() {
    let w = world(vec![Turn::text("hi")], |s| s, Limits::default());
    let ctx = ToolContext::new(".", CancellationToken::new());
    let output = w
        .parent
        .tools()
        .call("agent", json!({"type": "explore", "task": "t"}), &ctx)
        .await;
    assert!(
        output.is_error && output.text_content().contains("only inside an agent run"),
        "{}",
        output.text_content()
    );
}

#[tokio::test(start_paused = true)]
async fn a_child_of_a_run_in_plan_mode_is_read_only_too() {
    let switch = Switch::new();
    switch.set(true);
    let w = world_under(
        vec![
            call("agent", json!({"type": "general-purpose", "task": "t"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
        Policy::auto().read_only_while(&switch),
    );
    // The child tries to change something, then to read, then answers.
    w.children.on(
        "t",
        [
            call("change", json!({})),
            call("look", json!({})),
            Turn::text("reported"),
        ],
    );
    let outcome = run(&w.parent).await;
    assert_eq!(results(&outcome), [("reported".to_owned(), false)]);
    let seen = w.children.seen("t");
    let said = serde_json::to_string(&seen.last().unwrap().messages).unwrap();
    assert!(
        said.contains("plan mode"),
        "the child was told its change was refused: {said}"
    );
    assert_eq!(
        *w.ran.lock().unwrap(),
        1,
        "only the read ran: the parent's plan mode holds the whole chain"
    );
}

#[tokio::test(start_paused = true)]
async fn a_child_is_never_given_the_plan_tools() {
    let w = world(
        vec![
            call("agent", json!({"type": "general-purpose", "task": "t"})),
            Turn::text("done"),
        ],
        |s| s,
        Limits::default(),
    );
    w.children.on("t", [Turn::text("ok")]);
    run(&w.parent).await;
    let names = tool_names(&w.children.seen("t")[0]);
    assert!(names.iter().all(|n| !n.contains("plan")), "{names:?}");
}

#[tokio::test(start_paused = true)]
async fn a_child_is_never_given_the_search_for_deferred_tools() {
    let ran = Arc::new(Mutex::new(0));
    let mut tools = ToolRegistry::new();
    tools.register(plain("look", true, &ran)).unwrap();
    tools.register(plain("tool_search", true, &ran)).unwrap();
    let children = Arc::new(ByTask::default());
    let template = Agent::builder()
        .shared_model(Arc::clone(&children) as Arc<dyn Model>)
        .tools(tools.clone())
        .permissions(Policy::auto())
        .build()
        .unwrap();
    let parent = Agent::builder()
        .model(ScriptedModel::new([
            call("agent", json!({"type": "explore", "task": "t"})),
            Turn::text("done"),
        ]))
        .tools(tools)
        .permissions(Policy::auto())
        .build()
        .unwrap()
        .with_tools(SubAgents::new(template).into_tools())
        .unwrap();
    children.on("t", [Turn::text("ok")]);
    run(&parent).await;
    assert_eq!(
        tool_names(&children.seen("t")[0]),
        ["look"],
        "the search stays with the parent"
    );
}

#[tokio::test]
async fn an_observer_sees_what_a_child_does_under_the_parent_s_call() {
    let seen: Arc<Mutex<Vec<(String, ChildEvent)>>> = Arc::default();
    let log = Arc::clone(&seen);
    let observer: ChildObserver = Arc::new(move |call, event| {
        log.lock().unwrap().push((call.as_str().to_owned(), event));
    });
    let world = world(
        vec![
            call("agent", json!({"type": "general-purpose", "task": "dig"})),
            Turn::text("done"),
        ],
        |sub| sub.with_observer(observer),
        Limits::default(),
    );
    world.children.on(
        "dig",
        [Turn::tool_call("k1", "look", json!({})), Turn::text("found it")],
    );
    let outcome = run(&world.parent).await;
    assert_eq!(outcome.stop, Stop::Finished);
    assert_eq!(results(&outcome), [("found it".to_owned(), false)]);

    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().all(|(call, _)| call == "c0"),
        "every step names the parent's call: {seen:?}"
    );
    let events: Vec<&ChildEvent> = seen.iter().map(|(_, event)| event).collect();
    assert_eq!(
        events.first(),
        Some(&&ChildEvent::Started {
            agent_type: "general-purpose".into(),
            task: "dig".into(),
            agent_id: None,
            resumed: false,
        }),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ChildEvent::ToolCall { id, name, .. } if id.as_str() == "k1" && name == "look")),
        "{events:?}"
    );
    assert!(
        events.iter().any(
            |e| matches!(e, ChildEvent::ToolResult { id, text, is_error: false } if id.as_str() == "k1" && text == "ok")
        ),
        "{events:?}"
    );
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ChildEvent::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "found it");
    assert!(
        matches!(
            events.last(),
            Some(ChildEvent::Ended {
                turns: 2,
                error: None,
                ..
            })
        ),
        "the end comes last: {events:?}"
    );
    // Its whole conversation, just before the end: the task, the call, its result, the answer (14.15).
    let Some(ChildEvent::Transcript(transcript)) = events.get(events.len() - 2) else {
        panic!("the transcript comes just before the end: {events:?}");
    };
    assert_eq!(transcript.len(), 4, "{transcript:?}");
    assert_eq!(transcript[0], Message::user("dig"));
    assert_eq!(transcript[3].text(), "found it");
}

#[tokio::test(start_paused = true)]
async fn agents_started_in_the_background_are_observed_each_under_its_own_call_while_they_run_together() {
    let seen: Arc<Mutex<Vec<(String, ChildEvent, tokio::time::Instant)>>> = Arc::default();
    let log = Arc::clone(&seen);
    let observer: ChildObserver = Arc::new(move |call, event| {
        log.lock()
            .unwrap()
            .push((call.as_str().to_owned(), event, tokio::time::Instant::now()));
    });
    let started = tokio::time::Instant::now();
    let world = world(
        vec![
            // Two children in one message (calls c0 and c1), then the parent waits for both.
            calls(&[
                ("spawn_agent", json!({"task": "task a"})),
                ("spawn_agent", json!({"task": "task b"})),
            ]),
            calls(&[
                ("wait_agent", json!({"agent_id": "agent-1"})),
                ("wait_agent", json!({"agent_id": "agent-2"})),
            ]),
            Turn::text("both done"),
        ],
        |sub| sub.with_observer(observer),
        Limits::default(),
    );
    world.children.on("task a", [slow("a found", 30)]);
    world.children.on("task b", [slow("b found", 30)]);
    let outcome = run(&world.parent).await;
    assert_eq!(outcome.stop, Stop::Finished);
    let texts: Vec<String> = results(&outcome).into_iter().map(|(text, _)| text).collect();
    assert!(
        texts.iter().any(|t| t.contains("a found")) && texts.iter().any(|t| t.contains("b found")),
        "{texts:?}"
    );
    assert!(
        tokio::time::Instant::now().duration_since(started) < Duration::from_secs(50),
        "two 30-second children took less than 60 seconds: they ran together"
    );

    let seen = seen.lock().unwrap();
    for (call, task) in [("c0", "task a"), ("c1", "task b")] {
        let mine: Vec<&ChildEvent> = seen.iter().filter(|(c, ..)| c == call).map(|(_, e, _)| e).collect();
        assert!(
            matches!(mine.first(), Some(ChildEvent::Started { task: t, .. }) if t == task),
            "{call} starts with its own task: {mine:?}"
        );
        assert!(
            matches!(mine.last(), Some(ChildEvent::Ended { error: None, .. })),
            "{call} ends: {mine:?}"
        );
        assert!(
            matches!(mine.get(mine.len() - 2), Some(ChildEvent::Transcript(t)) if t.first() == Some(&Message::user(task))),
            "{call} tells its own conversation: {mine:?}"
        );
    }
    let ends: Vec<tokio::time::Instant> = seen
        .iter()
        .filter(|(_, e, _)| matches!(e, ChildEvent::Ended { .. }))
        .map(|(.., at)| *at)
        .collect();
    let starts: Vec<tokio::time::Instant> = seen
        .iter()
        .filter(|(_, e, _)| matches!(e, ChildEvent::Started { .. }))
        .map(|(.., at)| *at)
        .collect();
    assert!(
        starts.iter().all(|s| ends.iter().all(|e| s < e)),
        "both started before either ended: they overlapped"
    );
}

#[tokio::test(start_paused = true)]
async fn a_child_stopped_from_outside_ends_with_its_reason_not_as_done() {
    let seen: Arc<Mutex<Vec<(String, ChildEvent)>>> = Arc::default();
    let log = Arc::clone(&seen);
    let observer: ChildObserver = Arc::new(move |call, event| {
        log.lock().unwrap().push((call.as_str().to_owned(), event));
    });
    let running = RunningChildren::new();
    let w = world(
        vec![
            Turn::tool_call("s1", "spawn_agent", json!({"task": "forever"})),
            Turn::tool_call("w1", "wait_agent", json!({"agent_id": "agent-1"})),
            Turn::text("carried on"),
        ],
        |s| s.with_observer(observer).with_running(running.clone()),
        Limits::default(),
    );
    w.children.on("forever", [slow("never", 100_000)]);
    let run = tokio::spawn({
        let parent = w.parent.clone();
        async move {
            parent
                .run(vec![Message::user("go")], CancellationToken::new())
                .await
                .unwrap()
        }
    });
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(running.cancel("agent-1"));
    let outcome = tokio::time::timeout(Duration::from_secs(5), run)
        .await
        .expect("the run ends")
        .unwrap();
    assert_eq!(outcome.stop, Stop::Finished);
    let seen = seen.lock().unwrap();
    let end = seen
        .iter()
        .rev()
        .find_map(|(_, event)| match event {
            ChildEvent::Ended { error, .. } => Some(error.clone()),
            _ => None,
        })
        .expect("the child's end is told");
    assert_eq!(end.as_deref(), Some("cancelled"), "{seen:?}");
    assert!(
        seen.iter().any(
            |(_, event)| matches!(event, ChildEvent::Transcript(t) if t.first() == Some(&Message::user("forever")))
        ),
        "a stopped child still tells what it had: {seen:?}"
    );
}
