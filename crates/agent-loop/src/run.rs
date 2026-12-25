//! One run of an agent: the loop, as a stream of events.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures_core::Stream;
use futures_util::{StreamExt, stream};
use serde_json::Value;
use seshat_agent_tools::{CallId, ToolContext, ToolOutput, ToolRegistry};
use seshat_core_types::Cost;
use seshat_core_types::{
    ContentBlock, Error, ErrorKind, Event, Message, Role, StopReason, ToolResultContent, ToolUseId, Usage,
};
use seshat_model_api::{CancellationToken, EventStream, ModelRequest};
use tokio::time::Instant;
use tracing::Instrument as _;

use crate::agent::Inner;
use crate::approval::{Approval, ApprovalRequest};
use crate::authority::Authority;
use crate::context::{
    cut_point, emergency_message, emergency_plan, estimate_request, estimate_tokens, is_stand_in, pinned_request,
    summarize, summary_message, trim_tool_results,
};
use crate::hooks::{AfterTool, BeforeTool, Hook, HookCall, TurnEnd, TurnStart};
use crate::permissions::Decision;
use crate::repair::repair_transcript;
use crate::session::{Session, SessionStore};

/// The result of a call that had started when the run was cancelled: its outcome is unknown.
pub const CANCELLED_WHILE_RUNNING: &str =
    "cancelled while running: it may have done part of its work; check its effects before running it again";
/// The result of a call the run was cancelled before starting.
pub const NOT_RUN_CANCELLED: &str = "not run: the run was cancelled";
/// The result of a call asked for once the token budget was spent.
pub const NOT_RUN_BUDGET: &str = "not run: the run's token budget is spent";
/// The result given to a call a model sends after it was told the limit on its calls is reached and offered no tools.
pub(crate) const NOT_RUN_LIMIT: &str = "not run: the limit on model calls for this turn is reached";

/// What a run streams.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum AgentEvent {
    /// A model or tool event, as it happens: text and thinking deltas, tool calls, each finished model message, and
    /// an [`Event::ToolResult`] after each tool call.
    Step(Event),
    /// The policy asks about a call: the run waits for the approver's answer, raced with its cancel token.
    ApprovalRequested(ApprovalRequest),
    /// The transcript was shortened to fit the context budget.
    Compacted {
        /// Tool results cut short.
        trimmed: usize,
        /// Messages replaced by a summary (0 when trimming was enough).
        summarized: usize,
        /// The estimated tokens of the request before.
        tokens_before: u64,
        /// And after.
        tokens_after: u64,
    },
    /// The permission policy or the user stopped a call; it was not run, and its result tells the model why.
    Denied {
        /// The call.
        tool_use_id: ToolUseId,
        /// The tool it named.
        name: String,
        /// Why.
        reason: String,
    },
    /// A model call is about to start: how big its request is, estimated. Sent before each call, so a host can show
    /// how full the context is from the start, then [`Event::MessageFinished`] gives the size the provider reported.
    /// The estimate starts from the size the provider reported for this run's last call, plus the messages added since;
    /// before any call has answered, the whole request is estimated.
    ModelCall {
        /// The estimated tokens of the request: system prompt, tool specs and messages.
        estimated_tokens: u64,
    },
    /// A model call failed with a passing error and is made again after `wait`: what was streamed of it is void.
    Retrying {
        /// Which retry this is, from 1.
        attempt: u32,
        /// How long the run waits before it.
        wait: std::time::Duration,
        /// What went wrong.
        reason: String,
    },
    /// The first model failed for good and the run goes on with the agent's fallback model, called `model`.
    FellBack {
        /// The name of the fallback model.
        model: String,
        /// What went wrong with the first.
        reason: String,
    },
    /// The run is over. Always the last event of a run that did not fail.
    Done(AgentOutcome),
}

/// The result of a call a hook stopped the run before.
const NOT_RUN_HALTED: &str = "not run: a hook stopped the turn";

/// How many summaries may fail in a row before the run stops asking a model to write them (it shrinks without one).
const MAX_SUMMARY_FAILURES: u32 = 3;

/// What the model is told when the limit on its calls is reached: one last call, with no tools, to answer. Without it a run that
/// hit the limit ended with nothing said (the acceptance run of phase 18: 298 web searches reworded one after another, then
/// silence).
const WRAP_UP: &str = "[From the host] The limit on model calls for this turn is reached, so no more tools. Answer the person now, in your own words: \
what you did, what you found (and the sources you actually read), what you could not do and why, and what remains for a next turn.";

/// What the model is told when it is given more calls in the middle of its work (see `Limits::continuations`).
const CONTINUE_WORK: &str = "[From the host] You have made many model calls in this turn and may go on. Finish what was asked: \
check what is left, do it without repeating what is done, then answer.";

/// A compaction that leaves the request over the threshold, or at this percent of its size or more, gained nothing worth the loss: it
/// is not tried again for [`COMPACT_REST_TURNS`] turns.
const COMPACT_NO_GAIN_PERCENT: u64 = 95;
const COMPACT_REST_TURNS: u32 = 6;

/// The percent of the budget above which a request is too big to send, whatever the summary did.
const HARD_LIMIT_PERCENT: u64 = 95;
/// The share of the fallback model's window a conversation is made to fit before the run goes over to it (room for its answer).
const FALLBACK_FIT_PERCENT: u64 = 80;

/// The longest wait before a model call is made again.
const RETRY_WAIT_CAP: Duration = Duration::from_secs(30);

/// How the note of a run cut short begins.
const NOTE_PREFIX: &str = "[The previous turn ";

/// The note a run cut short leaves for the model, or `None` for a run that ended by itself or on a limit. It starts with
/// `[The previous turn `, which the page knows as a note nobody wrote (it is not drawn).
fn interrupted_note(stop: Stop, error: Option<&str>) -> Option<String> {
    let why = match stop {
        Stop::Cancelled => "was interrupted by the user".to_owned(),
        Stop::Failed(_) => {
            let reason = error.and_then(|text| text.lines().next()).map_or("", str::trim);
            let reason: String = reason.chars().take(300).collect();
            if reason.is_empty() {
                "stopped because of an error".to_owned()
            } else {
                format!("stopped because of an error: {reason}")
            }
        }
        _ => return None,
    };
    Some(format!(
        "{NOTE_PREFIX}{why} before it finished. Everything done in it is preserved above. If asked to continue, resume from where it stopped; do not start over.]"
    ))
}

/// How a message the host sends to the model, and not the person, begins: the page does not draw it as the person's, and a
/// regenerate does not take it for the question to ask again.
pub const HOST_NOTE: &str = "[From the host] ";

/// Whether a message is a note of the host (the one a run cut short leaves, see `interrupted_note`, or one that starts with
/// [`HOST_NOTE`], like the reminder of an open task): not something the person wrote, so not a question to ask again.
#[must_use]
pub fn is_host_note(message: &Message) -> bool {
    if message.role != Role::User {
        return false;
    }
    let text = message.text();
    let text = text.trim_start();
    text.starts_with(NOTE_PREFIX) || text.starts_with(HOST_NOTE)
}

