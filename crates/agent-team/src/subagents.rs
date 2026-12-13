//! Sub-agent tools: a parent agent starts child agents, in the foreground or the background, and reads their results.
//!
//! The tools are `agent` (run a child to its end), `spawn_agent` (start one in the background), `wait_agent`,
//! `list_agents`, `close_agent` and `send_agent_message`, with the names and fields of the Go runtime, since the prompt
//! and the frontend are keyed by them. They share one registry of the children that are running or finished.
//!
//! A child is a clone of the **template** agent (the model, folder, permissions, approver and price every child shares)
//! with the instructions of its type, its own limits and a narrower tool surface, and it runs under the parent's
//! [`Authority`]: it never gets a tool, a permission, a folder, time or tokens its parents lack, its approvals go to the
//! top run's approver, and its tokens count in the chain's budget. The template must be built **without** these tools;
//! the host gives them to the parent only (a child cannot start children).

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use serde_json::{Value, json};
use seshat_agent_loop::authority::Authority;
use seshat_agent_loop::{Agent, AgentEvent, AgentOutcome, AgentStream, Stop};
use seshat_agent_tools::{CancellationToken, Tool, ToolContext, ToolFuture, ToolOutput};
use seshat_core_types::{Cost, Error, ErrorKind, Event, Message, ToolResultContent, ToolSpec, ToolUseId, Usage};
use tokio::sync::watch;
use tokio::time::Instant as TokioInstant;

/// The tools no child gets: the person is asked by the parent (a question in the middle of parallel runs cannot be told
/// from another), a child neither plans nor leaves a mode, it has no search for deferred tools, and it starts no children.
const WITHHELD: &[&str] = &[
    "ask_user_question",
    "enter_plan_mode",
    "submit_plan",
    "exit_plan_mode",
    "tool_search",
    "agent",
    "spawn_agent",
    "wait_agent",
    "list_agents",
    "close_agent",
    "send_agent_message",
];

/// The longest a name or a role given to an agent is kept.
const LABEL_CHARS: usize = 60;
/// The longest a task is shown in a list.
const TASK_CHARS: usize = 80;
/// The default wait, and the longest one, of `wait_agent`, in seconds.
const DEFAULT_WAIT: u64 = 300;
const MAX_WAIT: u64 = 600;

/// Which tools of the template a type of agent gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolAccess {
    /// All of them (the sub-agent tools and `ask_user_question` stay with the parent).
    All,
    /// Only the read-only ones.
    ReadOnly,
}

/// A type of agent the parent may name: what it is for, its instructions, its tools and its default turns.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct AgentType {
    /// The name the model gives in `type`.
    pub name: String,
    /// When to pick it, written for the model.
    pub when_to_use: String,
    /// The instructions the child agent runs with.
    pub instructions: String,
    /// Which tools it gets.
    pub tools: ToolAccess,
    /// The most turns it takes when the call does not say.
    pub max_turns: u32,
}

impl AgentType {
    /// A type with all the tools and 20 turns.
    #[must_use]
    pub fn new(name: impl Into<String>, when_to_use: impl Into<String>, instructions: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            when_to_use: when_to_use.into(),
            instructions: instructions.into(),
            tools: ToolAccess::All,
            max_turns: 20,
        }
    }

    /// The same type with a tool access.
    #[must_use]
    pub fn with_tools(mut self, tools: ToolAccess) -> Self {
        self.tools = tools;
        self
    }

    /// The same type with default turns.
    #[must_use]
    pub fn with_max_turns(mut self, turns: u32) -> Self {
        self.max_turns = turns;
        self
    }
}

/// The built-in types: `general-purpose`, `explore`, `browse`, `plan` and `verify`.
fn built_in() -> Vec<AgentType> {
    vec![
        AgentType::new(
            "general-purpose",
            "Complex execution, coding, fixes and multi-step work.",
            include_str!("../prompts/type_general.md"),
        ),
        AgentType::new(
            "explore",
            "Read-only investigation of the project: architecture, patterns, how something works.",
            include_str!("../prompts/type_explore.md"),
        )
        .with_tools(ToolAccess::ReadOnly)
        .with_max_turns(12),
        AgentType::new(
            "browse",
            "Read-only research on external sources: documentation, release notes, the web.",
            include_str!("../prompts/type_browse.md"),
        )
        .with_tools(ToolAccess::ReadOnly)
        .with_max_turns(35),
        AgentType::new(
            "plan",
            "A detailed implementation plan as the deliverable.",
            include_str!("../prompts/type_plan.md"),
        )
        .with_tools(ToolAccess::ReadOnly),
        AgentType::new(
            "verify",
            "A read-only audit of work done, with a fresh pair of eyes.",
            include_str!("../prompts/type_verify.md"),
        )
        .with_tools(ToolAccess::ReadOnly),
    ]
}

