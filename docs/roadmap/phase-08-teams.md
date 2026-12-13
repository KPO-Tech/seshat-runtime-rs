## Phase 8 — Teams (`seshat-team`)

### [x] 8.1 Agent as a tool, and authority (2026-11-13)
A parent can call a child agent as a tool. A child never gets a tool, permission or path the parent lacks; limits and
cancellation propagate.
- **Look:** Go `internal/tools/agents`; Wayland `crates/wcore-swarm`.
- **Exit:** tests: a child cannot escape the parent's policy, including through its own children.
- **Design:**
  - `seshat_agent::authority::Authority`: what a run may do, handed to its tools. One link per agent of the chain,
    from the top: its policy, the tools it has, its working directory, and its token counter with its budget; plus
    the depth, the deadline (the earliest of the chain) and the approver of the top run. A run with no parent builds
    a chain of one; `Agent::stream_under(authority, history, cancel)` (and `run_under`) starts a run whose chain is
    the parent's plus its own link.
  - Every call of a run is checked against every link: a tool some ancestor lacks is denied (tools that only start
    another agent, `Tool::delegates()`, are exempt: what they start is checked in turn), and the decision is the
    strictest of all policies (deny, then ask, then allow). A relative `path` argument is rebased onto each
    ancestor's directory, so `deny write_file(secrets/*)` still holds for a child working in `secrets`. Commands are
    not rebased: a policy is a guard, not a sandbox.
  - Under a parent, asked calls go to the top run's approver, never to the child's own (a child with a lenient
    approver would gain what its parent lacks); with none, they are denied.
  - A child's working directory is its own joined onto the parent's; outside the parent's, the run does not start.
    Deadlines: the earliest of the chain stops the run (`Stop::TimeLimit`). Tokens: each run adds its usage to every
    counter of its chain, so a child's tokens count against its parents' budgets (`Stop::TokenBudget`).
    `Limits::max_depth` (default 3) bounds nesting, the smallest of the chain winning. Cancellation: a child takes a
    child token of the call's.
  - `ToolContext` gains typed extensions (`with_extension`, `extension::<T>()`), so the run hands its authority to
    tools without `seshat-tools` knowing agents.
  - New crate `seshat-team`: `AgentTool::new(name, description, agent)`, a tool taking `{ "task": string }` that runs
    the agent under the caller's authority and returns its final text (an error output when it does not finish).
    It does not run outside an agent run. The child's events are not forwarded yet.

### [x] 8.2 Patterns (2026-11-13)
Supervisor (routes to members), handoff (members pass control), pipeline (fixed order), parallel (fan-out, then merge).
Built on graphs.
- **Exit:** one example per pattern with the scripted model; one opt-in live example.
- **Design:**
  - Patterns are graphs over one state, `seshat_team::TeamState { task, work, next }`: the task, the work so far
    (`Contribution { member, text }`, in order) and the member chosen to go next. It is serde, so a team runs on a
    thread with checkpoints like any graph. `TeamState::brief()` is what a member is given: the task, then the work
    so far, each piece under its member's name. `answer()` is the last piece.
  - `Member::new(name, description, agent)`. Each pattern returns a `StateGraph<TeamState>`, so the caller can add a
    step limit or nodes before compiling:
    - `pipeline(members)`: each member in order, each seeing the work so far.
    - `parallel(members, merger)`: every member at once on the task alone (one node, `fan_out`, runs them together and
      keeps the members' order), then the merger sees all their work.
    - `supervisor(lead, members)`: the lead picks a member, the member works, the lead again, until the lead answers
      without picking anyone.
    - `handoff(members)`: the first member starts; a member may pass control to any other, until one answers without
      passing it on.
  - Choosing is a tool call: the lead (or a member, for handoff) gets one `transfer_to_<member>` tool per member it may
    pick, read-only and with no effect but its answer; the last such call of the run decides `next`. The tools are
    added to a copy of the agent with `Agent::with_tools`. Loops are bounded by the graph's step limit.
  - A member whose run fails or is cancelled fails its node; one that stops otherwise with no text fails it too
    (`no_answer`); otherwise its text is its contribution.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-13 | 8.1 | `seshat_agent::authority::Authority` (one link per agent of the chain: policy, tools, directory, token counter and budget; plus depth, nesting room, deadline, top approver), `Agent::stream_under` and `run_under`, `Limits::max_depth` (default 3), `Tool::delegates` and `ToolRegistry::delegates`, typed extensions on `ToolContext`. New crate `seshat-team` with `AgentTool`. 10 tests: a tool the parent lacks, a parent rule seen by a grandchild in a subdirectory (paths rebased), a read-only parent, asks sent to the top approver and not the child's, a directory outside the parent's, the top's nesting limit, a child's tokens spent from the parent's budget, the parent's deadline, cancellation, no agent run. Checked: ignoring the ancestors fails four tests; no rebase, own counter only, no nesting limit and the child's own approver each fail one. 260 tests with the standard harness. Not done: the child's events are not forwarded to the parent's stream; commands are not rebased. |
| 2026-11-13 | 8.2 | `seshat_team::{TeamState, Contribution, Member, pipeline, parallel, supervisor, handoff}`, `FAN_OUT`, `TRANSFER_PREFIX`; each pattern returns a `StateGraph<TeamState>`. Members pick who goes next with read-only `transfer_to_<member>` tools added by `Agent::with_tools` (new). Examples `pipeline`, `parallel`, `supervisor`, `handoff` on scripted models; `live` runs a supervisor (lead, researcher, critic) on a real provider, opt-in through `SESHAT_PROVIDER`, never run here. 7 tests: the pipeline's order and briefs, parallel members run together (15 s, not 20) in their order, a supervisor's loop and its tools, a handoff (no transfer to oneself), the step limit ending a handoff loop, a failing member and an empty team, the brief and serde. Checked: never routing fails three tests; parallel in sequence and a handoff to oneself fail one each. 267 tests with the standard harness. Not done: the live example was not run. |