/// Adds the note as a user message, or to the user message that ends the transcript (the results of the last calls), so
/// two user messages never follow each other.
fn push_note(messages: &mut Vec<Message>, note: String) {
    match messages.last_mut() {
        Some(last) if last.role == Role::User => last.content.push(ContentBlock::text(note)),
        _ => messages.push(Message::user(note)),
    }
}

/// What the model is told when its answer was cut at the output limit.
const RESUME_AFTER_CUT: &str = "[From the host] Output token limit hit. Resume directly, without apology or recap, from where you were cut. Continue the unfinished work in smaller pieces.";

/// Why a run stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stop {
    /// The model ended its turn without asking for a tool (or produced a stop sequence).
    Finished,
    /// [`crate::Limits::max_turns`] model calls were made.
    MaxTurns,
    /// [`crate::Limits::max_tokens`] was reached.
    TokenBudget,
    /// [`crate::Limits::max_duration`] was reached.
    TimeLimit,
    /// The model hit its output token limit without asking for a tool: its answer may be cut.
    OutputLimit,
    /// The model declined to answer.
    Refused,
    /// The run's cancel token fired. The transcript is still valid: every call it holds has a result.
    Cancelled,
    /// The model sent the same call, with the same arguments, [`REPEATS_STOP`] times in a row and it failed each time:
    /// it is looping, so the run stops rather than spend its turns. [`AgentOutcome::error`] names the call.
    Repeated,
    /// A hook stopped the run ([`crate::hooks::BeforeTool::Halt`]); [`AgentOutcome::error`] says why. The transcript is valid: the
    /// call that was stopped and the ones after it are answered.
    Halted,
    /// The model call failed; [`AgentOutcome::error`] says how. [`ErrorKind::Unavailable`] is worth retrying later,
    /// [`ErrorKind::ContextTooLong`] after shortening the conversation, [`ErrorKind::Auth`] after fixing the key.
    Failed(ErrorKind),
}

/// The result of a run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AgentOutcome {
    /// The messages the run added to the history: the model's messages and the user messages carrying tool results.
    pub messages: Vec<Message>,
    /// Why it stopped.
    pub stop: Stop,
    /// The tokens of all its model calls.
    pub usage: Usage,
    /// How many model calls it made.
    pub turns: u32,
    /// The error message when the run [`Stop::Failed`].
    pub error: Option<String>,
    /// How many calls the permission policy or the user stopped.
    pub denials: u32,
    /// What the run cost, when something of it is known: its model calls when the agent has a price
    /// ([`crate::AgentBuilder::price`]), plus what its tools reported ([`seshat_agent_tools::ToolOutput::cost`]), such as
    /// the runs of child agents. `None` when neither is known.
    pub cost: Option<Cost>,
}

impl AgentOutcome {
    /// The text of the last message of the model, usually its answer.
    #[must_use]
    pub fn final_text(&self) -> String {
        self.messages
            .iter()
            .rev()
            .find(|message| message.role == Role::Assistant)
            .map(Message::text)
            .unwrap_or_default()
    }
}

/// The stream of a run.
pub type AgentStream = Pin<Box<dyn Stream<Item = seshat_core_types::Result<AgentEvent>> + Send>>;

/// What happens to one call of a batch, in the batch's order.
enum Slot {
    /// It runs.
    Run,
    /// The run was cancelled before it started.
    NotRun(Call),
    /// It is stopped: by whom, and why.
    Deny(Call, &'static str, String),
}

/// The request to approve `call`, asked because of `reason`; `each` when it is asked every time.
fn approval_request(call: &Call, reason: String, each: bool) -> ApprovalRequest {
    ApprovalRequest {
        tool_use_id: call.id.clone(),
        name: call.name.clone(),
        input: call.input.clone(),
        reason,
        each,
    }
}

/// What the policy says about one call.
enum Verdict {
    Allow,
    /// Asked; the flag says every time (a danger).
    Ask(String, bool),
    Deny(String),
}

/// A tool call to run.
struct Call {
    id: ToolUseId,
    name: String,
    input: Value,
}

/// What a run waiting for an approval holds.
struct Waiting {
    request: ApprovalRequest,
    call: Call,
    calls: VecDeque<Call>,
    results: Vec<ContentBlock>,
}

enum Phase {
    /// About to call the model, unless a limit says stop.
    Next,
    /// Reading the model's answer.
    Model(EventStream),
    /// Running the tool calls of the last message, batch after batch.
    Tools {
        calls: VecDeque<Call>,
        results: Vec<ContentBlock>,
    },
    /// The model ended its turn without a tool call: the turn-end hooks say whether the run goes on.
    Ending,
    /// The run is over: its last messages and approvals are written to the session, then `Done` is sent.
    Closing,
    /// Waiting for the approver's answer about a call; the request was shown first. Boxed: it is far larger than the
    /// other phases (its JSON values grow when a dependency turns on `serde_json`'s `preserve_order`).
    Approval(Box<Waiting>),
    /// Nothing left to do.
    Over,
}

pub(crate) struct Run {
    inner: Arc<Inner>,
    /// Built once and appended to: a turn never copies the conversation.
    request: ModelRequest,
    /// Where the messages of this run start in `request.messages`.
    history_len: usize,
    ctx: ToolContext,
    usage: Usage,
    turns: u32,
    denials: u32,
    /// What the tools of this run reported they cost.
    tool_cost: Option<Cost>,
    /// Tools the user approved with [`Approval::Always`] for this run.
    approved: HashSet<String>,
    /// What this run may do, from the runs above it and its own agent.
    authority: Authority,
    /// The run's span; model and tool calls get spans under it.
    span: tracing::Span,
    /// The span of the model call in progress.
    model_span: Option<tracing::Span>,
    phase: Phase,
    pending: VecDeque<AgentEvent>,
    /// The session this run writes to, if any.
    link: Option<SessionLink>,
    /// The outcome, kept while the last messages are written.
    closing: Option<AgentOutcome>,
    /// Whether this turn already compacted after a "context too long" error.
    retried: bool,
    /// How many times this run resumed after an answer cut at the output limit.
    recoveries: u32,
    /// How many times the current model call was made again after a passing error.
    stream_retries: u32,
    /// The run went over to the agent's fallback model.
    fell_back: bool,
    /// The limit on model calls was reached and the run makes one last call, with no tools, to say what it did.
    wrapping_up: bool,
    /// How many times the run was given its limit of model calls again.
    continued: u32,
    /// How many more turns go by before a compaction is tried again (after one that gained almost nothing).
    compact_rest: u32,
    /// Where the calls run: a tool may move it (`enter_worktree`), and the next calls follow.
    work_dir: seshat_agent_tools::WorkDir,
    /// How many summaries failed in a row; after `MAX_SUMMARY_FAILURES` the run stops trying.
    summary_failures: u32,
    /// What compactions took out of the request and the session has not been given yet.
    archive: Vec<Message>,
    /// Why a hook stopped the run: the calls still to run are not run, and the run ends with [`Stop::Halted`].
    halted: Option<String>,
    /// The size the provider reported for the last call that answered (its request and its answer), and how many
    /// messages of the request that covers: what the next call's size is estimated from.
    reported: Option<(u64, usize)>,
    /// Each pending call's tool and exact arguments, by id, to see a call repeated.
    signatures: HashMap<ToolUseId, String>,
    /// The last failed call's signature and how many times in a row it failed; a call that works resets it.
    failing: (String, u32),
}

/// After this many identical failed calls in a row, the result tells the model to change course.
pub const REPEATS_WARN: u32 = 3;
/// After this many, the run stops with [`Stop::Repeated`].
pub const REPEATS_STOP: u32 = 5;

/// A run's tie to its session: where to write, and how much is written.
pub(crate) struct SessionLink {
    pub(crate) store: Arc<dyn SessionStore>,
    /// The session as loaded: its id, and the archive and approvals the store holds, which the run adds to. Its
    /// metadata is the host's, which may change it while the run goes on: the run never writes it.
    pub(crate) session: Session,
    /// How many messages of the run's transcript the store already holds.
    pub(crate) persisted: usize,
}

impl Run {
    pub(crate) fn start(inner: Arc<Inner>, history: Vec<Message>, cancel: CancellationToken) -> AgentStream {
        Self::start_with(inner, history, cancel, None, HashSet::new(), None)
    }

