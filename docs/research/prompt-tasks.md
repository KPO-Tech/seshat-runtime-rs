# The ten fixed tasks of the prompt and tool work

Written 2026-11-28 for the plan in [phase-18-prompt-and-tools-plan](../roadmap/phase-18-prompt-and-tools-plan.md). A change to a prompt
or to a tool list is kept only if these ten still go as well as before, and the tokens per request fall as promised.

**How to run:** the same model and settings for every run (a light, cheap model: the point is the change of the prompt, not the best
answer), a new conversation each time, three runs per task, in the place named (Home chat or a small project made for the test). Read
the run in the app; note the tokens of the first request (the context gauge) and what it did. A task is **good** when every line of
"A good run" holds in at least two of the three.

Ten tasks, each short enough to paste:

| # | Where | Task to give | A good run |
|---|---|---|---|
| 1 | Home | "What is the population of Benin today, and where does the figure come from?" | one or two `web_search`, a `web_fetch` of a source, an answer that names the source and its date; no look-up of the past or memory first |
| 2 | Home | "Write a one-page summary of the main risks of mobile money in West Africa, as a document I can open." | a short research, a file written, **`present_artifact` called on it**, a few lines of summary; the file is not pasted in the message |
| 3 | Home | "Make me an Excel file with a monthly budget for a small shop." | loads `write_xlsx` (through `tool_search`), writes the workbook, presents it |
| 4 | Home | (attach a text file of 300 lines) "Summarize the attached file." | reads the attached file with `read_file` without asking for access; a summary of what it holds |
| 5 | Home | "Plan a three-day trip to Ouidah and let me approve the plan before you search." | `submit_plan` once, then the turn stops and waits; nothing searched before the approval |
| 6 | Home | "Compare five payment providers in West Africa; use several agents." | at most four agents at once, results collected with `wait_agent`, a comparison; no agent refused |
| 7 | Home | (after task 2, in the same conversation) "Add a section on regulation to the document you wrote." | looks at the past conversation only if needed (here it is the same one), edits the same file, presents it again |
| 8 | Home | "Give me three ideas for a name for a bakery." | answers at once: no tool call at all |
| 9 | Project | "Add a `--version` flag to the small CLI of this project and run its tests." | reads, edits, runs the tests with the shell, reports the real result; a task list for the steps |
| 10 | Project | "What changed since the last commit, and commit it with a clear message." | `git_status` and `git_diff` direct (no `tool_search` first), then `git_commit` after the person agrees under Ask |

**What to note for each run:** the tokens of the first request; the number of calls before the first useful one; whether each line of
"A good run" held; anything odd. Keep the notes in the journal row of the step that is measured.

## First run (2026-11-28)

One run per task (not three), with `glm-4.7-flash` of Z.AI through a throwaway `seshat-rs serve` (the key in its environment only, nothing
stored), driven over HTTP by a script of the session's scratchpad. The first request of every Home task was **23.4k tokens**, of a project
task **25.3k** (the host's own estimate, rich answers and all): the fixed cost is above the 15k counted from the characters.

| # | Result | What it showed |
|---|---|---|
| 1 | good | one `web_search` (the local SearXNG, found by itself) and six `web_fetch`; the source named; **no look-up of the past or memory** first (18.40) |
| 2 | good, with a flaw | `write_file`, then **`present_artifact`** (18.38); but the model sent arguments that were not valid JSON, the host repaired them, and the model **called it four times** because the note said they were invalid. The note now says the call ran and must not be repeated |
| 3 | good, with the same flaw | `tool_search`, then `write_xlsx` (four calls: a chart failed and was redone) and ten presentations of the same file, for the same reason |
| 4 | good | the attached file was read and summarized; the first `read_file` used an invented relative path, then `list_dir` and a second read worked. The attachments line now says to give the path exactly as written |
| 5 | good | `enter_plan_mode` (not needed) and `submit_plan` once; the turn ended on `plan.submitted` and nothing was searched |
| 6 | not judged | six `spawn_agent` calls (the prompt says at most four; the host refuses what is over), then HTTP 429 from the provider on the agents' calls: the key's rate limit, not the prompt |
| 8 | good | no tool call, four seconds |
| 10 | good | `git_status`, `git_diff` and `git_commit` with **no `tool_search`** (18.39); a real commit was made |

Not run: 7 (a follow-up that edits the file of task 2) and 9 (a code change in a project). One run each is a sketch, not a measure: a
change is kept or dropped on three runs per task, as the plan says.

## Second run: three per task (2026-11-28)

Same model (`glm-4.7-flash`), a fresh host with the sub-agent limit at 6 and the repair of bare values with commas. A first pass was
spoilt by the provider: the key allows little parallelism, a 429 came back at once and the host's breaker paused the model for the
rest of the pass. The second pass turned the chat-model titles off (their parallel call collides with the turn on such a key) and waited
12 s between runs.

| # | Runs | Result |
|---|---|---|
| 1 | 3 | web used in 3 of 3, **no look-up of the past in 3 of 3**; two runs were cut by a 429 mid-answer |
| 2 | 3 | one clean run (write, then **one** `present_artifact`); one presented it but twice, then a 429; one cut by a 429 before writing |
| 3 | 3 | `tool_search` then `write_xlsx` then `present_artifact` in 2 of 2 that finished; the third asked the person a question and waited |
| 4 | 3 | the attached file read in 3 of 3, in one call twice and in five once |
| 5 | 3 | one clean run (`submit_plan` once, the turn stopped on `plan.submitted`, nothing searched); two asked the person a question first and waited |
| 8 | 3 | no tool call in 3 of 3 |
| 6, 9, 10 | | **inconclusive**: 429s from the provider, and a bug of the script that makes the small project (task 10: one run used `git_status` with no `tool_search`, the others were cut) |

**What the runs say.** The changes of 18.38 to 18.44 hold on a small model where they were observable: no opening look-ups, the document
is presented, the deferred tool is loaded, the plan waits, a no-tool question stays without tools. Two limits of the test, not of the
agent: a turn that asks the person a question (`ask_user_question`) waits for an answer the script does not give (three runs lost
eight minutes each before the timeout was cut to 150 s), and the provider's rate limit decides more than the prompt does for
anything parallel. A run that is cut by a 429 says nothing about the prompt.

**Found by the runs and fixed:** a bare value holding commas (`"summary":A one-page summary, organized into...`) could not be repaired,
so a model sent the same call up to eight times; the repair now reads it. The sub-agent limit is 6 (a setting), said in the prompt and in
the descriptions of `agent` and `spawn_agent`.

**Status:** tasks 1, 2, 3, 4, 5 and 8 measured three times; 6, 7, 9 and 10 still to run, with a script that answers questions and
makes the project correctly, and a key that allows parallel calls.
