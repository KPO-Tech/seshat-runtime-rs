//! The agent and its builder.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use std::collections::HashSet;

use futures_util::{StreamExt, stream};
use seshat_agent_tools::{Deferred, Tool, ToolRegistry};
use seshat_core_human::Human;
use seshat_core_types::{Error, ErrorKind, Message, Price};
use seshat_model_api::{CancellationToken, Model, ModelOptions};

use crate::approval::{Approver, HumanApprover};
use crate::authority::Authority;
use crate::context::ContextPolicy;
use crate::hooks::Hook;
use crate::permissions::Policy;
use crate::repair::repair;
use crate::run::{AgentEvent, AgentOutcome, AgentStream, Run, SessionLink};
use crate::session::{self, SessionId, SessionStore};

/// When a run stops even though the model would go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// The most model calls in one run.
    pub max_turns: u32,
    /// How many times a run that reaches `max_turns` while still calling tools is given that many calls again, with a note
    /// to the model that the person does not see, before it is made to wrap up. 0, the default, never does.
    pub continuations: u32,
    /// The most tokens (input, output and cache, summed over the run) before the run stops.
    pub max_tokens: Option<u64>,
    /// The longest a run may last; checked before each model call.
    pub max_duration: Option<Duration>,
    /// How deep agents may nest under this one: 0 lets it start none. The smallest of a chain wins.
    pub max_depth: u32,
    /// How many times a run goes on after the model's answer was cut at its output limit (with no tool call) before it
    /// stops with [`crate::Stop::OutputLimit`]: each time the model is told to resume where it was cut. 0 never resumes.
    pub output_recoveries: u32,
    /// How many times a model call that failed with a passing error (the stream broke, the server went quiet, the provider was
    /// overloaded) is made again, waiting longer each time, before the run fails. 0 never retries.
    pub stream_retries: u32,
    /// The wait before the first such retry; it doubles each time, up to 30 s.
    pub stream_retry_delay: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_turns: 100,
            continuations: 0,
            max_tokens: None,
            max_duration: None,
            max_depth: 3,
            output_recoveries: 3,
            stream_retries: 3,
            stream_retry_delay: Duration::from_secs(1),
        }
    }
}

impl Limits {
    /// Sets the most model calls in one run.
    #[must_use]
    pub fn with_max_turns(mut self, turns: u32) -> Self {
        self.max_turns = turns;
        self
    }

    /// Sets how many times a run at its limit of calls goes on before it wraps up.
    #[must_use]
    pub fn with_continuations(mut self, continuations: u32) -> Self {
        self.continuations = continuations;
        self
    }

    /// Sets the token budget of a run.
    #[must_use]
    pub fn with_max_tokens(mut self, tokens: u64) -> Self {
        self.max_tokens = Some(tokens);
        self
    }

    /// Sets how deep agents may nest under this one.
    #[must_use]
    pub fn with_max_depth(mut self, depth: u32) -> Self {
        self.max_depth = depth;
        self
    }

    /// Sets how many times a run resumes after an answer cut at the output limit.
    #[must_use]
    pub fn with_output_recoveries(mut self, recoveries: u32) -> Self {
        self.output_recoveries = recoveries;
        self
    }

    /// Sets how many times a model call that failed with a passing error is made again, and the first wait.
    #[must_use]
    pub fn with_stream_retries(mut self, retries: u32, delay: Duration) -> Self {
        self.stream_retries = retries;
        self.stream_retry_delay = delay;
        self
    }

    /// Sets the longest a run may last.
    #[must_use]
    pub fn with_max_duration(mut self, duration: Duration) -> Self {
        self.max_duration = Some(duration);
        self
    }
}