    /// Starts a run; with a session `link`, it writes its messages to the store as it goes.
    pub(crate) fn start_with(
        inner: Arc<Inner>,
        history: Vec<Message>,
        cancel: CancellationToken,
        link: Option<SessionLink>,
        approved: HashSet<String>,
        parent: Option<&Authority>,
    ) -> AgentStream {
        if history.is_empty() {
            let error = Error::new(
                ErrorKind::InvalidInput,
                "a run needs a history ending with the user's message",
            );
            return Box::pin(stream::iter([Err(error)]));
        }
        let history = repair_transcript(history);
        let history_len = history.len();
        let mut request = ModelRequest::new(history)
            .with_tools(inner.tools.specs().to_vec())
            .with_options(inner.options.clone());
        if let Some(instructions) = &inner.instructions {
            request = request.with_system(instructions.clone());
        }
        let started = Instant::now();
        let (authority, working_dir) = match parent {
            None => (Authority::root(&inner, started), inner.working_dir.clone()),
            Some(parent) => match parent.child(&inner, started) {
                Ok(authority) => {
                    let dir = authority.working_dir().to_path_buf();
                    (authority, dir)
                }
                Err(error) => return Box::pin(stream::iter([Err(error)])),
            },
        };
        // The run's own directory, shared with the tools that move it (`enter_worktree`): the host's cell for the run it started, a new
        // one for a child.
        let work_dir = match (&parent, &inner.work_dir) {
            (None, Some(cell)) => cell.clone(),
            _ => seshat_agent_tools::WorkDir::new(&working_dir),
        };
        let mut ctx = ToolContext::new(working_dir, cancel)
            .with_extension(authority.clone())
            .with_extension(work_dir.clone());
        // A tool that needs the person (`ask_user_question`) finds the human of the chain in its context.
        if let Some(human) = authority.human() {
            ctx = ctx.with_extension(Arc::clone(human));
        }
        let span = tracing::info_span!(
            "seshat.agent.run",
            depth = authority.depth(),
            turns = tracing::field::Empty,
            stop = tracing::field::Empty,
            input_tokens = tracing::field::Empty,
            output_tokens = tracing::field::Empty,
            cost_usd = tracing::field::Empty,
        );
        let run = Self {
            inner,
            request,
            history_len,
            ctx,
            usage: Usage::default(),
            turns: 0,
            denials: 0,
            tool_cost: None,
            approved,
            authority,
            span,
            model_span: None,
            phase: Phase::Next,
            pending: VecDeque::new(),
            reported: None,
            link,
            closing: None,
            retried: false,
            recoveries: 0,
            stream_retries: 0,
            fell_back: false,
            wrapping_up: false,
            continued: 0,
            compact_rest: 0,
            work_dir,
            summary_failures: 0,
            archive: Vec::new(),
            halted: None,
            signatures: HashMap::new(),
            failing: (String::new(), 0),
        };
        Box::pin(stream::unfold(Some(run), |run| async move {
            let mut run = run?;
            match run.next().await? {
                Ok(event) => Some((Ok(event), Some(run))),
                Err(error) => Some((Err(error), None)),
            }
        }))
    }

