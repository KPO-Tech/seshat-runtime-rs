# Tool inventory and audit of the general agent's prompt

Written 2026-11-28 (roadmap 18.38). Measured, not guessed: a throwaway test started a turn of the Home chat (no project, Smart mode, a
default host with a scripted model) and kept the first request the model would have seen: its system prompt and its tool list. The
tools of the full set were counted by deferring nothing. Sizes are characters of the JSON of each tool (about 4 per token).

## 1. What a Home-chat request carries

| Part | Size | About |
|---|---|---|
| System prompt (Chat profile) | 13.8 KB | 3.5k tokens; the rich-answers block (up to 10 KB of source, per family) comes on top for models of 200k tokens or more |
| 42 direct tools | 46.8 KB | 11.7k tokens |
| 23 deferred tools, named in the prompt | 0.8 KB | the names only; their specs (22 KB) are not sent until `tool_search` loads them |
| Fixed cost per request | about 15k tokens | the same on every turn of the conversation |

## 2. The tools

### Direct (always in the request)

| Group | Tools | Notes |
|---|---|---|
| Files | `read_file`, `write_file`, `edit_file`, `apply_patch`, `list_dir`, `glob`, `grep` | `read_file` also reads PDFs, notebooks and attached files |
| Show | `present_artifact` | **made direct on 2026-11-28** (it was deferred, see finding 1) |
| Compute | `calculate`, `repo_map` | `repo_map` outlines a code project: no use in the Home chat |
| Shell | `bash`, `powershell`, `job_output`, `write_stdin`, `job_kill` | both shells are offered on Windows |
| Web | `web_search`, `web_fetch` | |
| Ask | `ask_user_question` | |
| Tasks | `task_create`, `task_update`, `task_get`, `task_list`, `task_stop` | the task list is also drawn by the page |
| Plan | `enter_plan_mode`, `submit_plan`, `exit_plan_mode` | |
| Access | `request_permissions` | |
| Agents | `agent`, `spawn_agent`, `wait_agent`, `list_agents`, `close_agent`, `send_agent_message` | at most 4 run at once, 32 registered |
| Goals | `create_goal`, `get_goal`, `update_goal` | |
| Recall | `session_search`, `session_read`, `memory_search`, `memory_save`, `memory_forget` | the memory ones only when the person has memory on |
| Loading | `tool_search` | present only when something is deferred |

### Deferred (loaded by `tool_search`, listed by name in the prompt)

| Group | Tools | Size |
|---|---|---|
| Documents | `write_xlsx` (3.0 KB), `write_docx` (1.4 KB), `notebook_write`, `notebook_edit`, `render_document_page` | 7.8 KB |
| Git | `git_status`, `git_diff`, `git_log`, `git_commit`, `git_branch` | 5.4 KB |
| Worktrees | `enter_worktree`, `exit_worktree` | 1.5 KB |
| Language server | `diagnostics` | 0.6 KB |
| Jobs | `monitor` | 0.9 KB |
| Scheduling | `schedule_job`, `list_jobs`, `update_job`, `pause_job`, `resume_job`, `run_job_now`, `delete_job` | 4.8 KB |
| Self-knowledge | `get_config`, `get_context_remaining` | 0.8 KB |

### Conditional (not in the default host above)

| Tools | When |
|---|---|
| `browser_*` (19 tools) | the host's own browser, only while no Playwright server runs; deferred by default |
| Playwright MCP tools (about 20) | the Playwright server is installed and running; deferred when MCP tools pass 20 |
| `skill`, `mcp` and the tools of MCP servers and connectors | skills or servers installed; MCP tools are deferred as a block over 20 |
| `run_checks` | a project with checks |
| `submit_review` | a reviewing agent preset |
| LSP `diagnostics` result in `read_file` and edits | a language server found for the file |

### Known by the page, not built in the Rust host