/// How many agents may exist at once, and how many turns one may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubAgentLimits {
    /// The most agents running in the background at once.
    pub max_running: usize,
    /// The most agents registered at once, finished ones included (`close_agent` frees one).
    pub max_registered: usize,
    /// The most turns a call may ask for.
    pub max_turns: u32,
}

impl Default for SubAgentLimits {
    fn default() -> Self {
        Self {
            max_running: 6,
            max_registered: 32,
            max_turns: 200,
        }
    }
}

impl SubAgentLimits {
    /// The same limits with another number of agents running at once.
    #[must_use]
    pub fn with_max_running(mut self, running: usize) -> Self {
        self.max_running = running;
        self
    }

    /// The same limits with another number of registered agents.
    #[must_use]
    pub fn with_max_registered(mut self, registered: usize) -> Self {
        self.max_registered = registered;
        self
    }
}

/// How an agent stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Running,
    Finished,
    Failed,
    Cancelled,
    /// A limit stopped it (turns, tokens, time) or the model refused or was cut.
    Stopped,
}

impl Status {
    fn word(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Stopped => "stopped",
        }
    }
}

/// What a run left.
struct Report {
    text: String,
    turns: u32,
    /// Why it did not finish, when it did not.
    detail: Option<String>,
    /// What it spent, until it is added to the parent's cost.
    cost: Option<Cost>,
}

struct Entry {
    kind: String,
    name: Option<String>,
    role: Option<String>,
    task: String,
    agent: Agent,
    started: Instant,
    ended: Option<Instant>,
    status: Status,
    cancel: CancellationToken,
    changed: watch::Sender<Status>,
    transcript: Vec<Message>,
    report: Option<Report>,
    /// The call it was first observed under: a continuation is observed under it too, as the same child.
    under: Option<ToolUseId>,
}

#[derive(Default)]
struct State {
    next: u64,
    agents: BTreeMap<String, Entry>,
}

struct Shared {
    template: Agent,
    types: BTreeMap<String, AgentType>,
    limits: SubAgentLimits,
    state: Mutex<State>,
    observer: Option<ChildObserver>,
    running: RunningChildren,
}

/// What a child started by the `agent` tool does, as it happens: for a host that shows the child's work under the
/// parent's call while it runs, instead of only its result at the end.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ChildEvent {
    /// The child started, or carries on after a message (`resumed`).
    Started {
        /// Its type (`explore`, `general-purpose`...).
        agent_type: String,
        /// The task it was given, or the message it carries on with.
        task: String,
        /// Its id in the registry (`agent-3`), for a child in the background; none for one the `agent` tool runs to
        /// its end.
        agent_id: Option<String>,
        /// Whether it carries on after a message (`send_agent_message`), under the call it was first observed
        /// under: the same child, not a new one.
        resumed: bool,
    },
    /// Text it writes.
    Text(String),
    /// Reasoning it shows.
    Thinking(String),
    /// A tool call it makes, its arguments complete.
    ToolCall {
        /// The id of the child's call.
        id: ToolUseId,
        /// The tool.
        name: String,
        /// Its arguments.
        input: Value,
    },
    /// What one of its calls returned.
    ToolResult {
        /// The id of the child's call.
        id: ToolUseId,
        /// The text it returned.
        text: String,
        /// Whether it failed.
        is_error: bool,
    },
    /// Its whole conversation, told once when it ends (finished, failed or stopped), just before [`Ended`](Self::Ended):
    /// its task, what it wrote, its tool calls and their results; a child carrying on after a message tells its whole
    /// conversation again. For a host that keeps a child's work after the run (14.15).
    Transcript(Vec<Message>),
    /// It ended, finished or not.
    Ended {
        /// The model calls it made.
        turns: u32,
        /// The tokens it used.
        usage: Usage,
        /// Why it stopped early, when it did.
        error: Option<String>,
    },
}

/// Receives the [`ChildEvent`]s of a child, with the id of the parent's call that started it (the `agent` call).
pub type ChildObserver = Arc<dyn Fn(&ToolUseId, ChildEvent) + Send + Sync>;

/// The children that are running, each under the ids it can be stopped by: the id of the parent's call that started it
/// (the one a host shows the child under), and for a child in the background its agent id too. A host keeps one for a
/// conversation and gives it to the sub-agent tools of each of its turns, so that a person can stop a child from
/// outside the run. Cloning shares it.
#[derive(Clone, Default)]
pub struct RunningChildren {
    tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl std::fmt::Debug for RunningChildren {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunningChildren")
            .field("running", &lock(&self.tokens).len())
            .finish()
    }
}

impl RunningChildren {
    /// None running yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops the child running under `id`; whether one was.
    pub fn cancel(&self, id: &str) -> bool {
        let token = lock(&self.tokens).remove(id);
        token.inspect(CancellationToken::cancel).is_some()
    }

    /// Whether a child is running under `id`.
    #[must_use]
    pub fn is_running(&self, id: &str) -> bool {
        lock(&self.tokens).contains_key(id)
    }