    /// The next event, the error that ends the run, or `None` after [`AgentEvent::Done`].
    async fn next(&mut self) -> Option<seshat_core_types::Result<AgentEvent>> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(Ok(event));
            }
            match std::mem::replace(&mut self.phase, Phase::Over) {
                Phase::Over => return None,
                Phase::Next => self.next_turn().await,
                Phase::Closing => {
                    let Some(mut outcome) = self.closing.take() else {
                        continue;
                    };
                    if let Err(error) = self.close_session().await {
                        outcome.stop = Stop::Failed(error.kind());
                        outcome.error = Some(error.message().to_owned());
                    }
                    self.pending.push_back(AgentEvent::Done(outcome));
                }
                Phase::Ending => {
                    let inner = Arc::clone(&self.inner);
                    let last = self
                        .request
                        .messages
                        .last()
                        .cloned()
                        .unwrap_or_else(|| Message::assistant(""));
                    let resume = turn_end(&inner.hooks, &last, &self.ctx.cancel).await;
                    if resume.is_empty() || self.ctx.cancel.is_cancelled() {
                        self.finish(if self.ctx.cancel.is_cancelled() {
                            Stop::Cancelled
                        } else {
                            Stop::Finished
                        });
                    } else {
                        // A hook says the work is not done: tell the model and call it again.
                        self.request.messages.push(Message::user(resume.join("\n\n")));
                        self.phase = Phase::Next;
                    }
                }
                Phase::Model(mut model) => match next_or_cancelled(&mut model, &self.ctx.cancel).await {
                    Some(Ok(Event::MessageFinished {
                        message,
                        stop_reason,
                        usage,
                    })) => {
                        self.message_finished(message, stop_reason, usage);
                        // The model's message is final: write it now, so a crash during its tools keeps it.
                        if matches!(self.phase, Phase::Tools { .. } | Phase::Ending)
                            && let Err(error) = self.persist().await
                        {
                            self.fail(&error);
                        }
                    }
                    Some(Ok(event)) => {
                        self.phase = Phase::Model(model);
                        return Some(Ok(AgentEvent::Step(event)));
                    }
                    // The partial message is dropped, whatever the failure: its deltas were streamed live, and the transcript
                    // keeps only complete messages, so the next turn never builds on a cut answer.
                    Some(Err(error)) => self.model_failed(error).await,
                    None => {
                        let error = Error::new(
                            ErrorKind::Unavailable,
                            "the model stream ended without a finished message",
                        );
                        self.model_failed(error).await;
                    }
                },
                Phase::Approval(waiting) => {
                    let Waiting {
                        request,
                        call,
                        calls,
                        results,
                    } = *waiting;
                    self.approval_step(request, call, calls, results).await;
                }
                Phase::Tools { calls, results } => self.tools_step(calls, results).await,
            }
        }
    }

    /// What a failed model call leads to: the end of a cancelled run, one compaction when the request was too long, the same
    /// call again after a passing failure (a few times, waiting longer), the fallback model when the first keeps failing, or
    /// the end of the run.
    async fn model_failed(&mut self, error: Error) {
        if error.kind() == ErrorKind::Cancelled {
            self.finish(Stop::Cancelled);
        } else if error.kind() == ErrorKind::ContextTooLong && self.inner.context.is_some() && !self.retried {
            self.retried = true;
            match self.manage_context(true).await {
                Ok(()) => self.phase = Phase::Model(self.call_model()),
                Err(error) => self.stop_on(&error),
            }
        } else if error.is_retryable() && !error.was_retried() && self.stream_retries < self.inner.limits.stream_retries
        {
            self.retry_call(&error).await;
        } else if self.can_fall_back(&error) {
            self.fall_back(&error).await;
        } else {
            self.fail(&error);
        }
    }

    /// Whether the run may go over to its fallback model for `error`: there is one, it was not used yet, and the failure is the
    /// provider's (down, refusing the key, rejecting the call), not the request's or the person's.
    fn can_fall_back(&self, error: &Error) -> bool {
        self.inner.fallback.is_some()
            && !self.fell_back
            && matches!(
                error.kind(),
                ErrorKind::Unavailable
                    | ErrorKind::Auth
                    | ErrorKind::Provider
                    | ErrorKind::CircuitOpen
                    | ErrorKind::Limit
            )
    }

    /// Goes over to the fallback model and makes the call again with it, saying so. When the fallback's window is known and the
    /// conversation would not fit in it, the conversation is compacted first.
    async fn fall_back(&mut self, error: &Error) {
        let Some((_, name)) = &self.inner.fallback else {
            return;
        };
        self.pending.push_back(AgentEvent::FellBack {
            model: name.clone(),
            reason: error.message().to_owned(),
        });
        self.fell_back = true;
        self.stream_retries = 0;
        if let Some(window) = self.inner.fallback_window {
            // At most three rounds: each one at least halves what it can, and a conversation that cannot shrink further is sent
            // as it is and left to the model to refuse.
            let fits = window / 100 * FALLBACK_FIT_PERCENT;
            for _ in 0..3 {
                if estimate_request(&self.request) <= fits {
                    break;
                }
                let before = estimate_request(&self.request);
                if let Err(error) = self.manage_context(true).await {
                    self.stop_on(&error);
                    return;
                }
                if estimate_request(&self.request) >= before {
                    break;
                }
            }
        }
        self.phase = Phase::Model(self.call_model());
    }

    /// Makes the model call again after a passing `error`: says so, waits (doubling each time), then calls. A cancel during the
    /// wait ends the run as cancelled.
    async fn retry_call(&mut self, error: &Error) {
        self.stream_retries += 1;
        let factor = 2u32.saturating_pow(self.stream_retries - 1);
        let wait = self
            .inner
            .limits
            .stream_retry_delay
            .saturating_mul(factor)
            .min(RETRY_WAIT_CAP);
        self.pending.push_back(AgentEvent::Retrying {
            attempt: self.stream_retries,
            wait,
            reason: error.message().to_owned(),
        });
        tokio::select! {
            () = self.ctx.cancel.cancelled() => self.finish(Stop::Cancelled),
            () = tokio::time::sleep(wait) => self.phase = Phase::Model(self.call_model()),
        }
    }

    /// Starts the next model call, unless a limit stops the run: hooks, context, writes, then the call.
    async fn next_turn(&mut self) {
        let mut stop = self.limit_reached();
        if stop == Some(Stop::MaxTurns) && !self.wrapping_up && self.continued < self.inner.limits.continuations {
            self.continued += 1;
            self.request.messages.push(Message::user(CONTINUE_WORK));
            // Another limit (tokens, time) may still stop the run.
            stop = self.limit_reached();
        }
        if let Some(stop) = stop {
            if stop == Stop::MaxTurns && !self.wrapping_up {
                self.wrapping_up = true;
                self.request.messages.push(Message::user(WRAP_UP));
                self.phase = Phase::Model(self.call_model());
                return;
            }
            self.finish(stop);
            return;
        }
        self.turns += 1;
        if !self.inner.hooks.is_empty() {
            let inner = Arc::clone(&self.inner);
            let context = turn_start(&inner.hooks, self.turns, &self.ctx.cancel).await;
            self.add_context(context);
        }
        self.retried = false;
        if let Err(error) = self.manage_context(false).await {
            self.stop_on(&error);
            return;
        }
        if let Err(error) = self.persist().await {
            self.fail(&error);
            return;
        }
        self.phase = Phase::Model(self.call_model());
    }

    /// The calls of the last message are all answered: sends the results, and ends the run if a hook stopped it or the model keeps
    /// sending a failing call; otherwise the next model call comes.
    fn tools_done(&mut self, results: Vec<ContentBlock>) {
        self.request.messages.push(Message::new(Role::User, results));
        if let Some(reason) = self.halted.take() {
            self.end(Stop::Halted, Some(reason));
            return;
        }
        if self.failing.1 >= REPEATS_STOP {
            let name = self.failing.0.split('(').next().unwrap_or("").to_owned();
            self.end(
                Stop::Repeated,
                Some(format!(
                    "the model sent the same `{name}` call {} times in a row and it failed each time; stopped so it does not loop",
                    self.failing.1
                )),
            );
            return;
        }
        self.phase = Phase::Next;
    }

    /// Runs the next calls of the last message, or asks about the next one; at the end, sends the results.
    async fn tools_step(&mut self, mut calls: VecDeque<Call>, mut results: Vec<ContentBlock>) {
        // A hook stopped the run: the calls after the one it stopped are answered, not run.
        if self.halted.is_some() {
            for call in calls.drain(..) {
                self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_HALTED));
            }
        }
        if calls.is_empty() {
            self.tools_done(results);
            return;
        }
        if self.ctx.cancel.is_cancelled() {
            for call in calls {
                self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_CANCELLED));
            }
            self.request.messages.push(Message::new(Role::User, results));
            self.finish(Stop::Cancelled);
            return;
        }
        self.follow_work_dir();
        // The one place tools run: every call is checked against the policy first. A call the policy
        // asks about is taken alone: the run shows the request, then waits on the next poll.
        if let Some(Verdict::Ask(reason, each)) = calls.front().map(|call| self.verdict(call))
            && let Some(call) = calls.pop_front()
        {
            if self.authority.approver().is_some() {
                let request = approval_request(&call, reason, each);
                self.pending.push_back(AgentEvent::ApprovalRequested(request.clone()));
                self.phase = Phase::Approval(Box::new(Waiting {
                    request,
                    call,
                    calls,
                    results,
                }));
            } else {
                let reason = format!("{reason}; it needs approval, and no approver is set");
                self.deny(&mut results, call, "denied by the permission policy", reason);
                self.phase = Phase::Tools { calls, results };
            }
            return;
        }
        let inner = Arc::clone(&self.inner);
        let (mut slots, mut allowed) = (Vec::new(), Vec::new());
        // What the hooks add to the result of each call that runs, in the same order.
        let mut contexts: Vec<Vec<String>> = Vec::new();
        for call in self.next_batch(&mut calls) {
            match self.verdict(&call) {
                Verdict::Allow => {
                    let gate = before_tool(&inner.hooks, &call, &self.ctx.cancel).await;
                    if self.ctx.cancel.is_cancelled() {
                        // Cancelled while a hook was deciding: the call did not start.
                        slots.push(Slot::NotRun(call));
                    } else if let Some(reason) = gate.block {
                        if gate.halt {
                            self.halted.get_or_insert_with(|| reason.clone());
                        }
                        slots.push(Slot::Deny(call, "blocked by a hook", reason));
                    } else {
                        let mut call = call;
                        if let Some(input) = gate.input {
                            call.input = input;
                        }
                        slots.push(Slot::Run);
                        contexts.push(gate.context);
                        allowed.push(call);
                    }
                }
                // A batch holds no asked call but its first, handled above.
                Verdict::Deny(reason) | Verdict::Ask(reason, _) => {
                    slots.push(Slot::Deny(call, "denied by the permission policy", reason));
                }
            }
        }
        let infos: Vec<HookCall> = if inner.hooks.is_empty() {
            Vec::new()
        } else {
            allowed.iter().map(hook_call).collect()
        };
        let mut ran = run_batch(&inner.tools, &self.ctx, &self.span, inner.parallel_tools, allowed)
            .await
            .into_iter()
            .zip(infos_or_none(infos))
            .zip(contexts);
        for slot in slots {
            match slot {
                Slot::Run => {
                    let Some((((id, mut output), info), context)) = ran.next() else {
                        continue;
                    };
                    output
                        .content
                        .extend(context.into_iter().map(|text| ToolResultContent::Text { text }));
                    let output = after_tool(&inner.hooks, info.as_ref(), output, &self.ctx.cancel).await;
                    self.ran(&mut results, id, output);
                }
                Slot::NotRun(call) => self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_CANCELLED)),
                Slot::Deny(call, by, reason) => self.deny(&mut results, call, by, reason),
            }
        }
        self.phase = Phase::Tools { calls, results };
    }

    /// Waits for the approver's answer about `call`, raced with the cancel token, and acts on it.
    async fn approval_step(
        &mut self,
        request: ApprovalRequest,
        call: Call,
        calls: VecDeque<Call>,
        mut results: Vec<ContentBlock>,
    ) {
        let Some(approver) = self.authority.approver().cloned() else {
            // Not reached (a request is only made with an approver), but the run must still go on.
            let reason = format!("{}; it needs approval, and no approver is set", request.reason);
            self.deny(&mut results, call, "denied by the permission policy", reason);
            self.phase = Phase::Tools { calls, results };
            return;
        };
        let answer = tokio::select! {
            biased;
            () = self.ctx.cancel.cancelled() => None,
            answer = approver.approve(&request) => Some(answer),
        };
        match answer {
            None => {
                // Cancelled while waiting: neither this call nor the ones after it ran.
                self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_CANCELLED));
                for call in calls {
                    self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_CANCELLED));
                }
                self.request.messages.push(Message::new(Role::User, results));
                self.finish(Stop::Cancelled);
                return;
            }
            Some(Approval::Deny { reason }) => self.deny(&mut results, call, "denied by the user", reason),
            Some(approval) => {
                // A danger is asked every time: "always" holds for what the policy merely asks about.
                if approval == Approval::Always && !self.asks_each(&call) {
                    self.approved.insert(call.name.clone());
                }
                let inner = Arc::clone(&self.inner);
                let gate = before_tool(&inner.hooks, &call, &self.ctx.cancel).await;
                if self.ctx.cancel.is_cancelled() {
                    self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_CANCELLED));
                } else if let Some(reason) = gate.block {
                    if gate.halt {
                        self.halted.get_or_insert_with(|| reason.clone());
                    }
                    self.deny(&mut results, call, "blocked by a hook", reason);
                } else {
                    let mut call = call;
                    if let Some(input) = gate.input {
                        call.input = input;
                    }
                    let info = (!inner.hooks.is_empty()).then(|| hook_call(&call));
                    let mut ran = run_batch(&inner.tools, &self.ctx, &self.span, 1, vec![call]).await;
                    if let Some((id, mut output)) = ran.pop() {
                        output
                            .content
                            .extend(gate.context.into_iter().map(|text| ToolResultContent::Text { text }));
                        let output = after_tool(&inner.hooks, info.as_ref(), output, &self.ctx.cancel).await;
                        self.ran(&mut results, id, output);
                    }
                }
            }
        }
        self.phase = Phase::Tools { calls, results };
    }

    /// Whether the policy asks about `call` every time (a danger), whatever was approved before.
    fn asks_each(&self, call: &Call) -> bool {
        let tools = &self.inner.tools;
        let (read_only, delegates) = (tools.is_read_only(&call.name), tools.delegates(&call.name));
        self.authority.decide(&call.name, &call.input, read_only, delegates).0 == Decision::AskEach
    }

    /// What the policy says about `call`, with what the user already approved for the run.
    fn verdict(&self, call: &Call) -> Verdict {
        // A deferred tool that was not found yet is not in the model's list: a call to it is a guess, and the answer says how
        // to find it.
        if self
            .inner
            .deferred
            .as_ref()
            .is_some_and(|deferred| deferred.is_hidden(&call.name))
        {
            return Verdict::Deny(format!(
                "the tool `{}` is not loaded yet: find it with tool_search first",
                call.name
            ));
        }
        let tools = &self.inner.tools;
        let (read_only, delegates) = (tools.is_read_only(&call.name), tools.delegates(&call.name));
        match self.authority.decide(&call.name, &call.input, read_only, delegates) {
            (Decision::Allow, _) => Verdict::Allow,
            // `Always` turns an ask into an allow for this tool; a deny rule still wins.
            (Decision::Ask, _) if self.approved.contains(&call.name) => Verdict::Allow,
            (Decision::Ask, reason) => Verdict::Ask(reason, false),
            (Decision::AskEach, reason) => Verdict::Ask(reason, true),
            (_, reason) => Verdict::Deny(reason),
        }
    }

    /// Appends hook context to the last user message, the one the model is about to read.
    fn add_context(&mut self, context: Vec<String>) {
        if context.is_empty() {
            return;
        }
        let blocks = context.into_iter().map(ContentBlock::text);
        match self.request.messages.last_mut() {
            Some(message) if message.role == Role::User => message.content.extend(blocks),
            _ => self.request.messages.push(Message::new(Role::User, blocks.collect())),
        }
    }

    /// Records the output of a call that ran.
    fn ran(&mut self, results: &mut Vec<ContentBlock>, id: ToolUseId, output: ToolOutput) {
        // A call stopped by the cancellation may have done part of its work.
        let output = if output.is_error && self.ctx.cancel.is_cancelled() {
            ToolOutput::error(CANCELLED_WHILE_RUNNING)
        } else {
            output
        };
        self.answer(results, id, output);
    }

    /// Records a call that is not run: a `Denied` event, a counted denial, and a result `<by>: <reason>`.
    fn deny(&mut self, results: &mut Vec<ContentBlock>, call: Call, by: &str, reason: String) {
        self.denials += 1;
        let output = ToolOutput::error(format!("{by}: {reason}"));
        self.pending.push_back(AgentEvent::Denied {
            tool_use_id: call.id.clone(),
            name: call.name,
            reason,
        });
        self.answer(results, call.id, output);
    }

    /// The next calls to run together: consecutive read-only calls, or one call that is not.
    fn next_batch(&self, calls: &mut VecDeque<Call>) -> Vec<Call> {
        let tools = &self.inner.tools;
        let parallel = self.inner.parallel_tools > 1;
        let mut batch = Vec::new();
        while let Some(call) = calls.front() {
            let read_only = parallel && tools.is_read_only(&call.name);
            // An asked call waits for its own turn, alone.
            if !batch.is_empty() && (!read_only || matches!(self.verdict(call), Verdict::Ask(..))) {
                break;
            }
            if let Some(call) = calls.pop_front() {
                batch.push(call);
            }
            if !read_only {
                break;
            }
        }
        batch
    }

    /// Records the result of a call: an event now, a block for the next user message. A call that failed the same way
    /// as the ones just before it is counted, and from [`REPEATS_WARN`] the result asks the model to change course.
    fn answer(&mut self, results: &mut Vec<ContentBlock>, id: ToolUseId, mut output: ToolOutput) {
        if let Some(signature) = self.signatures.remove(&id) {
            if !output.is_error {
                self.failing = (String::new(), 0);
            } else if self.failing.0 == signature {
                self.failing.1 += 1;
            } else {
                self.failing = (signature, 1);
            }
            if output.is_error && self.failing.1 >= REPEATS_WARN {
                output.content.push(seshat_core_types::ToolResultContent::Text {
                    text: format!(
                        "\n\nThis exact call has now failed {} times in a row. Do not send it again unchanged: fix what \
                         the error says, try another way, or tell the user what blocks you. At {REPEATS_STOP} the turn stops.",
                        self.failing.1
                    ),
                });
            }
        }
        if let Some(cost) = output.cost {
            self.tool_cost = Some(self.tool_cost.map_or(cost, |sum| sum + cost));
        }
        self.pending.push_back(AgentEvent::Step(Event::ToolResult {
            tool_use_id: id.clone(),
            content: output.content.clone(),
            is_error: output.is_error,
        }));
        results.push(output.into_block(id));
    }

    /// What a model message leads to: the next phase, and the events to send first.
    fn message_finished(&mut self, message: Message, stop_reason: StopReason, usage: Usage) {
        // The call went through: the next one starts its retries afresh.
        self.stream_retries = 0;
        self.spend(usage);
        // Not every provider reports usage: a zero figure leaves the next call estimated as a whole.
        let reported = usage.total_input_tokens().saturating_add(usage.output_tokens);
        self.reported = (reported > 0).then_some((reported, self.request.messages.len() + 1));
        if let Some(span) = self.model_span.take() {
            span.record("stop_reason", tracing::field::debug(stop_reason));
            span.record("input_tokens", usage.total_input_tokens());
            span.record("output_tokens", usage.output_tokens);
        }
        let calls: VecDeque<Call> = message
            .tool_uses()
            .map(|call| Call {
                id: call.id.clone(),
                name: call.name.to_owned(),
                input: call.input.clone(),
            })
            .collect();
        for call in &calls {
            self.signatures
                .insert(call.id.clone(), format!("{}({})", call.name, call.input));
        }
        self.pending.push_back(AgentEvent::Step(Event::MessageFinished {
            message: message.clone(),
            stop_reason,
            usage,
        }));
        self.request.messages.push(message);

        if calls.is_empty() {
            match stop_reason {
                // The answer was cut: say where to resume, and call again, a few times (the Go loop does the same).
                StopReason::MaxTokens if self.recoveries < self.inner.limits.output_recoveries => {
                    self.recoveries += 1;
                    self.request.messages.push(Message::user(RESUME_AFTER_CUT));
                    self.phase = Phase::Next;
                }
                StopReason::MaxTokens => self.finish(Stop::OutputLimit),
                StopReason::Refusal => self.finish(Stop::Refused),
                _ if self.wrapping_up => self.finish(Stop::MaxTurns),
                _ if !self.inner.hooks.is_empty() => self.phase = Phase::Ending,
                _ => self.finish(Stop::Finished),
            }
            return;
        }
        if self.wrapping_up {
            // It was told there are no tools: a call it sends anyway is not run, and the run ends here.
            let mut results = Vec::with_capacity(calls.len());
            for call in calls {
                self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_LIMIT));
            }
            self.request.messages.push(Message::new(Role::User, results));
            self.finish(Stop::MaxTurns);
            return;
        }
        if self.over_budget() {
            // The calls are not run, but each still gets its result, so the transcript stays valid.
            let mut results = Vec::with_capacity(calls.len());
            for call in calls {
                self.answer(&mut results, call.id, ToolOutput::error(NOT_RUN_BUDGET));
            }
            self.request.messages.push(Message::new(Role::User, results));
            self.finish(Stop::TokenBudget);
            return;
        }
        let results = Vec::with_capacity(calls.len());
        self.phase = Phase::Tools { calls, results };
    }

    /// Starts a model call, under its own span.
    /// The estimated tokens of the request about to be sent (see [`AgentEvent::ModelCall`]).
    fn estimated_request(&self) -> u64 {
        match self.reported {
            Some((tokens, covered)) if covered <= self.request.messages.len() => self.request.messages[covered..]
                .iter()
                .map(estimate_tokens)
                .fold(tokens, u64::saturating_add),
            _ => estimate_request(&self.request),
        }
    }

    fn call_model(&mut self) -> EventStream {
        // Deferred tools: the request lists the ones loaded so far, so a tool found in the middle of a run is in this call.
        if let Some(deferred) = &self.inner.deferred {
            self.request.tools = self
                .inner
                .tools
                .specs()
                .iter()
                .filter(|spec| !deferred.is_hidden(&spec.name))
                .cloned()
                .collect();
        }
        if self.wrapping_up {
            self.request.tools.clear();
        }
        let estimated_tokens = self.estimated_request();
        self.pending.push_back(AgentEvent::ModelCall { estimated_tokens });
        self.model_span = Some(tracing::info_span!(
            parent: &self.span,
            "seshat.model.call",
            turn = self.turns,
            stop_reason = tracing::field::Empty,
            input_tokens = tracing::field::Empty,
            output_tokens = tracing::field::Empty,
            error = tracing::field::Empty,
        ));
        let model = match &self.inner.fallback {
            Some((fallback, _)) if self.fell_back => fallback,
            _ => &self.inner.model,
        };
        model.stream(&self.request, self.ctx.cancel.clone())
    }

    /// Counts `usage` in the run and in the budgets of the runs above it.
    fn spend(&mut self, usage: Usage) {
        self.usage += usage;
        self.authority.spend(usage.total_tokens());
    }

    /// Whether this run, or one above it, spent its token budget.
    fn over_budget(&self) -> bool {
        self.authority.over_budget()
    }

    fn limit_reached(&self) -> Option<Stop> {
        let limits = &self.inner.limits;
        if self.ctx.cancel.is_cancelled() {
            return Some(Stop::Cancelled);
        }
        if self.turns >= limits.max_turns.saturating_mul(self.continued + 1) {
            return Some(Stop::MaxTurns);
        }
        if self.over_budget() {
            return Some(Stop::TokenBudget);
        }
        // The earliest deadline of the chain: this run's, or one of a run above it.
        if self.authority.past_deadline() {
            return Some(Stop::TimeLimit);
        }
        None
    }

    /// Ends the run on a model failure: an outcome with the error, not a stream error.
    /// Ends the run on `error`: a cancellation is an outcome of its own, anything else a failure.
    fn stop_on(&mut self, error: &Error) {
        if error.kind() == ErrorKind::Cancelled {
            self.finish(Stop::Cancelled);
        } else {
            self.fail(error);
        }
    }

    /// Keeps the request within the context policy: old tool results trimmed first, then the older part summarized.
    /// `force` works even under the threshold (after the model said the request was too long).
    async fn manage_context(&mut self, force: bool) -> seshat_core_types::Result<()> {
        let inner = Arc::clone(&self.inner);
        let Some(policy) = inner.context.as_ref() else {
            return Ok(());
        };
        let before = estimate_request(&self.request);
        if !force && before <= policy.threshold() {
            return Ok(());
        }
        if !force {
            let hard_limit = policy.budget / 100 * HARD_LIMIT_PERCENT;
            // The instructions and the tools alone are over the limit: no compaction can bring a request under it, and each one
            // would only wear the conversation down (a real run under a 16,000-token budget lost its task that way).
            if self.fixed_overhead() >= hard_limit {
                return Ok(());
            }
            // The last compaction left the request over the threshold or hardly smaller: not again at once, unless the request is
            // close to what the model can take.
            if self.compact_rest > 0 && before <= hard_limit {
                self.compact_rest -= 1;
                return Ok(());
            }
        }
        let keep_from = self.request.messages.len().saturating_sub(policy.keep_recent);
        let mut trimmed = trim_tool_results(&mut self.request.messages, keep_from, policy.trimmed_result_chars);
        // One result bigger than about a quarter of the budget is cut even among the recent messages: a real run under a 40,000-token
        // budget reached 155,000 tokens because a few pages came back whole.
        let single_cap = usize::try_from(policy.budget)
            .unwrap_or(usize::MAX)
            .max(policy.trimmed_result_chars);
        trimmed += trim_tool_results(&mut self.request.messages, usize::MAX, single_cap);
        let mut summarized = 0;
        if (force || estimate_request(&self.request) > policy.threshold())
            && self.summary_failures < MAX_SUMMARY_FAILURES
            && let Some(cut) = cut_point(&self.request.messages, policy.keep_recent)
        {
            let model = policy.summary_model.clone().unwrap_or_else(|| Arc::clone(&inner.model));
            // A summary that cannot be written never ends the run: it is counted, and the conversation goes on as it is (below,
            // shrunk without a model if it no longer fits). Only a cancel stops here.
            match summarize(&model, &self.request.messages[..cut], policy, &self.ctx.cancel).await {
                Ok((summary, usage)) => {
                    self.spend(usage);
                    let pinned = pinned_request(&self.request.messages[..cut]);
                    let stand_in = summary_message(&summary, pinned.as_deref());
                    self.summary_failures = 0;
                    // A summary no smaller than what it replaces (a short part, and the request kept word for word beside it) only
                    // makes the conversation longer: it is not put in.
                    let replaced: u64 = self.request.messages[..cut].iter().map(estimate_tokens).sum();
                    if estimate_tokens(&stand_in) < replaced {
                        self.replace_prefix(cut, stand_in);
                        summarized = cut;
                    } else {
                        self.compact_rest = COMPACT_REST_TURNS;
                    }
                }
                Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error),
                Err(error) => {
                    self.summary_failures += 1;
                    tracing::warn!(
                        failures = self.summary_failures,
                        error = %error,
                        "the summary of the earlier conversation failed; the run goes on without it"
                    );
                }
            }
        }
        // No summary, and the request does not fit (or the model said so): shrink it without a model.
        let hard_limit = policy.budget / 100 * HARD_LIMIT_PERCENT;
        if summarized == 0 && (force || estimate_request(&self.request) > hard_limit) {
            let target = if force { before / 2 } else { policy.budget / 2 };
            let overhead = self.fixed_overhead();
            let plan = emergency_plan(&mut self.request.messages, overhead, target, policy.keep_recent);
            trimmed += plan.trimmed;
            if let Some(cut) = plan.cut {
                let pinned = pinned_request(&self.request.messages[..cut]);
                self.replace_prefix(cut, emergency_message(pinned.as_deref()));
                summarized = cut;
            }
        }
        if trimmed == 0 && summarized == 0 {
            return Ok(());
        }
        // The messages the last reported size covered are not the request any more: the next call is estimated whole.
        self.reported = None;
        let after = estimate_request(&self.request);
        // Still over the threshold, or hardly smaller: the room is not in the conversation (the instructions and the tools fill the
        // budget), and the next turns would take the same loss again.
        if after > policy.threshold() || after.saturating_mul(100) >= before.saturating_mul(COMPACT_NO_GAIN_PERCENT) {
            self.compact_rest = COMPACT_REST_TURNS;
        }
        self.pending.push_back(AgentEvent::Compacted {
            trimmed,
            summarized,
            tokens_before: before,
            tokens_after: after,
        });
        // The session holds what the model will read from now on.
        if let Some(link) = self.link.as_mut() {
            link.session.archived.append(&mut self.archive);
            link.store
                .rewrite_transcript(&link.session.id, &self.request.messages, &link.session.archived)
                .await?;
            link.persisted = self.request.messages.len();
        }
        self.keep_approvals().await
    }

    /// The calls from here work where the run's directory is now: a tool of the last batch may have moved it (`enter_worktree`).
    fn follow_work_dir(&mut self) {
        self.ctx.working_dir = self.work_dir.get();
    }

    /// The size of the request without its messages: the instructions and the tools, which no compaction can reduce.
    fn fixed_overhead(&mut self) -> u64 {
        let messages = std::mem::take(&mut self.request.messages);
        let overhead = estimate_request(&self.request);
        self.request.messages = messages;
        overhead
    }

    /// Replaces `messages[..cut]` by `stand_in`: the summary, or the marker of a part dropped without one. The messages of the
    /// run folded with them are gone from its outcome.
    fn replace_prefix(&mut self, cut: usize, stand_in: Message) {
        // What goes is kept for the session (the person still reads it); a summary or a marker of an earlier compaction is not.
        if self.link.is_some() {
            self.archive.extend(
                self.request.messages[..cut]
                    .iter()
                    .filter(|message| !is_stand_in(message))
                    .cloned(),
            );
        }
        let tail = self.request.messages.split_off(cut);
        self.request.messages = Vec::with_capacity(tail.len() + 1);
        self.request.messages.push(stand_in);
        self.request.messages.extend(tail);
        self.history_len = if self.history_len >= cut {
            self.history_len - cut + 1
        } else {
            1
        };
    }

    fn fail(&mut self, error: &Error) {
        // A model call cut by the failure says so on its span.
        if let Some(span) = self.model_span.take() {
            span.record("error", tracing::field::display(error.kind()));
        }
        self.end(Stop::Failed(error.kind()), Some(error.message().to_owned()));
    }

    fn finish(&mut self, stop: Stop) {
        self.end(stop, None);
    }

    fn end(&mut self, stop: Stop, error: Option<String>) {
        // A run cut short, by the person or by an error, tells the model so in the transcript, so that "continue" resumes the work
        // instead of starting it again (the Go runtime does the same). Nothing is said when the run added nothing.
        if let Some(note) = interrupted_note(stop, error.as_deref())
            && self.request.messages.len() > self.history_len
        {
            push_note(&mut self.request.messages, note);
        }
        let outcome = AgentOutcome {
            messages: self.request.messages[self.history_len..].to_vec(),
            stop,
            usage: self.usage,
            turns: self.turns,
            error,
            denials: self.denials,
            cost: match (self.inner.price.map(|price| price.cost(&self.usage)), self.tool_cost) {
                (Some(own), Some(tools)) => Some(own + tools),
                (own, tools) => own.or(tools),
            },
        };
        let span = &self.span;
        span.record("turns", self.turns);
        span.record("stop", tracing::field::debug(stop));
        span.record("input_tokens", self.usage.total_input_tokens());
        span.record("output_tokens", self.usage.output_tokens);
        if let Some(cost) = outcome.cost {
            span.record("cost_usd", cost.usd());
        }
        if self.link.is_some() {
            self.closing = Some(outcome);
            self.phase = Phase::Closing;
        } else {
            self.pending.push_back(AgentEvent::Done(outcome));
            self.phase = Phase::Over;
        }
    }

    /// Writes the messages the store does not hold yet.
    async fn persist(&mut self) -> seshat_core_types::Result<()> {
        match self.link.as_mut() {
            Some(link) => persist(link, &self.request.messages).await,
            None => Ok(()),
        }
    }

    /// Writes the approvals for the session that the store does not hold yet.
    async fn keep_approvals(&mut self) -> seshat_core_types::Result<()> {
        let Some(link) = self.link.as_mut() else { return Ok(()) };
        let new: BTreeSet<String> = self
            .approved
            .iter()
            .filter(|tool| !link.session.approved_tools.contains(*tool))
            .cloned()
            .collect();
        if !new.is_empty() {
            link.store.approve(&link.session.id, &new).await?;
            link.session.approved_tools.extend(new);
        }
        Ok(())
    }

    /// At the end of a run: the last messages, then the new approvals.
    async fn close_session(&mut self) -> seshat_core_types::Result<()> {
        self.persist().await?;
        self.keep_approvals().await
    }
}