/// What an agent is made of, shared by its clones and its runs.
#[derive(Clone)]
pub(crate) struct Inner {
    pub(crate) model: Arc<dyn Model>,
    /// The model a run falls back to when the first fails for good, and the name to show for it.
    pub(crate) fallback: Option<(Arc<dyn Model>, String)>,
    /// The fallback model's context window in tokens, when known: the conversation is made to fit it before the switch.
    pub(crate) fallback_window: Option<u64>,
    pub(crate) instructions: Option<String>,
    pub(crate) tools: ToolRegistry,
    pub(crate) options: ModelOptions,
    pub(crate) limits: Limits,
    pub(crate) working_dir: PathBuf,
    /// The directory the run works in, shared with the tools that change it; `None`: the run makes its own from `working_dir`.
    pub(crate) work_dir: Option<seshat_agent_tools::WorkDir>,
    pub(crate) parallel_tools: usize,
    pub(crate) policy: Policy,
    pub(crate) approver: Option<Arc<dyn Approver>>,
    pub(crate) human: Option<Arc<dyn Human>>,
    pub(crate) deferred: Option<Deferred>,
    pub(crate) hooks: Vec<Arc<dyn Hook>>,
    pub(crate) context: Option<ContextPolicy>,
    pub(crate) price: Option<Price>,
}

/// A model with instructions, tools and limits. Cheap to clone; one agent can serve many runs at once.
#[derive(Clone)]
pub struct Agent {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("tools", &self.inner.tools)
            .field("limits", &self.inner.limits)
            .field("working_dir", &self.inner.working_dir)
            .finish_non_exhaustive()
    }
}

impl Agent {
    /// Starts building an agent.
    #[must_use]
    pub fn builder() -> AgentBuilder {
        AgentBuilder::default()
    }

    /// Runs the agent on `history` (the conversation so far, ending with the user's message), streaming every event
    /// and ending with [`AgentEvent::Done`].
    ///
    /// The history is first passed through [`crate::repair_transcript`], so a call a past run left unanswered gets a
    /// result before the model sees it; keep the repaired transcript with the same function. Cancelling `cancel`
    /// ends the run with [`crate::Stop::Cancelled`] and a valid transcript, and a failed model call with
    /// [`crate::Stop::Failed`], not with an error. Only an empty history makes the stream yield an error
    /// ([`ErrorKind::InvalidInput`]).
    #[must_use]
    pub fn stream(&self, history: Vec<Message>, cancel: CancellationToken) -> AgentStream {
        Run::start(Arc::clone(&self.inner), history, cancel)
    }

    /// Runs the agent to its end and returns the outcome. A failed model call or a cancellation is an outcome
    /// ([`crate::Stop::Failed`], [`crate::Stop::Cancelled`]), with the transcript so far.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`] error for an empty history.
    pub async fn run(
        &self,
        history: Vec<Message>,
        cancel: CancellationToken,
    ) -> seshat_core_types::Result<AgentOutcome> {
        let mut stream = self.stream(history, cancel);
        while let Some(event) = stream.next().await {
            if let AgentEvent::Done(outcome) = event? {
                return Ok(outcome);
            }
        }
        Err(Error::new(ErrorKind::Provider, "the run ended without an outcome"))
    }

    /// Runs the agent in the session `id` of `store`: its transcript (repaired if a past run was cut), then `prompt`.
    /// The run writes its messages to the session as it goes, and the session's approved tools apply.
    ///
    /// An unknown session, or a store that fails before the run starts, makes the stream yield that error.
    #[must_use]
    pub fn stream_in(
        &self,
        store: Arc<dyn SessionStore>,
        id: SessionId,
        prompt: Message,
        cancel: CancellationToken,
    ) -> AgentStream {
        let inner = Arc::clone(&self.inner);
        Box::pin(
            stream::once(open(inner, store, id, prompt, cancel)).flat_map(|opened| match opened {
                Ok(run) => run,
                Err(error) => Box::pin(stream::iter([Err(error)])) as AgentStream,
            }),
        )
    }

    /// Runs the agent in a session to its end; see [`Agent::stream_in`].
    ///
    /// # Errors
    ///
    /// An unknown session, or a store that fails before the run starts.
    pub async fn run_in(
        &self,
        store: Arc<dyn SessionStore>,
        id: SessionId,
        prompt: Message,
        cancel: CancellationToken,
    ) -> seshat_core_types::Result<AgentOutcome> {
        let mut stream = self.stream_in(store, id, prompt, cancel);
        while let Some(event) = stream.next().await {
            if let AgentEvent::Done(outcome) = event? {
                return Ok(outcome);
            }
        }
        Err(Error::new(ErrorKind::Provider, "the run ended without an outcome"))
    }

