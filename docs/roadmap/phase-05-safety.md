## Phase 5 — Safety

### [x] 5.1 Permissions (2026-11-12)
A policy per tool and argument pattern: allow, ask, deny. Modes (read-only, ask for writes, auto). A denied call returns
a tool error the model can read.
- **Look:** Go `internal/permissions` (engine.go, denialTracking.go).
- **Exit:** tests: deny holds for every tool and every path that runs a tool.
- **Design:**
  - Module `seshat_agent::permissions`: `Policy::new(Mode)` with `allow`, `ask` and `deny`, each taking a rule written
    as a tool name (`"write_file"`, `"*"` for every tool) or a name and a pattern (`"bash(git *)"`,
    `"write_file(secrets/*)"`). `*` in a pattern matches anything, `/` included. `Policy::decide(name, input,
    read_only) -> (Decision, reason)`, `Decision` is `Allow`, `Ask` or `Deny`.
  - Order: a matching deny rule wins, then an ask rule, then an allow rule, then the mode. `Mode::ReadOnly`: read-only
    tools are allowed, the others denied; `Mode::AskForWrites` (the default): read-only allowed, the others asked;
    `Mode::Auto`: everything allowed. "Read-only" is the tool's own `read_only()`.
  - The subject a pattern is matched against: the call's `command`, `path`, `pattern` or `url` argument, the first
    present, else its compact JSON. A `path` is normalized first (`\` to `/`, `.` and `..` resolved as text), so
    `./secrets/../secrets/k` cannot slip past `write_file(secrets/*)`. A `command` is also cut at `;`, `&`, `|` and
    line ends: a deny rule matching any part denies it; an allow rule allows it only if it matches every part and
    the command holds no `$(`, backtick or redirection, so `git status; rm -rf x` is not allowed by `bash(git *)`.
    A guard against mistakes and model drift, not a sandbox (phase 9).
  - The agent checks every call at the one place it runs tools, before it runs. A denied call is not run and gets the
    error result `denied by the permission policy: <reason>`; an `AgentEvent::Denied { tool_use_id, name, reason }`
    tells the host; `AgentOutcome::denials` counts them. Until 5.2 brings an approver, `Ask` is denied with the reason
    `needs approval, and no approver is set`.
  - `AgentBuilder::permissions(Policy)`; the default is `Mode::AskForWrites` with no rule, so an agent is safe by
    default. Tests and examples that run writing tools freely say `Policy::auto()`.

### [x] 5.2 Human approval (2026-11-12)
"Ask" pauses the run and emits an approval request event; the host answers through an injected `Approver`
(approve once, approve for the session, deny with a reason).
- **Exit:** tests with a scripted approver; a run waiting for approval can be cancelled.
- **Design:**
  - Module `seshat_agent::approval`: `trait Approver: Send + Sync { fn approve<'a>(&'a self, request: &'a
    ApprovalRequest) -> ApprovalFuture<'a>; }` (a boxed future, so the trait is object-safe).
    `ApprovalRequest { tool_use_id, name, input, reason }`; `Approval` (`#[non_exhaustive]`): `Once`, `Always` (this
    tool for the rest of the run; sessions, phase 6, will keep it for the session) and `Deny { reason }`.
  - Two approvers come with it: `ScriptedApprover::new(answers)` (gives its answers in order, records the requests,
    denies once it runs out) for tests, and `ChannelApprover`, built with `approval_channel(capacity)`, for hosts:
    the host receives each `PendingApproval` (the request and `approve()`, `approve_always()`, `deny(reason)`); a
    pending approval dropped without an answer, or a closed channel, denies.
  - The loop: a call the policy asks about is taken alone, out of any batch. With an approver, the run emits
    `AgentEvent::ApprovalRequested(request)` and only on the next poll waits for the answer, so the host sees the
    request before the run waits; the wait is raced with the cancel token. `Once` runs the call, `Always` also
    remembers the tool for the run (a deny rule still wins: only `Ask` becomes `Allow`), `Deny` gives the result
    `denied by the user: <reason>`, a `Denied` event and a counted denial. Cancelled while waiting: the call is not
    run (`not run: the run was cancelled`), nor are the calls after it, and the run stops with `Stop::Cancelled`.
    Without an approver, `Ask` is denied as in 5.1.
  - `AgentBuilder::approver(impl Approver)` and `shared_approver(Arc<dyn Approver>)`.
  - New: tokio's `sync` feature (the channel approver's queue and answers).

### [x] 5.3 Hooks (2026-11-12)
Before and after tool calls, at turn start and end; a hook can block a call or add context.
- **Look:** Go `internal/permissions/hooks.go`, `internal/engine/stop_hooks.go`.
- **Exit:** tests.
- **Design:**
  - Module `seshat_agent::hooks`: `trait Hook: Send + Sync` with four methods, each with a default that does nothing,
    each returning a boxed future: `before_tool(&HookCall) -> BeforeTool` (`Continue` or `Block { reason }`),
    `after_tool(&HookCall, &ToolOutput) -> AfterTool` (`Continue` or `AddContext(text)`), `turn_start(turn) ->
    TurnStart` (`Continue` or `AddContext(text)`), `turn_end(&Message) -> TurnEnd` (`Done` or `Resume(text)`).
    `HookCall { tool_use_id, name, input }`.
  - Where they run: `before_tool` on a call the policy (and the approver) let through, just before it runs; the first
    `Block` wins, and the call is answered `blocked by a hook: <reason>` with a `Denied` event and a counted denial, as
    a policy denial. `after_tool` on its output; each added context becomes one more text part of the result, so the
    model reads it with the output. `turn_start` before each model call; added context is appended as a text block to
    the last user message the model is about to read (it stays in the transcript). `turn_end` when the model ended its
    turn without calling a tool: `Resume(text)` sends `text` as a user message and calls the model again (the Go
    runtime's stop hooks: "the tests still fail, go on"); the turn limit still bounds it.
  - Several hooks run in the order they were added; contexts are joined in that order. Hooks are host code: their
    waits are raced with the cancel token like the rest of the run.
  - `AgentBuilder::hook(impl Hook)` and `shared_hook(Arc<dyn Hook>)`, any number.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 5.3 | `seshat_agent::hooks` (`Hook` with four default methods, `HookCall`, `BeforeTool`, `AfterTool`, `TurnStart`, `TurnEnd`, `HookFuture`), `AgentBuilder::hook` / `shared_hook`. Hooks are called through free functions taking the hook list, not the run, for the same `Send` reason as 2.3 and 4.2. Found while writing the tests: a `before_tool` hook interrupted by a cancel fell back to "continue", so the call started and got the wrong "cancelled while running" text; the call is now answered as not run, and not counted as a denial. 9 tests: block, context after a call (the model reads it), context at turn start (kept in the transcript), resume at turn end and its bound by the turn limit, order and first block wins, approved calls seen and denied ones not, a hanging hook and a cancel. Checked: ignoring blocks fails three tests. Phase 5 complete. 184 tests with the standard harness. |
| 2026-11-12 | 5.2 | `seshat_agent::approval` (`Approver`, `ApprovalRequest`, `Approval`, `ScriptedApprover`, `ChannelApprover`, `PendingApproval`, `approval_channel`), `AgentBuilder::approver`, `AgentEvent::ApprovalRequested`. The request is emitted, and the answer awaited only on the next poll: a test checks the scripted approver has not been asked yet when the host receives the request. 6 tests: once, always (asked once, a deny rule still wins), a denial with its reason, an asked read-only call taken out of its batch, cancel while waiting (both calls answered, neither run), a host answering through the channel (approve, deny, dropped). Checked: without the cancel race the cancel test fails at its 5 s timeout. `next()` grew past Clippy's 100 lines, so the tool and approval phases are methods. `examples/agent.rs` now asks in the terminal (`o`, `t`, else refuse); that terminal prompt was not tried here (the scripted mode calls no writing tool). 174 tests with the standard harness. |
| 2026-11-12 | 5.1 | `seshat_agent::permissions` (`Policy`, `Mode`, `Decision`), `AgentBuilder::permissions`, `AgentEvent::Denied`, `AgentOutcome::denials`. Commands are cut at separators and groupings, substitutions included, and leading `NAME=value` assignments are dropped, so `x=$(rm -rf /)` and `FOO=1 rm -rf /` meet `bash(rm *)`; paths are normalized as text. 8 tests: precedence, modes, 5 path and 12 command bypass attempts, and through the agent one call of every kind of tool (typed read-only and not, a raw `Tool`, the real file tools, the real shell) in a parallel read-only batch and in calls run alone: with `deny("*")` nothing runs, nothing is written, each call gets its denied result. Checked: letting denied calls through fails three of them. The default policy (ask for writes, no approver yet) denies writes, so the earlier agent tests now say `Policy::auto()`, and `examples/agent.rs` reads and asks unless `SESHAT_AUTO=1`. 167 tests with the standard harness. |
