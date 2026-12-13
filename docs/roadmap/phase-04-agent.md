## Phase 4 — Agent (`seshat-agent`)

### [x] 4.1 The loop (2026-11-12)
`Agent` builder (model, instructions, tools, limits) and `run` / `stream`: call the model, run the tool calls it asks
for, send results back, repeat until the model stops or a limit is reached (turns, tokens, time).
- **Look:** Go `internal/engine/loop.go`.
- **Exit:** scripted scenarios: no tool, one tool, several tools, a failing tool, the turn limit.
- **Design:**
  - New crate `seshat-agent` (core, model, tools).
  - `Agent::builder()`: `model(impl Model)` or `shared_model(Arc<dyn Model>)` (required), `instructions`, `tools`
    (a `ToolRegistry`), `options` (`ModelOptions`), `limits`, `working_dir` (default `.`); `build()` fails with
    `InvalidInput` without a model. `Agent` is cheap to clone and shared across tasks (`Arc` inside).
  - `Limits { max_turns: 50, max_tokens: None, max_duration: None }` (`#[non_exhaustive]`, `Default`). A turn is one
    model call. Turns and time are checked before each model call; tokens (all of `Usage`, summed) after each one.
  - `agent.stream(history, cancel) -> AgentStream`, a `Stream<Item = Result<AgentEvent>>`. `history` is the
    conversation so far, ending with the user's message (sessions come in phase 6); an empty history is an
    `InvalidInput` error. `AgentEvent` (`#[non_exhaustive]`): `Step(Event)`, every model and tool event as it
    happens (`Event::ToolResult` after each call), then `Done(AgentOutcome)` once.
    `AgentOutcome { messages, stop, usage, turns }`: the messages this run added (assistant messages and the user
    messages carrying tool results), why it stopped, the summed usage and the number of model calls.
  - `Stop` (`#[non_exhaustive]`): `Finished` (the model ended its turn, or met a stop sequence), `MaxTurns`,
    `TokenBudget`, `TimeLimit`, `OutputLimit` (the model hit its output cap without calling a tool), `Refused`.
  - The loop: build the request once (instructions, tool specs, options, history) and append to it, so a turn never
    copies the conversation; call the model and forward its events; when its message has tool calls, run them in
    order through the registry with a `ToolContext` (working directory, the run's cancel token), forward each result,
    append one user message with all the results, and call the model again; without tool calls, stop with the cause
    the stop reason gives. When the token budget is spent on a message that asks for tools, the calls are not run:
    each gets an error result saying so, so the transcript stays valid (one result per call), and the run stops.
  - `agent.run(history, cancel) -> Result<AgentOutcome>` collects the stream.
  - Errors: a model error ends the stream with that error (4.3 makes errors events and keeps the partial run);
    cancellation reaches the model and the tools through the token. Parallel read-only tools are 4.2.
  - Time is `tokio::time`, so tests drive the time limit with paused time.

### [x] 4.2 Tool execution policy (2026-11-12)
Read-only tools in parallel, others in order; every tool call gets exactly one result (call/result pairing), including on
error and cancellation.
- **Look:** Go `internal/engine/interrupted_turn.go` (`repairUnansweredToolCalls`).
- **Exit:** tests: interrupted turns leave a valid transcript; a cancelled call is reported with an unknown outcome.
- **Design:**
  - `Tool::read_only(&self) -> bool` (default `false`), with the same method on `TypedTool` that `Typed` forwards. The
    tool says it changes nothing; `read_file`, `list_dir`, `glob` and `grep` say so. The shell does not.
  - Execution: the calls of one message are cut into batches in order: consecutive read-only calls form one batch run
    concurrently (at most `AgentBuilder::parallel_tools`, default 8, in flight; 1 makes everything sequential); any
    other call is a batch of its own. A batch starts when the one before it has ended, and results keep the calls'
    order, in events and in the transcript. No task is spawned: the calls are futures polled by the run.
  - Cancellation is an outcome, not an error: `Stop::Cancelled`, with the transcript so far. Cancelled while tools
    run: a call that had started gets `cancelled while running: it may have done part of its work; check its effects
    before running it again` (its outcome is unknown, it is never retried by itself); a call not started gets `not
    run: the run was cancelled`. Cancelled during a model call: the partial message is dropped (4.3 decides what to
    keep), so the transcript ends on the last complete step. Cancelled before a model call: the run stops there.
  - `repair_transcript(messages) -> Vec<Message>`, public and applied to every history a run receives: after an
    assistant message with tool calls, every call must have a result in the user messages that follow; a missing one
    gets `interrupted before it returned a result: it may or may not have run; check the current state before running it
    again` (the wording of the Go runtime: nobody knows whether it ran), put first in the next user message (or in a
    new user message). A result that answers no call is removed (providers reject it), and so is a user message left
    empty. A valid history comes back unchanged.
  - `futures-util` gets its `std` feature in `seshat-agent` (ordered concurrency).

### [x] 4.3 Cancellation and errors (2026-11-12)
Cancel at any point stops the model stream and running tools promptly; provider errors are classified (retryable,
auth, context too long, refused) and surfaced as events.
- **Exit:** tests for each case; a measured upper bound on stop time with the scripted model.
- **Design:**
  - `seshat_core::ErrorKind` gains `Auth` (401, 403: a missing or refused key), `ContextTooLong` (the request is
    longer than the model's window), `Unavailable` (rate limited, overloaded, a 5xx, a timeout or a connection
    failure, once the provider's own retries are spent) and `Refused` (the provider blocked the request, for example a
    content policy). `Error::is_retryable()` is true for `Unavailable` only. `Provider` stays for the rest (a malformed
    stream, a request the provider rejects for another reason).
  - The HTTP layer classifies: by status first (401/403, 408/429/5xx/529, 413), then by message for a 400, since
    providers give no common code for an oversized prompt: the phrases the Go runtime matches (`context length`,
    `maximum context`, `context window`, `too many tokens`, `prompt is too long`, `request too large`...), and
    `content policy`, `content_filter`, `safety` for refusals. Error events inside a stream are classified the same
    way, with their `type` or `code` first (`overloaded_error`, `rate_limit_error`, `authentication_error`,
    `context_length_exceeded`).
  - The agent: a model error no longer ends the stream with `Err`. The run ends with `Stop::Failed(ErrorKind)` and
    `AgentOutcome::error` (the message), and the transcript so far, valid: the failed call's partial message is
    dropped, like a cancelled one. Its deltas were streamed live; the transcript keeps only complete messages, so the
    next turn never builds on a cut answer. Only an empty history is still an `Err` (a caller mistake, before a run).
  - The loop races the cancel token against the model stream itself, so a `Model` that ignores its token still
    stops at once; tools were already raced by the registry.
  - Measured: the time from `cancel()` to `Done(Cancelled)`, in real time, during a model call and during a tool
    that ignores its token, recorded in the journal.

### [x] 4.4 First example and measurements (2026-11-13)
`examples/agent.rs`: a coding helper with file tools against a real provider (opt-in). Measure start time, memory at
rest and during a run, overhead per event; record the numbers here.
- **Exit:** example runs; numbers recorded.
- **Design:**
  - `crates/seshat-agent/examples/agent.rs`: a coding helper with the file tools and `grep` (no shell before phase 5's
    permissions). The provider comes from `SESHAT_PROVIDER` (`openai`, `anthropic`, or `scripted` for a run without
    network: a scripted model lists the directory and answers, a smoke test of the whole path with real tools),
    `SESHAT_BASE_URL`, `SESHAT_API_KEY`, `SESHAT_MODEL`; the task is the command line; it works in
    `SESHAT_WORKDIR` (default: the current directory). Text streams to stdout, tool calls and results to stderr,
    Ctrl-C cancels the run, and a summary (stop, turns, usage, time) ends it.
  - `crates/seshat-agent/examples/measure.rs`, offline, run in release: time to build an agent with the file tools,
    memory (resident set) at rest and after runs, the cost per streamed event through the agent compared with the bare
    model stream (100 000 text deltas), and the cost per tool call (1000 turns each calling a trivial tool).
  - Dev dependencies: `memory-stats` 1 (the resident set on Windows, Linux and macOS, without `unsafe` here), tokio
    `signal` and `rt-multi-thread`, the `openai`, `anthropic`, `fs` and `search` features.
  - The step is ticked only when the example has run against a real provider: there is no local model on the
    development machine, so that run is the owner's.
- **Numbers** (2026-11-12, `measure` in release, Windows, three runs, the spread given):
  - Resident memory: 5.0 MiB at start, 5.5 MiB with one agent built and run, 5.7 MiB after 100 000 streamed events,
    5.8 MiB after a 1000-turn run with a tool call per turn (2001 messages).
  - Building an agent with the five file tools (schemas generated): 160-280 µs; its first one-turn run: 110-205 µs.
  - Cost per event: 121-138 ns for the bare scripted stream, 305-371 ns through the agent, so about 180-235 ns added
    by the agent per event.
  - One turn with a tool call (model message, tool call through the registry, results message): 6-11 µs.
  - Real provider (2026-11-13, z.ai, `glm-5.3`, debug build): asked which tools `seshat-tools` offers, the agent
    listed, globbed and read two files (read-only calls two at a time) and answered correctly: 3 model calls,
    5,197 tokens in, 255 out, 14.1 s.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 4.4 (part) | `examples/agent.rs` (file tools and `grep`; `openai`, `anthropic` or `scripted`; Ctrl-C cancels) and `examples/measure.rs`; numbers above. The `scripted` smoke run works end to end (a real `list_dir` call, the answer, the summary). The first tool measurement showed 562 µs per turn and 547 MiB: `ScriptedModel` keeps a copy of every request, which grows with the square of the turns. The measurement now uses a model that keeps nothing (6-11 µs, 5.8 MiB); worth knowing before writing long scripted tests. Not ticked: the example has not run against a real provider. |
| 2026-11-12 | 4.3 | `ErrorKind::{Auth, ContextTooLong, Unavailable, Refused}` and `Error::is_retryable`; the HTTP layer classifies statuses, error codes and messages (14 cases in a unit test, a 401 and a context-length 400 over HTTP); `Stop::Failed(ErrorKind)` and `AgentOutcome::error`; the loop races the cancel token against the model stream. Four existing tests changed on purpose: overloaded errors, a refused connection and an idle timeout were `Provider` and are now `Unavailable`, and the 4.1 error test now expects an outcome. Measured stop time from `cancel()` to `Done(Cancelled)`, real time, debug build, Windows, worst of 20 runs: 83 µs during a model call, 202 µs during a tool that ignores its token, 163 µs during a model that ignores its token (the test bounds it at 100 ms). Checked: without the loop's own race, the deaf-model test fails at its 5 s timeout. 156 tests with the standard harness. |
| 2026-11-12 | 4.2 | `Tool::read_only` / `TypedTool::read_only` (`read_file`, `list_dir`, `glob`, `grep` say true) and `ToolRegistry::is_read_only`; `AgentBuilder::parallel_tools` (8); `Stop::Cancelled`; `repair_transcript` and its texts (`INTERRUPTED`, `CANCELLED_WHILE_RUNNING`, `NOT_RUN_CANCELLED`, `NOT_RUN_BUDGET`). 9 tests with paused time: overlap and order measured from tool logs (3 s for `r1 r2 | w | r3`, 4 s with `parallel_tools(1)`), cancellation while tools run, during a model call and before the start, and repair cases. Checked that they can fail: with batches of one, the overlap and cancel tests fail. Same lesson as 2.3: the batch runner takes the registry and the context, not the run, because the run holds the model stream, which is not `Sync`. The repaired history is what the model gets; `AgentOutcome::messages` holds only what the run added, so a caller keeps its transcript valid by repairing it with the same function (sessions, phase 6, will do it). 149 tests with the standard harness. |
| 2026-11-12 | 4.1 | New crate `seshat-agent`: `Agent`, `AgentBuilder`, `Limits` (with `with_` setters, since `#[non_exhaustive]` forbids struct literals outside the crate, which a test showed), `AgentEvent`, `AgentOutcome`, `Stop`, `AgentStream`. The request is built once and appended to. 10 scripted scenarios: no tool, one tool, several tools answered in order, failing and unknown tools and bad arguments reported to the model, the turn limit, a spent token budget (calls answered as not run), the time limit with paused time, stop reasons, errors, one agent on several tasks; every scenario checks that each call has exactly one result in the next message. Checked that the turn-limit test fails on an off-by-one. 138 tests with the standard harness. |
| 2026-11-13 | 4.4 (real run) | The example ran against z.ai (`glm-5.3`, OpenAI-compatible endpoint, the key as `Bearer`): 3 model calls, 5,197 tokens in, 255 out, 14.1 s, a correct answer from the files it read. A 240 s `timeout` around `cargo run` first killed the compiler (exit 124): build first, then run the binary. The build showed helpers of `seshat-model` unused when only some provider features are on (`with_header` without `codex`, `url` and `stream_error` with `codex` alone): `cargo xtask check` builds all features only, so it could not see them; now gated on their features and checked one feature at a time. |