    /// Runs the agent under the run of another agent, whose tool call handed over `authority` (see
    /// [`Authority::of`]): every call is also checked against the policies and tools of the agents above, asked calls
    /// go to the top run's approver, the agent works inside the parent's directory, and the deadlines, token budgets
    /// and nesting limit of the chain apply.
    ///
    /// The stream yields an error, and the run does not start, when the nesting limit is reached
    /// ([`ErrorKind::Limit`]) or the agent's directory is outside the parent's ([`ErrorKind::InvalidInput`]).
    #[must_use]
    pub fn stream_under(&self, authority: &Authority, history: Vec<Message>, cancel: CancellationToken) -> AgentStream {
        Run::start_with(
            Arc::clone(&self.inner),
            history,
            cancel,
            None,
            HashSet::new(),
            Some(authority),
        )
    }

    /// Runs the agent under another agent's run to its end; see [`Agent::stream_under`].
    ///
    /// # Errors
    ///
    /// As [`Agent::stream_under`], and an empty history.
    pub async fn run_under(
        &self,
        authority: &Authority,
        history: Vec<Message>,
        cancel: CancellationToken,
    ) -> seshat_core_types::Result<AgentOutcome> {
        let mut stream = self.stream_under(authority, history, cancel);
        while let Some(event) = stream.next().await {
            if let AgentEvent::Done(outcome) = event? {
                return Ok(outcome);
            }
        }
        Err(Error::new(ErrorKind::Provider, "the run ended without an outcome"))
    }

    /// A copy of the agent with `tools` added to its own; the agent itself is unchanged.
    ///
    /// # Errors
    ///
    /// As [`ToolRegistry::register`]: a name already taken, or one providers reject.
    pub fn with_tools(&self, tools: impl IntoIterator<Item = Arc<dyn Tool>>) -> seshat_core_types::Result<Self> {
        let mut inner = Inner::clone(&self.inner);
        for tool in tools {
            inner.tools.register(tool)?;
        }
        Ok(Self { inner: Arc::new(inner) })
    }

    /// A copy of the agent with other instructions; the agent itself is unchanged.
    #[must_use]
    pub fn with_instructions(&self, instructions: impl Into<String>) -> Self {
        let mut inner = Inner::clone(&self.inner);
        inner.instructions = Some(instructions.into());
        Self { inner: Arc::new(inner) }
    }

    /// A copy of the agent with other limits; the agent itself is unchanged.
    #[must_use]
    pub fn with_limits(&self, limits: Limits) -> Self {
        let mut inner = Inner::clone(&self.inner);
        inner.limits = limits;
        Self { inner: Arc::new(inner) }
    }

    /// A copy of the agent that keeps only the tools `keep` accepts, given the tool's name and whether it is read-only;
    /// the agent itself is unchanged. A way to hand a child agent a narrower tool surface than its parent's. The tools that
    /// are deferred and not loaded are left out, and the copy has no deferral of its own.
    ///
    /// # Errors
    ///
    /// As [`ToolRegistry::register`]; not expected, since the tools were registered once already.
    pub fn with_tools_kept(&self, keep: impl Fn(&str, bool) -> bool) -> seshat_core_types::Result<Self> {
        let mut inner = Inner::clone(&self.inner);
        let mut tools = ToolRegistry::new();
        for name in self.inner.tools.names() {
            // A deferred tool that is not loaded stays out: the copy has no search to find it with.
            let hidden = self
                .inner
                .deferred
                .as_ref()
                .is_some_and(|deferred| deferred.is_hidden(name));
            if !hidden
                && let Some(tool) = self.inner.tools.get(name)
                && keep(name, self.inner.tools.is_read_only(name))
            {
                tools.register(Arc::clone(tool))?;
            }
        }
        inner.tools = tools;
        inner.deferred = None;
        Ok(Self { inner: Arc::new(inner) })
    }