/// Runs a batch, at most `parallel` calls at a time, and returns the outputs in the calls' order. It takes the parts
/// it needs rather than the run, which holds the model stream (not `Sync`), so the run's future stays `Send`.
async fn run_batch(
    tools: &ToolRegistry,
    ctx: &ToolContext,
    run: &tracing::Span,
    parallel: usize,
    batch: Vec<Call>,
) -> Vec<(ToolUseId, ToolOutput)> {
    stream::iter(batch.into_iter().map(|call| async move {
        // The name only: a tool's input and output may hold secrets.
        let span =
            tracing::info_span!(parent: run, "seshat.tool.call", tool = %call.name, is_error = tracing::field::Empty);
        // Each call knows its own id: a tool that reports as it goes (a sub-agent) names the call with it.
        let ctx = ctx.clone().with_extension(CallId(call.id.clone()));
        let output = tools.call(&call.name, call.input, &ctx).instrument(span.clone()).await;
        span.record("is_error", output.is_error);
        (call.id, output)
    }))
    .buffered(parallel.max(1))
    .collect()
    .await
}

/// The next item of the model stream, or a cancellation error as soon as `cancel` fires, even from a model that
/// ignores its token.
async fn next_or_cancelled(
    model: &mut EventStream,
    cancel: &CancellationToken,
) -> Option<seshat_core_types::Result<Event>> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Some(Err(Error::cancelled())),
        item = model.next() => item,
    }
}

