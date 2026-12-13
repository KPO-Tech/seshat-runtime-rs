# 0013 — Workflows: from an idea to a merged change, with gates the host keeps

- **Status:** proposed (2026-11-21), with the owner. Built in 14.20.
- **Applies to:** `crates/seshat-host` (the run, its steps and gates, the checks), `crates/seshat-store` (the run
  record), `crates/seshat-tools` (the plan kept, the review verdict), `crates/seshat-serve` and `apps/seshat-studio`
  (the step bar, the verdict card, the plan's versions); later `seshat-platform-rs` (scheduled runs).
- **Follows:** 14.6b (plan mode, a policy switch), 14.5 (sub-agents under their parent's authority), 14.8c4b (agent
  presets), 14.10f (git tools), 14.18 (memory), ADR 0009 (the platform owns the apps and the clock).

## Context

The owner wants the workflow to be a feature Seshat is sold on, shown from the first version, not an internal
convenience: a request goes through planning, building, testing, reviewing and a pull request, the person deciding at
the points that matter. Another local AI workstation, shown on 2026-11-21 (its launch video and documentation),
makes that its argument. Watched frame by frame, its workflow is a set of rules
in the repository that the model follows: it classes the request ("an Epic task"), writes a nine-step checklist
(branch, plan with the planner agent and the person's approval, design with a designer agent and the person's choice
among variants, build, lint/typecheck/build, review with a reviewer agent, push and pull request, merge with the
person's approval, deploy and check), asks its questions in the chat, and writes its spec, log and mockup into the
repository. It also runs scheduled tasks (a daily code review at 3 AM, a dependency sweep), each with its cost.

Seshat has nearly every piece already: plan mode with approval and a read-only switch the policy reads (14.6b), the
task list (14.6a), sub-agents and presets with their own model and tools (14.5, 14.8c4b), a turn that takes a preset
and a policy (`TurnRequest::agent`, `policy`), questions to the person (14.4), git tools (14.10f), the browser, the
sandbox, and a memory with provenance (14.18). What it lacks is the run that ties them together, a plan that outlives
the process, a verdict a machine can read, and a screen that shows where a run stands. A study of the owner's
(2026-11-21) reached the same list and proposed the boundary kept below.

## Decision

1. **A workflow is data, shipped with the app and visible.** A workflow is a named list of steps; each step names an
   agent preset, what it receives (the request, the approved plan, the diff), whether it may write, and the gate that
   ends it. The first version ships two: **Idea to pull request** (plan, build, checks, review, pull request, merge)
   for a feature, and **Quick change** (build, checks, review) for a small one. The agent proposes which one a request
   needs from its size; the person can change it before anything is written. No workflow language: steps in order,
   gates between them, one bounded loop between building and reviewing.
2. **Each step is a turn of the conversation**, run by the host with the step's preset and policy, so the person sees
   it, can interrupt it, and can answer in it; sub-agents work inside a step as they do today.
3. **Gates are kept by the host, not asked of the model.** A step that may not write runs under the read-only policy
   switch (the reviewer, the planner). The plan's approval is plan mode's (`approve`, `request_changes`). The merge
   always waits for the person. The checks (tests, lint, build: the project's commands) are run by the host and their
   exit codes are the result, never the model's account of them. The review loop stops after `max_rounds` (2 by
   default) and a run stops at its token budget, both saying so.
4. **The verdict is a record, not prose.** The reviewer submits it through a tool that checks its shape: `approve`,
   `changes` or `block`; the plan version it read; findings (severity, file, line, message); what it judged. The
   host adds what was checked (the commands and their results) and the run's cost. The card in Studio shows the two
   apart: what was proven and what was judged.
5. **What a run leaves.** The run and its steps are kept in the store (state, step, preset and model, cost, verdict);
   the plan is kept with its versions and survives a restart. In the repository, on the run's branch, `.seshat/`
   holds the feature's spec (the approved plan) and the run's log, so the pull request carries why it was made.
6. **Unattended runs read only, and the clock is not the runtime's.** The runtime never wakes itself: `tasks.rs`
   keeps "Nothing starts by itself". Scheduled runs (a nightly review, a dependency sweep) are started by the platform
   (`seshat-platform-rs`, ADR 0009), and a run started with nobody there is read-only, without exception; writing
   unattended would need a rule list and a decision of its own.
7. **What the run learns goes to memory**: a decision of the plan and a reviewer's pitfall become project memories
   (14.18g), so the next run starts from them.

## Not now

- A workflow editor and workflows written by the person (after the two shipped ones are used); a marketplace (out of
  scope); native connectors such as Gmail (MCP does it); choosing an engine per agent (Seshat has one).
- Deploying from a workflow: a step after the pull request, once a project says how it deploys.
- Writing unattended.

## Consequences

- 14.20 builds it in order: the plan kept and compared, the run and its record, the checks and the verdict, the step
  bar and the cards in Studio, then the design step with its variants; scheduled runs come with the platform.
- `seshat-host` gains a run beside the turn; a workflow's steps reuse `TurnRequest` (preset and policy) rather than a
  second way of running a model.
- The plan leaves `SessionState`'s memory for the store, which ends the gap noted in 14.7c2.
