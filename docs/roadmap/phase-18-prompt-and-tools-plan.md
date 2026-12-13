# Phase 18 (suite) — Prompt and tools of the general agent: a plan in steps

Why: the audit of 2026-11-28 ([tool-inventory-and-prompt-audit](../research/tool-inventory-and-prompt-audit.md)) measured a Home-chat
request at about 15k tokens before the person has said anything, and found places where the prompt and the tools disagree. Two
disagreements are fixed already (18.38: `present_artifact` direct, deferred tools explained, the four-agent limit, the failing-source
rule). This plan holds the rest, in the owner's order.

**Rule for every step:** a change to a prompt or a tool list touches every conversation. It ships with (1) a test of what the request
carries, (2) a measure of tokens per request before and after, and (3) for a change of behaviour, a run of the fixed tasks below
with a light model. Nothing here is pushed without the owner's word.

## The fixed tasks (written once, used by every step)

Ten tasks in `docs/research/prompt-tasks.md` (to write with step 18.41), each with what a good run does: a Home-chat question that
needs the web; a research report to present; a spreadsheet request; a file read from an attachment; a plan to validate; a task with
sub-agents; a follow-up that refers to earlier work; a fresh subject that does not; a code change in a project; a git question in a
project. Same model, same settings, three runs each.

## Steps

| Step | Change | Why | Done when |
|---|---|---|---|
| **18.39** | **Git direct in a project.** The `git_*` tools (5, 5.4 KB) are direct in a turn of a project and stay deferred in the Home chat; a row in the situations table says when to use them | The Code profile is built around git; the model went through `bash git …` and lost the structured output. Elsewhere nobody needs them | A test: the request of a project turn carries the five, a Home turn does not; the table row is there with the tools |
| **18.40** | **Fewer look-ups at the start of a conversation.** The "Long jobs" lines say when to search the past (the request refers to earlier work) and the memory (a preference or fact of the person would change the result), not on every new subject | A fresh conversation opened with three calls (session search, memory search, a folder listing) | A test of the wording; on the fixed tasks, no look-up on the tasks that do not refer to the past, and one on those that do |
| **18.41** | **Lighter tool descriptions.** `task_update`, `task_create`, `ask_user_question`, `agent`, `submit_plan` (14.4 KB, 31 % of the tools) keep their rules in one place: the description says how, the prompt says when | The prompt's "Plans and tasks" and "Delegation" repeat them | The request is 2 to 3k tokens smaller; the fixed tasks behave as before (tasks marked in progress, one plan, agents started together) |
| **18.42** | **The deferred list with summaries.** One line per deferred tool: `name: what it is for` | A bare `monitor` or `render_document_page` tells the model nothing | The prompt lists the 23 with a line each; a test; the model loads `write_docx` on the spreadsheet and Word tasks |
| **18.43** | **One shell per platform.** The platform's own shell is offered; the prompt says which | `bash` and `powershell` both on Windows, the prompt names one | A test per platform of the tool names; the shell tasks pass on Windows |
| **18.44** | **The Home chat without code-only parts.** `repo_map` and the job tools deferred, a Chat variant of "Verifying your work" and of the situations table | A request of the Home chat carries what only a project uses | About 0.5k tokens less; the Home tasks unchanged |

Order: 18.39 and 18.40 first (small, low risk), then 18.41 (the largest gain), then the others.

## Not in this plan

Images, voice and the mailbox (later, by the owner's word); the results of the rich-answers block (its size depends on the model's
window); a change of the agent's profiles themselves.

## Progress

- **18.39 done (2026-11-28).** Git direct in a project: the request of a project turn carries the five `git_*` tools (+5.4 KB, about 1.4k
  tokens: the price of the tools the Code profile uses daily); a Home turn is unchanged (they stay deferred). A situations row names
  them. Tests: `the_git_tools_are_direct_in_a_project_and_deferred_in_the_home_chat`, the prompt row, and the project prompt test now
  says git is direct there. **Not run:** the fixed tasks (not written yet, see 18.41).
- **18.40 done (2026-11-28).** The two "Long jobs" lines name when to search the past and the memory; a fresh subject needs no look-up.
  Test: the wording. **Not measured on a real run:** that the three opening calls disappear on a fresh subject (needs the fixed tasks).
- **Next: 18.41** (lighter tool descriptions), which also writes the fixed tasks.
- **18.41 done (2026-11-28).** The descriptions of `task_update`, `task_create`, `ask_user_question`, `agent`, `spawn_agent`, `submit_plan` and
  `exit_plan_mode` keep how-to in the description and when-to in the prompt, with the phrases the tests rely on. **Measured:** the 42
  direct tools went from 46,817 to 42,472 characters (about 1.1k tokens), less than the 2 to 3k hoped for: what remains of the five is
  mostly the parameters' schema. The ten fixed tasks are written (`docs/research/prompt-tasks.md`); **no run yet** (it needs a model and
  the owner's keys). Going further means shortening the schemas, to measure with those runs.
- **Next: 18.42** (the deferred list with summaries).
- **18.42 done (2026-11-28).** The deferred list reads `name: what it is for`: the host's own line for the tools it ships, else the first
  sentence of the tool's description (an MCP or browser tool), cut at 100 characters; a tool with no line is listed by its name.
  **Measured:** the list went from about 380 to 1,410 characters (about 260 tokens more per request). Tests: the prompt's rendering, and
  the real request of a Home turn (every line has a name and a sentence). **Not run:** the fixed tasks (that the model now loads
  `write_docx` on the spreadsheet and Word tasks).
- **Next: 18.43** (one shell per platform).
- **18.43 done, differently from its title (2026-11-28).** Both shells stay on Windows: the host offers `bash` (Git Bash) and `powershell` on
  purpose (the code says so), and dropping one would lose the registry, services and Windows tools. The situations table now says
  which for what: `bash` to run, build and test; `powershell` for a task of Windows itself, or when `bash` is not in the list. It also
  fixes a bug of 18.39: the git row was nested in the `bash` block and vanished on a machine without Git Bash. Tests: the rows with each
  combination of shells, and the git row without `bash`. **Not run:** the fixed tasks. If one shell per platform is still wanted, it is
  a change of the host (`standard_tools`), to measure with those tasks first.
- **Next: 18.44** (the Home chat without code-only parts).
- **18.44 done, with one change (2026-11-28).** The Home chat no longer carries `repo_map` and `diagnostics` (their situations rows go with
  them): a turn outside a project does not get them. "Verifying your work" has a Chat variant (the request, the sources, the real result
  of what was run) and keeps the code one (acceptance criteria, tests, measures). **Measured:** 42 tools became 41; tools -951 and
  system prompt -604 characters (about 390 tokens, under the 500 planned). **Changed from the plan:** the job tools stay direct, because
  `bash` in the background needs them and deferring them would add a `tool_search` round trip each time. Tests: the Home turn has no
  `repo_map`, a project turn has it; the two variants of "Verifying"; the diagnostics test now runs in a project.
- **Plan complete (18.39 to 18.44).** Tokens per Home request since the audit: tools 46.8 KB to 41.5 KB; the system prompt grew by 1.6 KB
  (the deferred list with summaries, the guidance on deferred tools, the git and shell rows), so the fixed cost is about the same
  (about 15k tokens) but better aimed. What is left is measured only by the ten fixed tasks, which nobody has run yet.