    /// The tools of the agent.
    #[must_use]
    pub fn tools(&self) -> &ToolRegistry {
        &self.inner.tools
    }

    /// The limits of the agent.
    #[must_use]
    pub fn limits(&self) -> Limits {
        self.inner.limits
    }
}

/// Builds an [`Agent`]; only the model is required.
#[derive(Default)]
pub struct AgentBuilder {
    model: Option<Arc<dyn Model>>,
    fallback: Option<(Arc<dyn Model>, String)>,
    fallback_window: Option<u64>,
    instructions: Option<String>,
    tools: ToolRegistry,
    options: ModelOptions,
    limits: Limits,
    working_dir: Option<PathBuf>,
    work_dir: Option<seshat_agent_tools::WorkDir>,
    parallel_tools: Option<usize>,
    policy: Policy,
    approver: Option<Arc<dyn Approver>>,
    human: Option<Arc<dyn Human>>,
    deferred: Option<Deferred>,
    hooks: Vec<Arc<dyn Hook>>,
    context: Option<ContextPolicy>,
    price: Option<Price>,
}

impl AgentBuilder {
    /// The model the agent calls.
    #[must_use]
    pub fn model(self, model: impl Model + 'static) -> Self {
        self.shared_model(Arc::new(model))
    }

    /// A model shared with other agents.
    #[must_use]
    pub fn shared_model(mut self, model: Arc<dyn Model>) -> Self {
        self.model = Some(model);
        self
    }

    /// A second model, called for the rest of a run when the first keeps failing (the provider is down, the key is refused):
    /// the run says so ([`crate::AgentEvent::FellBack`]) and goes on with `name` shown as the model. One fallback, once per
    /// run; the next run tries the first model again.
    #[must_use]
    pub fn fallback(mut self, model: Arc<dyn Model>, name: impl Into<String>) -> Self {
        self.fallback = Some((model, name.into()));
        self
    }

    /// The context window of the fallback model, in tokens. A fallback is often a smaller model: when the run goes over to it
    /// and the conversation would not fit, the conversation is compacted first, instead of the fallback refusing it and the
    /// run ending with nothing (the acceptance run of phase 18).
    #[must_use]
    pub fn fallback_window(mut self, tokens: u64) -> Self {
        self.fallback_window = Some(tokens);
        self
    }

    /// The instructions, sent as the system prompt of every call.
    #[must_use]
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// The tools the model may call.
    #[must_use]
    pub fn tools(mut self, tools: ToolRegistry) -> Self {
        self.tools = tools;
        self
    }

    /// The options of every model call.
    #[must_use]
    pub fn options(mut self, options: ModelOptions) -> Self {
        self.options = options;
        self
    }