    /// Records `token` under `ids` until the guard is dropped.
    fn enter(&self, ids: Vec<String>, token: &CancellationToken) -> Running {
        let mut tokens = lock(&self.tokens);
        for id in &ids {
            tokens.insert(id.clone(), token.clone());
        }
        Running {
            children: self.clone(),
            ids,
            token: token.clone(),
        }
    }

    /// Records a child in the background under its agent id and the call that started or continued it.
    fn enter_background(&self, id: &str, ctx: &ToolContext, token: &CancellationToken) -> Running {
        let mut ids = vec![id.to_owned()];
        ids.extend(ctx.call_id().map(|call| call.as_str().to_owned()));
        self.enter(ids, token)
    }
}

/// A child recorded in [`RunningChildren`] for as long as it lives.
struct Running {
    children: RunningChildren,
    ids: Vec<String>,
    /// What stops the child.
    token: CancellationToken,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut tokens = lock(&self.children.tokens);
        for id in &self.ids {
            tokens.remove(id);
        }
    }
}

/// The child's step a host is told of, if it is one.
fn child_event(step: Event) -> Option<ChildEvent> {
    match step {
        Event::TextDelta { text } => Some(ChildEvent::Text(text)),
        Event::ThinkingDelta { thinking } => Some(ChildEvent::Thinking(thinking)),
        Event::ToolCallReady { id, name, input } => Some(ChildEvent::ToolCall { id, name, input }),
        Event::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => {
            let text = content
                .iter()
                .filter_map(|part| match part {
                    ToolResultContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            Some(ChildEvent::ToolResult {
                id: tool_use_id,
                text,
                is_error,
            })
        }
        _ => None,
    }
}

/// Runs a child's stream to its end like [`Agent::run_under`], telling `observer` of each step under `call`, then of
/// its whole conversation (`history` and what it added) and of the end.
async fn watched(
    mut stream: AgentStream,
    observer: &ChildObserver,
    call: &ToolUseId,
    history: &[Message],
) -> seshat_core_types::Result<AgentOutcome> {
    let mut result = Err(Error::new(ErrorKind::Provider, "the run ended without an outcome"));
    while let Some(event) = stream.next().await {
        match event {
            Ok(AgentEvent::Step(step)) => {
                if let Some(event) = child_event(step) {
                    observer(call, event);
                }
            }
            Ok(AgentEvent::Done(outcome)) => {
                result = Ok(outcome);
                break;
            }
            Ok(_) => {}
            Err(error) => {
                result = Err(error);
                break;
            }
        }
    }
    let transcript: Vec<Message> = match &result {
        Ok(outcome) => history.iter().chain(outcome.messages.iter()).cloned().collect(),
        Err(_) => history.to_vec(),
    };
    observer(call, ChildEvent::Transcript(transcript));
    let ended = match &result {
        Ok(outcome) => ChildEvent::Ended {
            turns: outcome.turns,
            usage: outcome.usage,
            // A child that did not finish says why, even when the run itself raised no error (a cancel, a limit):
            // a host must not show it as done.
            error: outcome.error.clone().or_else(|| unfinished(outcome.stop)),
        },
        Err(error) => ChildEvent::Ended {
            turns: 0,
            usage: Usage::default(),
            error: Some(error.message().to_owned()),
        },
    };
    observer(call, ended);
    result
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every update is a few field writes, so a poisoned lock holds consistent data.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The sub-agent tools of one parent: build with [`SubAgents::new`], then [`SubAgents::into_tools`].
pub struct SubAgents {
    template: Agent,
    types: Vec<AgentType>,
    limits: SubAgentLimits,
    observer: Option<ChildObserver>,
    running: RunningChildren,
}

impl SubAgents {
    /// Sub-agents that are clones of `template`, with the built-in types.
    #[must_use]
    pub fn new(template: Agent) -> Self {
        Self {
            template,
            types: built_in(),
            limits: SubAgentLimits::default(),
            observer: None,
            running: RunningChildren::new(),
        }
    }

    /// Adds a type of agent (or replaces a built-in one of the same name).
    #[must_use]
    pub fn with_type(mut self, agent_type: AgentType) -> Self {
        self.types.retain(|existing| existing.name != agent_type.name);
        self.types.push(agent_type);
        self
    }

    /// Sets the limits.
    #[must_use]
    pub fn with_limits(mut self, limits: SubAgentLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Tells `observer` what each child of the `agent` tool does while it runs (needs the call id the agent loop
    /// sets, [`seshat_agent_tools::CallId`]). A child in the background (`spawn_agent`) is not under yet.
    #[must_use]
    pub fn with_observer(mut self, observer: ChildObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Records each running child in `running`, where it can be stopped from outside the run.
    #[must_use]
    pub fn with_running(mut self, running: RunningChildren) -> Self {
        self.running = running;
        self
    }

    /// The six tools, sharing one registry of agents. Give them to the parent with [`Agent::with_tools`], on an agent
    /// other than the template.
    #[must_use]
    pub fn into_tools(self) -> Vec<Arc<dyn Tool>> {
        let names: Vec<String> = self.types.iter().map(|t| t.name.clone()).collect();
        let extra = extra_types(&self.types);
        let running_note = running_note(self.limits.max_running);
        let shared = Arc::new(Shared {
            template: self.template,
            types: self.types.into_iter().map(|t| (t.name.clone(), t)).collect(),
            limits: self.limits,
            state: Mutex::new(State::default()),
            observer: self.observer,
            running: self.running,
        });
        let make = |which: Which, description: String, schema: Value| -> Arc<dyn Tool> {
            Arc::new(SubAgentTool {
                spec: ToolSpec::new(which.name(), description, schema),
                which,
                shared: Arc::clone(&shared),
            })
        };
        let type_schema = json!({"type": "string", "enum": names});
        vec![
            make(
                Which::Agent,
                format!(
                    "{}{extra}{running_note}",
                    include_str!("../prompts/tool_agent.md").trim()
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "type": {"description": "The agent type to run.", "type": "string", "enum": names},
                        "task": {"type": "string", "description": "The self-contained task: the goal, the paths involved, the constraints, and what to return."},
                        "maxTurns": {"type": "integer", "minimum": 1, "maximum": 200, "description": "The most turns the agent may take."},
                        "run_in_background": {"type": "boolean", "default": false, "description": "Start the agent and return an agent_id at once; read the result with wait_agent."},
                        "tools": {"type": "array", "items": {"type": "string"}, "description": "An allow-list that can only narrow the agent's tools: names, or a prefix ending in `*`."}
                    },
                    "required": ["type", "task"]
                }),
            ),
            make(
                Which::Spawn,
                format!(
                    "{}{extra}{running_note}",
                    include_str!("../prompts/tool_spawn_agent.md").trim()
                ),
                json!({
                    "type": "object",
                    "properties": {
                        "task": {"type": "string", "description": "The task for the new agent. Specific and self-contained."},
                        "type": type_schema,
                        "role": {"type": "string", "description": "A role for the agent, informational only."},
                        "name": {"type": "string", "description": "A name for the agent, informational only."},
                        "maxTurns": {"type": "integer", "minimum": 1, "maximum": 200, "description": "The most turns the agent may take."}
                    },
                    "required": ["task"]
                }),
            ),
            make(
                Which::Wait,
                include_str!("../prompts/tool_wait_agent.md").trim().to_owned(),
                json!({
                    "type": "object",
                    "properties": {
                        "agent_id": {"type": "string", "description": "The agent_id returned by spawn_agent."},
                        "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 600, "description": "The longest to wait; default 300."}
                    },
                    "required": ["agent_id"]
                }),
            ),
            make(
                Which::List,
                include_str!("../prompts/tool_list_agents.md").trim().to_owned(),
                json!({
                    "type": "object",
                    "properties": {
                        "status": {"type": "string", "enum": ["running", "finished", "failed", "cancelled", "stopped"], "description": "Only the agents in this status."}
                    }
                }),
            ),
            make(
                Which::Close,
                include_str!("../prompts/tool_close_agent.md").trim().to_owned(),
                json!({
                    "type": "object",
                    "properties": {"agent_id": {"type": "string", "description": "The agent_id returned by spawn_agent."}},
                    "required": ["agent_id"]
                }),
            ),
            make(
                Which::Send,
                include_str!("../prompts/tool_send_agent_message.md").trim().to_owned(),
                json!({
                    "type": "object",
                    "properties": {
                        "agent_id": {"type": "string", "description": "The agent_id returned by spawn_agent."},
                        "message": {"type": "string", "description": "The message the agent continues from."}
                    },
                    "required": ["agent_id", "message"]
                }),
            ),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Agent,
    Spawn,
    Wait,
    List,
    Close,
    Send,
}

impl Which {
    fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Spawn => "spawn_agent",
            Self::Wait => "wait_agent",
            Self::List => "list_agents",
            Self::Close => "close_agent",
            Self::Send => "send_agent_message",
        }
    }
}

struct SubAgentTool {
    spec: ToolSpec,
    which: Which,
    shared: Arc<Shared>,
}

impl Tool for SubAgentTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn call<'a>(&'a self, input: Value, ctx: &'a ToolContext) -> ToolFuture<'a> {
        Box::pin(async move {
            match self.which {
                Which::Agent => self.shared.agent(&input, ctx).await,
                Which::Spawn => self.shared.spawn_tool(&input, ctx),
                Which::Wait => self.shared.wait(&input, ctx).await,
                Which::List => self.shared.list(&input),
                Which::Close => self.shared.close(&input),
                Which::Send => self.shared.send(&input, ctx),
            }
        })
    }

    /// Starting an agent changes nothing by itself: every call the child makes is checked against the whole chain of
    /// policies, so the parent's mode holds it (a child of a run in plan mode is read-only too). Asking approval for the
    /// start would only ask twice, and plan mode could not delegate a read-only investigation.
    fn read_only(&self) -> bool {
        true
    }

    /// Whoever starts an agent only hands it the caller's authority: every call the child makes is checked in turn.
    fn delegates(&self) -> bool {
        matches!(self.which, Which::Agent | Which::Spawn | Which::Send)
    }
}

impl Shared {
    // ---- the tools ----

    /// `agent`: runs a child to its end and returns its answer, or starts it in the background.
    async fn agent(self: &Arc<Self>, input: &Value, ctx: &ToolContext) -> ToolOutput {
        let kind = match self.kind_of(input, &["type", "agent_type"]) {
            Ok(kind) => kind,
            Err(error) => return error,
        };
        let Some(task) = text_of(input, &["task", "prompt"]) else {
            return ToolOutput::error("`task` is required: the self-contained task for the agent");
        };
        let allow = allow_list(input);
        let turns = input.get("maxTurns").and_then(Value::as_u64);
        if input.get("run_in_background").and_then(Value::as_bool).unwrap_or(false) {
            return self.start_new(&kind, task, None, None, turns, allow.as_deref(), ctx);
        }
        let Some(authority) = Authority::of(ctx) else {
            return no_authority();
        };
        let child = match self.child(&kind, allow.as_deref(), turns) {
            Ok(child) => child,
            Err(error) => return ToolOutput::error(error),
        };
        let cancel = ctx.cancel.child_token();
        let _running = ctx
            .call_id()
            .map(|call| self.running.enter(vec![call.as_str().to_owned()], &cancel));
        let outcome = match (&self.observer, ctx.call_id()) {
            (Some(observer), Some(call)) => {
                observer(
                    call,
                    ChildEvent::Started {
                        agent_type: kind.name.clone(),
                        task: task.clone(),
                        agent_id: None,
                        resumed: false,
                    },
                );
                let history = vec![Message::user(task.clone())];
                let stream = child.stream_under(authority, history.clone(), cancel);
                watched(stream, observer, call, &history).await
            }
            _ => child.run_under(authority, vec![Message::user(task)], cancel).await,
        };
        let (status, mut report) = settle(outcome);
        let cost = report.cost.take();
        let output = match status {
            Status::Finished => ToolOutput::text(report.text),
            _ => ToolOutput::error(stopped_text(status, &report)),
        };
        // What the child spent counts in the parent's cost, finished or not.
        match cost {
            Some(cost) => output.with_cost(cost),
            None => output,
        }
    }

    /// `spawn_agent`.
    fn spawn_tool(self: &Arc<Self>, input: &Value, ctx: &ToolContext) -> ToolOutput {
        let kind = match self.kind_of(input, &["type", "agent_type"]) {
            Ok(kind) => kind,
            Err(error) => return error,
        };
        let Some(task) = text_of(input, &["task", "prompt"]) else {
            return ToolOutput::error("`task` is required: the task for the new agent");
        };
        let name = text_of(input, &["name"]).map(|n| truncate(&n, LABEL_CHARS));
        let role = text_of(input, &["role"]).map(|r| truncate(&r, LABEL_CHARS));
        let turns = input.get("maxTurns").and_then(Value::as_u64);
        self.start_new(&kind, task, name, role, turns, None, ctx)
    }

    /// `wait_agent`.
    async fn wait(&self, input: &Value, ctx: &ToolContext) -> ToolOutput {
        let Some(id) = text_of(input, &["agent_id"]) else {
            return ToolOutput::error("`agent_id` is required");
        };
        let seconds = input
            .get("timeout_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_WAIT)
            .clamp(1, MAX_WAIT);
        let deadline = TokioInstant::now() + Duration::from_secs(seconds);
        let mut updates = {
            let state = lock(&self.state);
            match state.agents.get(&id) {
                Some(entry) => entry.changed.subscribe(),
                None => return unknown(&id),
            }
        };
        while *updates.borrow() == Status::Running {
            tokio::select! {
                result = updates.changed() => {
                    if result.is_err() {
                        break;
                    }
                }
                () = tokio::time::sleep_until(deadline) => {
                    return ToolOutput::text(format!(
                        "agent {id} is still running after {seconds} seconds: wait again, or close it"
                    ));
                }
                () = ctx.cancel.cancelled() => {
                    return ToolOutput::error("the run was cancelled while waiting for the agent");
                }
            }
        }
        let mut state = lock(&self.state);
        let Some(entry) = state.agents.get_mut(&id) else {
            return unknown(&id);
        };
        let seconds = entry
            .ended
            .unwrap_or_else(Instant::now)
            .duration_since(entry.started)
            .as_secs();
        let Some(report) = entry.report.as_mut() else {
            return ToolOutput::error(format!("agent {id} has no result"));
        };
        let cost = report.cost.take();
        let output = if entry.status == Status::Finished {
            ToolOutput::text(format!(
                "agent {id} ({}) finished after {} turns in {seconds}s:\n\n{}",
                entry.kind, report.turns, report.text
            ))
        } else {
            ToolOutput::error(format!(
                "agent {id} ({}): {}",
                entry.kind,
                stopped_text(entry.status, report)
            ))
        };
        match cost {
            Some(cost) => output.with_cost(cost),
            None => output,
        }
    }

    /// `list_agents`.
    fn list(&self, input: &Value) -> ToolOutput {
        let wanted = input.get("status").and_then(Value::as_str);
        let state = lock(&self.state);
        let mut lines = Vec::new();
        for (id, entry) in &state.agents {
            if wanted.is_some_and(|status| status != entry.status.word()) {
                continue;
            }
            let secs = entry
                .ended
                .unwrap_or_else(Instant::now)
                .duration_since(entry.started)
                .as_secs();
            let mut line = format!("{id} | {} | {} | {secs}s", entry.kind, entry.status.word());
            if let Some(name) = &entry.name {
                let _ = write!(line, " | name: {name}");
            }
            if let Some(role) = &entry.role {
                let _ = write!(line, " | role: {role}");
            }
            let _ = write!(line, " | {}", truncate(&entry.task, TASK_CHARS));
            lines.push(line);
        }
        if lines.is_empty() {
            ToolOutput::text("no agents")
        } else {
            ToolOutput::text(format!("agent_id | type | status | time | task\n{}", lines.join("\n")))
        }
    }

    /// `close_agent`.
    fn close(&self, input: &Value) -> ToolOutput {
        let Some(id) = text_of(input, &["agent_id"]) else {
            return ToolOutput::error("`agent_id` is required");
        };
        let removed = lock(&self.state).agents.remove(&id);
        let Some(mut entry) = removed else {
            return unknown(&id);
        };
        if entry.status == Status::Running {
            entry.cancel.cancel();
            return ToolOutput::text(format!("agent {id} was running: it is cancelled and removed"));
        }
        let mut text = format!("agent {id} is closed ({}).", entry.status.word());
        if let Some(report) = entry.report.as_mut()
            && !report.text.trim().is_empty()
        {
            let _ = write!(text, "\n\nIts last answer:\n\n{}", report.text);
        }
        let output = ToolOutput::text(text);
        match entry.report.and_then(|report| report.cost) {
            Some(cost) => output.with_cost(cost),
            None => output,
        }
    }

    /// `send_agent_message`: a continuation of a child that has finished, in the background.
    fn send(self: &Arc<Self>, input: &Value, ctx: &ToolContext) -> ToolOutput {
        let Some(id) = text_of(input, &["agent_id"]) else {
            return ToolOutput::error("`agent_id` is required");
        };
        let Some(message) = text_of(input, &["message"]) else {
            return ToolOutput::error("`message` is required");
        };
        let Some(authority) = Authority::of(ctx) else {
            return no_authority();
        };
        let (agent, history, cancel, kind, first_call) = {
            let mut state = lock(&self.state);
            let running = state.agents.values().filter(|e| e.status == Status::Running).count();
            let Some(entry) = state.agents.get_mut(&id) else {
                return unknown(&id);
            };
            if entry.status == Status::Running {
                return ToolOutput::error(format!(
                    "agent {id} is still running: wait for it with wait_agent, or close it, before sending it a message"
                ));
            }
            if running >= self.limits.max_running {
                return ToolOutput::error(too_many_running(self.limits.max_running));
            }
            let mut history = entry.transcript.clone();
            history.push(Message::user(message.clone()));
            entry.status = Status::Running;
            entry.report = None;
            entry.ended = None;
            entry.started = Instant::now();
            entry.cancel = ctx.cancel.child_token();
            entry.changed.send_replace(Status::Running);
            (
                entry.agent.clone(),
                history,
                entry.cancel.clone(),
                entry.kind.clone(),
                entry.under.clone(),
            )
        };
        // Observed under the call that first started it: the same child carrying on, not a new one.
        let call = first_call.or_else(|| ctx.call_id().cloned());
        let under = self.announce(call, &kind, &message, Some(&id), true);
        if let Some(entry) = lock(&self.state).agents.get_mut(&id) {
            entry.under.clone_from(&under);
        }
        let running = self.running.enter_background(&id, ctx, &cancel);
        self.run_in_background(id.clone(), agent, authority.clone(), history, running, under);
        ToolOutput::text(format!(
            "agent {id} carries on in the background (status: running); read the result with wait_agent"
        ))
    }

    // ---- starting and finishing ----

    /// Registers a new child and starts it in the background.
    #[allow(clippy::too_many_arguments)] // The fields of a call, passed on as they are.
    fn start_new(
        self: &Arc<Self>,
        kind: &AgentType,
        task: String,
        name: Option<String>,
        role: Option<String>,
        turns: Option<u64>,
        allow: Option<&[String]>,
        ctx: &ToolContext,
    ) -> ToolOutput {
        let Some(authority) = Authority::of(ctx) else {
            return no_authority();
        };
        let agent = match self.child(kind, allow, turns) {
            Ok(agent) => agent,
            Err(error) => return ToolOutput::error(error),
        };
        let (id, cancel) = {
            let mut state = lock(&self.state);
            let running = state.agents.values().filter(|e| e.status == Status::Running).count();
            if running >= self.limits.max_running {
                return ToolOutput::error(too_many_running(self.limits.max_running));
            }
            if state.agents.len() >= self.limits.max_registered {
                return ToolOutput::error(format!(
                    "{} agents are registered, which is the most: close the ones you no longer need with close_agent",
                    self.limits.max_registered
                ));
            }
            state.next += 1;
            let id = format!("agent-{}", state.next);
            let cancel = ctx.cancel.child_token();
            let (changed, _) = watch::channel(Status::Running);
            state.agents.insert(
                id.clone(),
                Entry {
                    kind: kind.name.clone(),
                    name,
                    role,
                    task: task.clone(),
                    agent: agent.clone(),
                    started: Instant::now(),
                    ended: None,
                    status: Status::Running,
                    cancel: cancel.clone(),
                    changed,
                    transcript: Vec::new(),
                    report: None,
                    under: None,
                },
            );
            (id, cancel)
        };
        let under = self.announce(ctx.call_id().cloned(), &kind.name, &task, Some(&id), false);
        if let Some(entry) = lock(&self.state).agents.get_mut(&id) {
            entry.under.clone_from(&under);
        }
        let running = self.running.enter_background(&id, ctx, &cancel);
        self.run_in_background(
            id.clone(),
            agent,
            authority.clone(),
            vec![Message::user(task)],
            running,
            under,
        );
        ToolOutput::text(format!(
            "agent_id: {id}\nstatus: running\ntype: {}\n\nRead the result with wait_agent.",
            kind.name
        ))
    }

    /// Runs `agent` as a task and records how it ended. The registry outlives the call: it is in every tool.
    fn run_in_background(
        self: &Arc<Self>,
        id: String,
        agent: Agent,
        authority: Authority,
        history: Vec<Message>,
        running: Running,
        under: Option<ToolUseId>,
    ) {
        // The task needs the registry after the call returned: it holds its own `Arc`.
        let shared = Arc::clone(self);
        let cancel = running.token.clone();
        tokio::spawn(async move {
            // Recorded until the task ends, whatever ends it.
            let _running = running;
            // Observed, the child's steps go under the call that started it, for as long as it works after that call
            // returned (several in parallel, each under its own call).
            let outcome = match (&shared.observer, &under) {
                (Some(observer), Some(call)) => {
                    let stream = agent.stream_under(&authority, history.clone(), cancel);
                    watched(stream, observer, call, &history).await
                }
                _ => agent.run_under(&authority, history.clone(), cancel).await,
            };
            let transcript: Vec<Message> = match &outcome {
                Ok(done) => history.into_iter().chain(done.messages.iter().cloned()).collect(),
                Err(_) => history,
            };
            let (status, report) = settle(outcome);
            let mut state = lock(&shared.state);
            // A closed agent is gone: nobody reads its result.
            if let Some(entry) = state.agents.get_mut(&id) {
                entry.status = status;
                entry.ended = Some(Instant::now());
                entry.transcript = transcript;
                entry.report = Some(report);
                entry.changed.send_replace(status);
            }
        });
    }

    /// Tells the observer, if there is one and there is a call, that a child starts (or carries on) under `call`;
    /// the call to observe it under, or `None` when it is not under.
    fn announce(
        &self,
        call: Option<ToolUseId>,
        agent_type: &str,
        task: &str,
        agent_id: Option<&str>,
        resumed: bool,
    ) -> Option<ToolUseId> {
        let observer = self.observer.as_ref()?;
        let call = call?;
        observer(
            &call,
            ChildEvent::Started {
                agent_type: agent_type.to_owned(),
                task: task.to_owned(),
                agent_id: agent_id.map(str::to_owned),
                resumed,
            },
        );
        Some(call)
    }

    // ---- helpers ----

    /// The type named in `input` (under any of `keys`), or the error to return.
    fn kind_of(&self, input: &Value, keys: &[&str]) -> Result<AgentType, ToolOutput> {
        let named = text_of(input, keys).unwrap_or_else(|| "general-purpose".to_owned());
        self.types.get(&named).cloned().ok_or_else(|| {
            let known: Vec<&str> = self.types.keys().map(String::as_str).collect();
            ToolOutput::error(format!(
                "`{named}` is not an agent type: use one of {}",
                known.join(", ")
            ))
        })
    }

    /// The child agent for a call: the template with the type's instructions, turns and tool surface.
    fn child(&self, kind: &AgentType, allow: Option<&[String]>, turns: Option<u64>) -> Result<Agent, String> {
        let wanted = turns.map_or(kind.max_turns, |t| u32::try_from(t).unwrap_or(u32::MAX));
        let turns = wanted.clamp(1, self.limits.max_turns);
        let limits = self.template.limits().with_max_turns(turns);
        self.template
            .with_instructions(kind.instructions.trim())
            .with_limits(limits)
            .with_tools_kept(|name, read_only| {
                !WITHHELD.contains(&name)
                    && (kind.tools == ToolAccess::All || read_only)
                    && allow.is_none_or(|patterns| patterns.iter().any(|pattern| matches_name(pattern, name)))
            })
            .map_err(|error| format!("the agent could not be built: {}", error.message()))
    }
}

/// Why a run that ended without an error did not finish, in a few words; `None` when it finished.
fn unfinished(stop: Stop) -> Option<String> {
    let why = match stop {
        Stop::Finished => return None,
        Stop::Cancelled => "cancelled",
        Stop::MaxTurns => "stopped at its limit of turns",
        Stop::TokenBudget => "stopped at its token budget",
        Stop::TimeLimit => "stopped at its time limit",
        Stop::OutputLimit => "stopped at its output limit",
        Stop::Refused => "the model refused",
        Stop::Repeated => "stopped for repeating the same failing call",
        Stop::Failed(_) => "failed",
        _ => "stopped",
    };
    Some(why.to_owned())
}

/// How a run ended, as a status and a report.
fn settle(outcome: seshat_core_types::Result<AgentOutcome>) -> (Status, Report) {
    match outcome {
        Err(error) => (
            Status::Failed,
            Report {
                text: String::new(),
                turns: 0,
                detail: Some(error.message().to_owned()),
                cost: None,
            },
        ),
        Ok(done) => {
            let text = done.final_text();
            let (status, detail) = match done.stop {
                Stop::Finished => (Status::Finished, None),
                Stop::Failed(_) => (Status::Failed, done.error.clone()),
                Stop::Cancelled => (Status::Cancelled, None),
                other => (Status::Stopped, Some(format!("{other:?}"))),
            };
            (
                status,
                Report {
                    text,
                    turns: done.turns,
                    detail,
                    cost: done.cost,
                },
            )
        }
    }
}

/// What the parent reads about an agent that did not finish.
fn stopped_text(status: Status, report: &Report) -> String {
    let mut text = match status {
        Status::Failed => "failed".to_owned(),
        Status::Cancelled => "was cancelled".to_owned(),
        Status::Stopped => "stopped before it finished".to_owned(),
        Status::Running | Status::Finished => "ended".to_owned(),
    };
    if let Some(detail) = &report.detail {
        let _ = write!(text, ": {detail}");
    }
    if !report.text.trim().is_empty() {
        let _ = write!(text, "\n\nits last answer: {}", report.text);
    }
    text
}

/// The first of `keys` that holds a non-blank string.
fn text_of(input: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|key| input.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .find(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The `tools` allow-list of a call, if it gave one.
fn allow_list(input: &Value) -> Option<Vec<String>> {
    let list = input.get("tools")?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).map(str::to_owned).collect())
}

/// A tool name against an allow-list entry: the name itself, or a prefix ending in `*`.
fn matches_name(pattern: &str, name: &str) -> bool {
    pattern
        .strip_suffix('*')
        .map_or(pattern == name, |prefix| name.starts_with(prefix))
}

/// `text` cut to `max` characters, with `...` when it was longer.
fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push_str("...");
    cut
}

/// `text` on one line, cut to `max` characters.
fn one_line(text: &str, max: usize) -> String {
    truncate(&text.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

fn unknown(id: &str) -> ToolOutput {
    ToolOutput::error(format!("no agent `{id}`: it was never started, or it is closed"))
}

fn no_authority() -> ToolOutput {
    ToolOutput::error("a sub-agent tool runs only inside an agent run, under its authority")
}

/// Said where the model decides to start an agent, not only in the prompt: a call over the limit is refused.
fn running_note(most: usize) -> String {
    format!(
        "

At most {most} agents run at the same time: start the next ones as the running ones end."
    )
}

fn too_many_running(most: usize) -> String {
    format!("{most} agents are already running, which is the most: wait for one with wait_agent, or close it")
}

/// The types a host added, described for the model after the built-in ones; empty when there are none.
fn extra_types(types: &[AgentType]) -> String {
    let built = built_in();
    let lines = types
        .iter()
        .filter(|t| !built.iter().any(|b| b.name == t.name))
        .fold(String::new(), |mut text, t| {
            let _ = writeln!(text, "- `{}`: {}", t.name, one_line(&t.when_to_use, 300));
            text
        });
    if lines.is_empty() {
        lines
    } else {
        format!("\n\n## Additional agent types\n{lines}")
    }
}