/// The call as hooks see it.
fn hook_call(call: &Call) -> HookCall {
    HookCall {
        tool_use_id: call.id.clone(),
        name: call.name.clone(),
        input: call.input.clone(),
    }
}

/// One entry per output of a batch: the hook view of its call, or `None` when there are no hooks to give it to.
fn infos_or_none(infos: Vec<HookCall>) -> impl Iterator<Item = Option<HookCall>> {
    infos.into_iter().map(Some).chain(std::iter::repeat_with(|| None))
}

/// Waits for `future` unless `cancel` fires first, in which case `fallback` is returned: host code never holds a
/// cancelled run.
async fn or_cancelled<T>(future: impl Future<Output = T>, cancel: &CancellationToken, fallback: T) -> T {
    tokio::select! {
        biased;
        () = cancel.cancelled() => fallback,
        value = future => value,
    }
}

/// What the hooks decided about a call before it runs.
#[derive(Default)]
struct Gate {
    /// The first hook that blocked it, and its reason; the call does not run.
    block: Option<String>,
    /// That hook asked for the run to stop.
    halt: bool,
    /// The arguments to run it with, when a hook changed them.
    input: Option<serde_json::Value>,
    /// What the hooks add to its result.
    context: Vec<String>,
}

/// Asks the hooks in order about `call`: the first to block or halt decides; the changes of the others chain (a hook sees the
/// arguments the one before it left) and their context is kept.
async fn before_tool(hooks: &[Arc<dyn Hook>], call: &Call, cancel: &CancellationToken) -> Gate {
    let mut gate = Gate::default();
    if hooks.is_empty() {
        return gate;
    }
    let mut seen = hook_call(call);
    for hook in hooks {
        match or_cancelled(hook.before_tool(&seen), cancel, BeforeTool::Continue).await {
            BeforeTool::Block { reason } => {
                gate.block = Some(reason);
                return gate;
            }
            BeforeTool::Halt { reason } => {
                gate.block = Some(reason);
                gate.halt = true;
                return gate;
            }
            BeforeTool::Modify { input, context } => {
                if let Some(input) = input {
                    seen.input.clone_from(&input);
                    gate.input = Some(input);
                }
                gate.context.extend(context);
            }
            _ => {}
        }
    }
    gate
}

