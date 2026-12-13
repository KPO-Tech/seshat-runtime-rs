Runs a sub-agent on a bounded, self-contained task and returns its answer. It does not see this conversation, and each type has its own tool surface.

Delegate when the subtask is independent and can run in parallel, needs read-only exploration before you edit, needs external information verified, or deserves a check in a fresh context. Do not delegate a simple blocking step, a vague task, or anything that takes one or two direct calls.

Types: `general-purpose` (the default: execution, coding, fixes), `explore` (read-only look at the project), `browse` (read-only research on external sources), `plan` (a detailed plan as the deliverable), `verify` (read-only audit of work done).

The `task` states the exact goal, the paths, symbols or error messages involved, the constraints ("read-only, do not modify files") and what to return. Good: "Explore `src/auth` and `src/providers`. Report how device sign-in works, where credentials are kept and which tests cover it. Do not modify files." Bad: "Look into auth".

For independent subtasks, call this tool several times in the same turn; with `run_in_background: true` the call returns an `agent_id` at once and you collect the result with `wait_agent`. Other parameters: `tools` (an allow-list that can only narrow the agent's tools: names, or a prefix ending in `*`) and `maxTurns`. Read every result before you decide what to do next, and do not state what an agent found as a fact until you have read it.