`generate_image`, `text_to_speech`, `speech_to_text`, `rag_*`, `knowledge_*`, `mailbox_*`, `docx` (reader), `lsp` and
`code_complete` (the page's display table keeps them from the Go runtime). Images, voice and the mailbox are planned for later.

## 3. Findings on the prompt

Each has its evidence. Fixed means it is in the commit that carries this file.

1. **The deliverable was never presented: `present_artifact` was deferred, and the prompt told the model to say a tool "not in your tool
   list" is unavailable. Fixed.** The tool was in the deferred set (documents), so it was absent from `available_tools`; the prompt
   said both "treat the listed tool surface as canonical" and "if a needed capability is not listed, say it is unavailable". A model
   that follows those two lines does not look for a tool it cannot see. Now `present_artifact` is direct, and the prompt says that
   the deferred tools are part of the surface and that a tool named in the instructions but not in `available_tools` is loaded with
   `tool_search` first.
2. **Five other tools named in the prompt are deferred** (`write_docx`, `write_xlsx` and `schedule_job` in "Long jobs",
   `diagnostics` in the situations table, `get_context_remaining`). The same fix covers them. Proposal: list deferred tools with a
   one-line summary, not a bare name (see 8).
3. **The agent started 6 sub-agents where 4 may run; two failed at once** (screenshot of the research run). The prompt did not say the
   limit. Fixed in "Delegation": at most four run at the same time.
4. **Web pages that fail are retried** (the same World Bank address, five times in the run). Fixed in "Research": a source that fails
   twice is dropped for another one.
5. **A fresh conversation starts with three look-ups** (session search, memory search, a folder listing) before any work. The
   "Long jobs" line says to search before redoing work that *may exist*, and the model applies it to every new subject. Proposal:
   say "when the request refers to earlier work, or a preference of the person would change the result".
6. **Tool descriptions are heavy where the prompt repeats them**: `task_update` 3.2 KB, `ask_user_question` 3.2 KB, `agent` 3.1 KB,
   `submit_plan` 2.6 KB, `task_create` 2.3 KB are 31 % of the tools' size, and the prompt has a section on plans, tasks and
   delegation that says much of it again. Proposal: the rules live in one place (the description), the prompt keeps the "when".
   Target: 2 to 3k tokens less per request.
7. **The Home chat carries code-only parts**: `repo_map` (no project), `apply_patch`, the whole "Verifying your work" section
   (speedups, test exit codes), `diagnostics` in the situations table. Proposal: a Chat variant of the table and of "Verifying",
   and `repo_map` and the job tools deferred in the Home chat.
8. **The deferred list is bare names** (`monitor`, `render_document_page`, `notebook_write`): the model cannot tell what they are
   without loading them. Proposal: `name: summary` lines, about 300 tokens, and mark the ones the prompt names.
9. **Both `bash` and `powershell` are offered on Windows**, and the prompt only names `bash`. It works (Git Bash), but two shells
   for one job make a model choose at random. Proposal: offer the platform's own shell, or say which to prefer.
10. **`git_*` are deferred while the Code profile is built around git**, and the situations table has no git row. The model runs git
    through `bash` (it works and loses the structured output). Proposal: in the Code profile, `git_status` and `git_diff` direct
    (1.9 KB) and a row in the table; the rest stays deferred.
11. **Good as it is:** the language rule, the evidence rule, "read before you change", the plan/ask/task discipline (now backed by
    the host: a submitted plan waits for the person), the research method, the presenting section, the safety section, and the
    runtime context (date, platform, tool list).

## 4. What to do next, in order of value

| # | Change | Gain |
|---|---|---|
| 1 | (done) `present_artifact` direct; deferred tools are part of the surface | the deliverable is presented |
| 2 | (done) the four-agent limit and the failing-source rule in the prompt | fewer refused agents and wasted fetches |
| 3 | Deferred list with summaries | the model finds `write_docx`, `schedule_job`, `monitor` when it needs them |
| 4 | Slim `task_*`, `ask_user_question`, `agent`, `submit_plan` and the prompt's repeats | 2 to 3k tokens per request |
| 5 | Chat variants of "Verifying" and the situations table; `repo_map` deferred in Home | 0.5k tokens and less noise |
| 6 | One shell on each platform | one fewer choice |
| 7 | `git_status` and `git_diff` direct in the Code profile | structured git without a lookup |
| 8 | Narrow the start-of-conversation look-ups | one to three calls fewer on a new subject |

Items 3 to 8 touch prompts and registries that every conversation uses: each should be measured on a real run (tokens per request,
and a set of ten fixed tasks) before it is kept.