/// `output` with the context the hooks add, each as one more text part.
async fn after_tool(
    hooks: &[Arc<dyn Hook>],
    call: Option<&HookCall>,
    mut output: ToolOutput,
    cancel: &CancellationToken,
) -> ToolOutput {
    let Some(call) = call else { return output };
    for hook in hooks {
        if let AfterTool::AddContext(text) =
            or_cancelled(hook.after_tool(call, &output), cancel, AfterTool::Continue).await
        {
            output.content.push(ToolResultContent::Text { text });
        }
    }
    output
}

/// The context the hooks add before model call number `turn`.
async fn turn_start(hooks: &[Arc<dyn Hook>], turn: u32, cancel: &CancellationToken) -> Vec<String> {
    let mut context = Vec::new();
    for hook in hooks {
        if let TurnStart::AddContext(text) = or_cancelled(hook.turn_start(turn), cancel, TurnStart::Continue).await {
            context.push(text);
        }
    }
    context
}

/// What the hooks want sent to the model when it ended its turn; empty when the run is done.
async fn turn_end(hooks: &[Arc<dyn Hook>], message: &Message, cancel: &CancellationToken) -> Vec<String> {
    let mut resume = Vec::new();
    for hook in hooks {
        if let TurnEnd::Resume(text) = or_cancelled(hook.turn_end(message), cancel, TurnEnd::Done).await {
            resume.push(text);
        }
    }
    resume
}

/// Appends to the session what `messages` holds beyond what it already stored.
async fn persist(link: &mut SessionLink, messages: &[Message]) -> seshat_core_types::Result<()> {
    let new = &messages[link.persisted.min(messages.len())..];
    if !new.is_empty() {
        link.store.append(&link.session.id, new).await?;
        link.persisted = messages.len();
    }
    Ok(())
}
