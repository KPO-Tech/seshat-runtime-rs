# Phase 30 — The crates in families, and the big ones split

Status: **30.1 to 30.3 done 2026-12-03**, asked by the owner. One step at a time (`AGENTS.md`).

## 1. What the owner asks (2026-12-03)

Crate names that say what a crate is for and which others belong with it, not `seshat-` everywhere. The families were
agreed: `core-`, `model-`, `agent-`, `web-`, and `seshat-host`, `seshat-serve`, `seshat-cli` as they are. Names that may
already exist on crates.io are avoided (the package keeps `seshat-` in front, the folder does not).

## 2. Steps

- [x] **30.1 Folders and packages renamed** (2026-12-03). `crates/<family>-<name>`, package `seshat-<family>-<name>`;
  the table old to new is in `docs/architecture.md`. *Exit*: `cargo xtask check` passes.
- [x] **30.2 `web-browser` leaves `web-tools`** (2026-12-03). The headless browser (about 9,700 lines) is a crate of its
  own. The loop between the two (`WebFetch` used a `Browser`, which used `fetch`'s helpers) is cut by a trait:
  `seshat_web_tools::PageRenderer`, which `Browser` implements; the host and the command line give it to `WebFetch` with
  `with_renderer`. The helpers the browser tools need are in `seshat_web_tools::shared` (hidden from the docs). The
  feature `browser` is gone: whoever wants the browser depends on `seshat-web-browser`. *Exit*: `cargo xtask check`
  passes; the browser tests moved with it, `fetch_in_browser` among them.
- [x] **30.3 `web-search` leaves `web-tools`, which becomes `web-fetch`** (2026-12-03). `search`, `keyless`, `serp` and
  `semantic` (about 5,500 lines) are the crate `web-search`; `query` and `text` (words and relevance, used by both sides)
  stay in `web-fetch` as hidden public modules. The host and the command line import the search from `seshat-web-search`
  (feature `semantic` is its own). *Exit*: `cargo xtask check` passes; the search tests and examples moved with it.
- [x] **30.4 `agent-tools` split** (design agreed by the owner 2026-12-03). The core stays `agent-tools` (the `Tool`
  trait, `TypedTool`, the registry, the argument repair, the context, the output, the deferred tools with `tool_search`,
  the plan mode `Switch`; about 1,300 lines). The tools leave it for crates of the family `tools-`, one step each, **the
  crates that nothing else in `agent-tools` uses first**, so that no step makes a cycle (a new crate may depend on the
  old `agent-tools` while what it needs is still there):
  - [x] **30.4a `tools-documents`** (2026-12-03): `write_xlsx`, `write_docx`, `present_artifact`, the notebook tools,
    `render_document_page` (about 2,200 lines; feature `render`), with `DOCUMENT_TOOLS` and `register_documents`. The
    file tools' internals it needs (`write_atomic`, `after_write`, `reach`, `blocking`...) are public and hidden from
    the docs, until `tools-files` takes them.
  - [x] **30.4b `tools-code`** (2026-12-03): `git`, `worktree`, `lsp`, `repomap` (about 3,800 lines), with their tests
    and `places`, which tries the file tools, `bash` and `git` together.
  - [x] **30.4c `tools-work`** (2026-12-03): the task list, plan mode, review, `ask_user_question` (about 1,850 lines),
    with their texts (`prompts/*.md`, read with `include_str!`) and their tests; `agent-loop`'s tests import them from
    here.
  - [x] **30.4d `tools-process`** (2026-12-03): `process`, `jobs`, `shell`, `checks` (about 2,500 lines); the sandbox, the
    web crates, `tools-code`, the host and the command line depend on it for what they run.
  - [x] **30.4e `tools-files`** (2026-12-03): `read_file`, `write_file`, `edit_file`, `apply_patch`, `list_dir`, `glob`,
    `grep`, `paths`, PDF reading (about 4,700 lines). Features `pdf` and `search` are its own; `web-fetch` takes the PDF
    reading through its own feature `pdf`.
  - [x] **30.4f `tools-calc`** (2026-12-03): the formula engine and `calculate` (about 1,900 lines); `tools-documents`,
    the host and the command line depend on it.
  *Exit of each*: `cargo xtask check` passes; the tests of the tools moved with them; the host, the command line and the
  other crates import from the new crate. *Exit of 30.4*: `agent-tools` has no optional feature left but what the core
  needs. No facade crate re-exports the family.
- [x] **30.5 `seshat-host` in folders** (2026-12-05; design agreed by the owner the same day; it replaces "not split for now": the
  teams of phase 29 brought their parts, and the crate passed 40,000 lines with some seventy modules side by side).
  **Files move, nothing else**: no rename, no change of behaviour, the same public API (`lib.rs` re-exports the same
  names). One family per commit. A folder named like one of its modules keeps that module as its `mod.rs`.

  | Folder | Modules |
  |---|---|
  | `turn/` | turn (`mod.rs`), standard, state, broker, gauge, goals, titles, children, open_tasks, text_only, config_tool, hooks, agents |
  | `store/` | sessions, settings, files, secrets, platform, tasks |
  | `permissions/` | access, always_places, outside, permissions_tool |
  | `sandbox/` | sandbox (`mod.rs`), sandbox_prepare, sandbox_folder, sandbox_limits |
  | `models/` | models (`mod.rs`), providers, account, downloads, installer, llama_server, local, local_models, ollama_models, gpu, title_model, server_process, semantic |
  | `extensions/` | mcp, connectors, skills, skill_repos, skill_env, playwright |
  | `web/` | search (with `search_domains.json`), search_log, browser, browser_code, libraries |
  | `project/` | board, board_tools, changes, command_changes, follow, checks, review, pull_request, workflow, language |
  | `teams/` | teams (`mod.rs`), roles, role_sessions, mailbox, mailbox_tools, wake, team_board_tools, team_memory_tools, meeting_desk, meeting_tools, artifact_tools |
  | `memory/` | memory (`mod.rs`), memory_tools, conversation_search |

  `github/` and `automation/` stay as they are; `lib.rs`, `host.rs` and `util.rs` stay at the root.
  *Exit*: `cargo xtask check` passes before and after, with the same number of tests.
- [ ] **30.6 The turn takes its tools from each family**, so that a new capability no longer edits `turn/mod.rs`. Design
  first, after 30.5.
- [ ] **30.7 Crates out of the host**, one at a time, where the edges are few (GitHub first, then the sandbox's
  preparation, then the local models). Design first, after 30.6.

## Journal

- 2026-12-05 (30.5): the moves cost little: no module used `super::` to reach a sibling, so only the `crate::` paths
  changed. What the compiler and Clippy do not see is a test named in a string: the server process test starts a copy of
  itself by full name and failed only when run. 1,942 tests before and after, the same re-exports.
- 2026-12-03 (30.4a): the order of 30.4 is the reverse of what the dependencies read like: a crate may leave only when
  nothing left behind uses it, or the old crate would need the new one (a cycle).
- 2026-12-03 (30.3): `fetch` did not use `search`, so the cut was one way: the search side takes `mark`, `text` and
  `query` from `web-fetch`. The tests of `web.rs` were split by what they build (a helper used by both is copied).
- 2026-12-03 (30.1): 19 folders moved and 391 files rewritten by one script (the names as whole words, so that
  `seshat-sandboxd`, the sidecar, stayed). Roadmap and decisions keep the names of their day.
- 2026-12-03 (30.2): the seam was narrow: `WebFetch` used `Browser::render(http, url, limit, cancel)` and the browser
  tools used four helpers of `fetch` and one of `shield`.
