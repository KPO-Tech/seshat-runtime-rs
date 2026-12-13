# 0003 — Real runs first, then the core tools

- **Status:** accepted
- **Date:** 2026-11-13

## Context

Phases 0 to 10 are written: the library and the `seshat-rs` CLI exist, with sessions, configuration, MCP, skills, the
sandbox client and egress control. Three steps stay open because they need the owner: 4.4 (the first example against a
real provider), 10.1 (the CLI against a real provider) and 10.2 (a real ChatGPT sign-in). Nothing has met a real model
yet.

The tools are the thinnest part. Compared with the Go runtime (`internal/tools`):

| Tool | Here | The Go runtime has, besides |
|---|---|---|
| `read_file` | text, numbered lines, `offset` and `limit` | images, PDF, notebooks, unchanged re-reads skipped, encodings |
| `write_file`, `edit_file` | whole file, exact replacement | tolerant matching, `apply_patch` across files |
| `list_dir`, `glob`, `grep` | done | about the same |
| `bash` | foreground only, timeout, tree kill, sandbox executor | background jobs, `job_output`, `job_kill`, `write_stdin`, prompt detection, monitor |
| web | none | `web_search` (several providers, a no-key fallback), `web_fetch` (HTML to Markdown, a browser option) |

## Decision

1. **Real runs come first.** Phase 11 starts once 4.4, 10.1 and 10.2 are ticked: a real model shows what is awkward in
   the tools we have before more are added. `private/` (gitignored, a copy of the Go runtime's) holds the keys for those
   runs and for the web providers; nothing in it is ever committed or logged.
2. **Phase 11 builds the core tools, in this order:** web (fetch, then search), the full shell, reading, writing and
   editing; then a step that clears the debt the journals list. The steps are in [`roadmap/phase-11-core-tools.md`](../roadmap/phase-11-core-tools.md).
3. **Every tool keeps the rules already in place:** HTTP through `seshat-egress` (a URL the model chose is marked as
   such), commands through the `Executor` (so the sandbox applies), files through `paths::resolve`, outputs bounded,
   cancellation honoured, secrets never in an output nor a log.
4. **No dependency that builds its own HTTP client.** It would skip the egress policy that `clippy.toml` enforces.
   `xynehq/websearch` is a reference for the provider trait and the multi-provider strategies, not a dependency; its
   code is not copied while its repository carries no licence file (its README says MIT).
5. **Left for later**, until a real need: a browser, git tools, notebook editing, multimedia, research, tasks and todo
   lists, automation.
6. **The roadmap is a folder** (`docs/roadmap/`): an index, then one file per phase, each with its own journal. A step
   reads one file, not the whole plan.

## Consequences

- No new tool is written before the real runs; the CLI is the place they happen.
- Web search needs keys for most providers; the step defines what works with none.
- The shell step is the largest: background jobs outlive a turn, so their bounds (how many, how long, how much output)
  are part of its design.
- The Go runtime stays the reference for behaviours learned in production; its code is read, not ported.