    /// The limits of every run.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The directory tools work in. Default: `.`, the process's current directory.
    #[must_use]
    pub fn working_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }

    /// The directory the run works in as a cell the tools can change (`enter_worktree`): it starts as the cell's own directory, which
    /// is the one to give here instead of [`AgentBuilder::working_dir`] for a run that may be moved.
    #[must_use]
    pub fn work_dir(mut self, cell: seshat_agent_tools::WorkDir) -> Self {
        self.working_dir = Some(cell.get());
        self.work_dir = Some(cell);
        self
    }

    /// How many read-only tool calls of one message may run at once. Default: 8; 1 runs every call in order.
    #[must_use]
    pub fn parallel_tools(mut self, calls: usize) -> Self {
        self.parallel_tools = Some(calls.max(1));
        self
    }

    /// The permission policy every tool call is checked against. Default: [`crate::permissions::Mode::AskForWrites`] with no rule, so
    /// read-only tools run and the others need approval (denied when no approver is set).
    #[must_use]
    pub fn permissions(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// Who answers the calls the policy asks about. Without one, they are denied.
    #[must_use]
    pub fn approver(self, approver: impl Approver + 'static) -> Self {
        self.shared_approver(Arc::new(approver))
    }

    /// An approver shared with other agents (or kept to read, as a `ScriptedApprover` in tests).
    #[must_use]
    pub fn shared_approver(mut self, approver: Arc<dyn Approver>) -> Self {
        self.approver = Some(approver);
        self
    }

    /// The person at the other end of the run. Tools reach it through their context (`ask_user_question` asks the person
    /// through it), children of the agent inherit it, and when no approver is set the calls the policy asks about go to
    /// it too. Without one, no tool can ask the person anything.
    #[must_use]
    pub fn human(self, human: impl Human + 'static) -> Self {
        self.shared_human(Arc::new(human))
    }

    /// A human shared with other agents (or kept to read, as a `ScriptedHuman` in tests).
    #[must_use]
    pub fn shared_human(mut self, human: Arc<dyn Human>) -> Self {
        self.human = Some(human);
        self
    }

    /// Tools that are registered but kept out of the model's request until `tool_search` loads them. The agent leaves the
    /// hidden ones out of each model call (so a tool loaded in the middle of a run is in the very next call) and refuses a
    /// call to one that is hidden. The `deferred` has to be the one the `ToolSearch` tool of the registry loads into.
    #[must_use]
    pub fn deferred(mut self, deferred: &Deferred) -> Self {
        self.deferred = Some(deferred.clone());
        self
    }

    /// Adds a hook; hooks run in the order they were added.
    #[must_use]
    pub fn hook(self, hook: impl Hook + 'static) -> Self {
        self.shared_hook(Arc::new(hook))
    }

    /// Adds a hook shared with other agents.
    #[must_use]
    pub fn shared_hook(mut self, hook: Arc<dyn Hook>) -> Self {
        self.hooks.push(hook);
        self
    }

    /// Keeps every request within a token budget: old tool results trimmed, then the older part summarized. Without
    /// it, requests grow with the conversation.
    #[must_use]
    pub fn context(mut self, policy: ContextPolicy) -> Self {
        self.context = Some(policy);
        self
    }

    /// The price of the model, so each outcome says what the run cost ([`AgentOutcome::cost`]).
    #[must_use]
    pub fn price(mut self, price: Price) -> Self {
        self.price = Some(price);
        self
    }

    /// Builds the agent.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`] error when no model was given.
    pub fn build(self) -> seshat_core_types::Result<Agent> {
        let model = self
            .model
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "an agent needs a model"))?;
        Ok(Agent {
            inner: Arc::new(Inner {
                model,
                instructions: self.instructions,
                tools: self.tools,
                options: self.options,
                limits: self.limits,
                working_dir: self.working_dir.unwrap_or_else(|| PathBuf::from(".")),
                work_dir: self.work_dir,
                parallel_tools: self.parallel_tools.unwrap_or(8),
                policy: self.policy,
                approver: self.approver.or_else(|| {
                    self.human
                        .clone()
                        .map(|human| Arc::new(HumanApprover::new(human)) as Arc<dyn Approver>)
                }),
                human: self.human,
                fallback: self.fallback,
                fallback_window: self.fallback_window,
                deferred: self.deferred,
                hooks: self.hooks,
                context: self.context,
                price: self.price,
            }),
        })
    }
}

/// Loads the session, repairs and saves its transcript if needed, and starts the run on it.
async fn open(
    inner: Arc<Inner>,
    store: Arc<dyn SessionStore>,
    id: SessionId,
    prompt: Message,
    cancel: CancellationToken,
) -> seshat_core_types::Result<AgentStream> {
    let mut session = store.load(&id).await?.ok_or_else(|| session::unknown(&id))?;
    let (mut history, changed) = repair(std::mem::take(&mut session.messages));
    if changed {
        store.rewrite_transcript(&id, &history, &session.archived).await?;
    }
    let persisted = history.len();
    history.push(prompt);
    let approved: HashSet<String> = session.approved_tools.iter().cloned().collect();
    let link = SessionLink {
        store,
        session,
        persisted,
    };
    Ok(Run::start_with(inner, history, cancel, Some(link), approved, None))
}
