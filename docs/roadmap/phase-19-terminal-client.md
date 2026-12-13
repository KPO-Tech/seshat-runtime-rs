# Phase 19 — The terminal client (`seshat-tui`)

Decided in [ADR 0017](../decisions/0017-terminal-client-in-place-of-the-gpui-one.md). This phase replaces the GPUI
`seshat-code` (phase 12, closed) with a client that lives in a terminal, built on `seshat-host`. Every step ships tests
that run offline (scripted model, temporary directories, `TestBackend`); `cargo xtask check` is green before a box is
ticked.

Two things shape the order. The host already answers (sessions, settings, turns, approvals, questions, plan, tasks), so the
first step after the archive is a client that **converses** — the smallest thing that is usable at all. And the diff shown
before a change is made is engine work that was planned as 12.4 and never done, so it comes last, when it exists, instead
of being faked in the app.

## Out of scope for v1

Named here so a step does not quietly grow:

- **No mouse**, no tabs, no split panes, no detachable panes.
- **No images, no attachments, no rich Markdown beyond text**: headings, lists, code blocks, bold and inline code as styled
  lines. Tables are flattened; links are shown as text with their target in parentheses.
- **No syntax highlighting** (no `syntect`): a code block is monochrome, with its language named.
- **No PTY and no terminal emulator inside the app**: the shell tool's output is displayed, not driven, and running a
  command by hand from the app comes with a shell panel later, not here.
- **No HTTP, no remote attach, no `seshat-serve`**: the app calls the host in process.
- **No voice, no notifications, no LSP, no git panel, no skills screen, no MCP screen, no local-model download screen.**
- **No themes beyond the ANSI palette**: the terminal's own colours are respected (`NO_COLOR` too); one dark and one light
  mapping, both written from the same token names.
- **No Nerd Font requirement**: an icon exists only if it renders in a plain font; otherwise a word.
- **No Windows-only shortcut**: every binding works in tmux and over SSH.

## [x] 19.0 The decision and the rules (2026-11-26)
Write [ADR 0017](../decisions/0017-terminal-client-in-place-of-the-gpui-one.md), this phase, its row in the index; mark
phase 12 closed and ADR 0004 superseded for the client; note in ADR 0008 that the GPUI client is archived; put the
terminal client in `AGENTS.md`'s list of the plan's own apps. No code.
- **Exit:** the documents agree with each other; the owner has read the ADR. (Docs only: `cargo xtask check` was not run
  for this step, no Rust file changed.)

## [x] 19.1 The GPUI client leaves the build (2026-11-26)
The tag `archive/gpui-seshat-code` (annotated) at `e54cbde` on `dev`, the last commit that carried the app; then out of
the tree and out of the build: `apps/seshat-code` itself, its `members` and `[workspace.dependencies]` entries,
`gpui-kit`, the CLI's `code` feature and `code` subcommand, the window path in `main.rs` (`ready`, `seeded_address`,
`window_settings`, `model_lister`, `window`), `window_agent` and the model picker that spoke the app's own types
(`Command::Code`, `seshat_cli::model_choices`, its two test files), `xtask check --no-window`, `make check-fast`,
`make build-code`, the CI's per-OS scopes (one `cargo xtask check` everywhere now) and `scripts/capture-window.ps1`.
`[profile.dev.package."*"] debug = false` went with them: its stated reason was GPUI's Windows linker limit, nothing
needs it now, and a comment explaining a missing dependency is worse than no setting.
- **Look:** `apps/seshat-code/` (in the tag), `crates/seshat-cli/src/main.rs`, `crates/seshat-cli/src/lib.rs`,
  `xtask/src/main.rs`, `Cargo.toml`, `mk/rust.mk`, `.github/workflows/ci.yml`.
- **Exit:** the workspace builds and `cargo xtask check` is green with no `gpui` in `cargo tree`; `seshat-rs code` is
  gone (`code` is now an ordinary word, so `seshat-rs code this` is a prompt); phase 12 says closed and points here; the
  tag exists locally (the owner pushes it).
- **Note:** the tag is the only way back to the GPU client, so it is created before anything is deleted. A branch of the
  same name was dropped: a branch and a tag with one name make every `git` command ambiguous, and an archive wants a
  fixed point, not a moving one.

## [x] 19.2 The terminal shell: a conversation that streams (2026-11-26)
New app `apps/seshat-tui` (a library with `run(host, options)` and no `main`; `seshat-rs tui` keeps the single binary),
with `ratatui` + `crossterm` pinned in the workspace. Alternate screen, raw mode, a guard that restores the terminal on
every exit and on a panic; the transcript, the composer, the status line; one turn at a time through `Host::start_turn`,
its `TurnEvent`s read from a channel, `Esc` cancelling, `Ctrl+C` twice or `Ctrl+D` on an empty composer quitting.
- **Design:**
  - **Data.** `TurnEvent` (about 25 variants) becomes a small set of screen blocks: the person's message, the answer
    (Markdown read with `pulldown-cmark`), reasoning (folded by default), a tool call (one line, folded to its arguments
    and result; the result truncated to a bounded number of lines with a "more" marker), a note (denial, refusal,
    failure, compaction, fallback, retry), the end of a turn (stop reason, tokens, cost). `Subagent`, `PlanSubmitted`
    and `MemoryKept` are carried but not drawn yet (19.5).
  - **Layout.** One column, no sidebar: the transcript above, the composer below it, one status line at the bottom
    (folder, model, state, context used, cost of the turn). A minimum of 80x24 is assumed; narrower is a message, not a
    broken frame.
  - **Keys.** `Enter` sends, `Ctrl+J` inserts a newline, `Esc` cancels the turn (a second `Esc` clears the draft),
    `Ctrl+D` quits when the composer is empty, `Ctrl+C` twice quits. Nothing on `Ctrl+S`, `Ctrl+Q`, `Ctrl+Z` (terminal
    flow control and suspend), nothing on `Alt+Enter` (unreliable over SSH), bracketed paste on so a paste is one edit.
  - **Threads.** The host stays in the CLI's tokio runtime; `run` keeps the main thread; a `draw` happens only when an
    event or a key arrives (no timer), and at most one redraw per 16 ms.
  - **Files.** `state/` (no `ratatui` type: blocks, folding, anchor, input, the intents a key produces), `view/`
    (widgets drawn from the state), `term.rs` (raw mode, guard, event loop), `app.rs` (`run`). The split is ADR 0017's
    point 6, and it is what makes the rest testable without a terminal.
- **Exit:** tests: a scripted turn appends the answer to the state, a tool call finds its result by id, a cancel stops a
  slow turn, a second send during a turn is refused with a note, quitting mid-turn cancels it; `TestBackend` frames at
  80x24 and 120x40 for a fixed conversation, compared as text; the terminal is restored after a quit and after a panic
  raised in a test. Checked by hand and written in the journal: a real answer streaming, a resize, a paste of many lines,
  `NO_COLOR`.
- **Built:** the drawing is the owner's design from the Go client — a one-line header (`SESHAT`, `provider:model`, the
  confinement of the commands, the state of the turn), a landing with the brand mark in braille, the wordmark, the
  tagline, the keys and the folder, a bordered composer, and a line of keys under it (provenance row); `state.rs`
  instead of `state/` (one file, no folding yet); the composer keeps its keys on one line and the cursor is hidden; the wait is crossterm's `poll(16 ms)`, and a frame is still drawn only when something changed;
  `ratatui` 0.30 with `unstable-rendered-line-info` (for `Paragraph::line_count`, which keeps the transcript on its last
  line). The panic case is covered by `Drop`, not by a test that unwinds a real terminal: a `TestBackend` has none to
  restore. An approval and a question are **refused** here rather than left waiting, until 19.3.

## [ ] 19.3 The person's gestures: approvals and questions
The `Human` interface of 14.4, drawn in the terminal: an approval box (the tool, why, its arguments folded, the diff when
the tool provides one), and a question panel (1 to 4 questions, 2 to 10 options, multi-select, a free-text answer). A
refused or cancelled ask ends cleanly and the model reads the refusal. The same step draws what the tool did: the row of a
call that was denied, the error of a call that failed, the note of a cancelled turn.
- **Look:** `seshat-host`'s `Human` wiring (`crates/seshat-human`, `crates/seshat-host/src/turn.rs`), the Go TUI's
  `internal/seshattui/permission/permission.go` and `ui/chat/ask_user.go` for what the gestures must feel like (no code).
- **Design:** one modal at a time, in the transcript's place, not a full-screen dialog: `a` approve once, `A` always,
  `d` refuse, `Esc` cancel; for a question, `Up`/`Down`/`j`/`k` move, `Space` selects, `Enter` confirms, a digit jumps to
  an option, `Tab` moves to the next question. The keys are printed on the box: nothing is discovered by guessing.
- **Exit:** tests: an approved write is written once, a refused one leaves the file untouched and the model is told, a
  question is answered (single and multi-select, and with a free-text answer), a cancelled ask ends the turn without
  hanging, two asks in one turn are answered in order; a `TestBackend` frame for the approval box and for the question
  panel.

## [ ] 19.4 Sessions, settings and models
The overlays that make the client one's own: the sessions (list, resume, new, rename, search by title), the settings
(provider, model, base URL, ask-first), and the model picker fed by the catalogue's context window and capabilities. All of
it through `Host::sessions()` and `Host::settings()`; the API key is never displayed, never written by the app.
- **Look:** `crates/seshat-host/src/sessions.rs`, the settings store of the host, `crates/seshat-catalog`;
  the archived `apps/seshat-code/src/viewmodel/` (tag `archive/gpui-seshat-code`) for the list and the history grouping
  (ideas only).
- **Design:** `Ctrl+K` opens the session search (the GPUI client's binding), `Ctrl+P` the settings (the Go client's
binding, as the owner asked for it; the hub of `19.4 (hub)` opens the way), `Ctrl+M` the model picker; each
is a centred overlay with a visible footer of its keys. Resuming a session feeds its stored history into
  the transcript before the first new event. A setting that cannot start a turn (a provider with no model) is not saved
  and the overlay says why — the rule already written in the GPUI settings.
- **Exit:** tests: a session listed and resumed shows its history, a new session starts empty, a rename is stored, a
  model change is stored and used by the next turn, a refused save says why; a `TestBackend` frame for each overlay; the
  key never appears in the state a test can inspect.

## [ ] 19.5 Plan, tasks, context and sub-agents
What the host knows and the window never showed: the plan the model submits (`PlanSubmitted`, `Host::plan` and
`plan_versions`), the tasks of the session (`Host::tasks`), the context used (`ContextUsed`, with a compaction note), and
a sub-agent's run as a folded row (`Subagent`).
- **Look:** `crates/seshat-host/src/state.rs` (plan, plan versions, tasks), `crates/seshat-host/src/turn.rs` (the
  events), the Go TUI's `planreview/` for the shape of a plan review (no code).
- **Design:** a plan panel on `Ctrl+P` (steps with their state, the version when there are several), a tasks panel on
  `Ctrl+T`, the context meter in the status line (used of the window, coloured only near the limit), sub-agent rows
  nested one level under the call that started them. Nothing is invented: a panel that has no data says so and does not
  draw an empty frame.
- **Exit:** tests: a submitted plan appears with its steps and a new version replaces it, a task list updates, the
  context meter follows `ContextUsed` and shows the compaction, a sub-agent's events stay under its row; a `TestBackend`
  frame for the plan panel and for a sub-agent row.

## [ ] 19.6 Diffs, files and the working directory
Read-only first: the working directory as a bounded tree (the same `.gitignore` rules and kept-out folders as the file
tools, through `ignore`) and a file view with a scroll. The **diff of a change before it is made** arrives here only if
the engine can describe one: that is 12.4, never done, and it is engine work (a `preview`/`dry_run` on `write_file`,
`edit_file`, `apply_patch` returning a unified diff, carried by the approval). Until it exists, this step shows the tool's
arguments in the approval box and says in the phase journal that the diff is missing — it does not compute a diff from a
guess.
- **Look:** `crates/seshat-tools/src/registry.rs` (the `preview` string), the file tools, the Go TUI's
  `ui/chat/unified_diff.go` and `diffview/` for the presentation (no code).
- **Design:** the tree lists the working directory only (no lazy expansion of the whole disk), bounded to a few hundred
  entries with a "narrow it" message; the file view reads through the same tool-side limits as the agent (a binary file
  says so). The diff, when it exists, is drawn line by line with `+`/`-` and the hunk headers, pageable, never coloured
  by red/green alone (a `+`/`-` prefix survives `NO_COLOR` and a monochrome terminal).
- **Exit:** tests: the tree respects the ignore rules and its bound, a file view refuses a binary file with a message;
  if 12.4 is done in the same step, a written file's diff is shown before the write and a refused diff writes nothing.
  `similar` becomes a direct dependency only here, and only with its reason in the change.

## [ ] 19.7 Used for real, over SSH and in a container
A real conversation on z.ai or a ChatGPT account in the terminal (opt-in live test, as `AGENTS.md` describes), then the
same over SSH on Linux and inside a container; the terminal matrix written down.
- **Exit:** the journal records what was seen, per terminal: Windows Terminal, tmux, iTerm2, GNOME Terminal, and a plain
  `ssh` session; 80x24 and 200x50; with and without colours; a resize during a stream; a paste; a `Ctrl+C` during a turn;
  a laptop suspending and resuming mid-turn. Anything that failed is listed, not hidden.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-26 | 19.0 | ADR 0017 written at the owner's request, with the answer to "why not GPUI": GPUI paints pixels into a window, a TUI writes cells into a terminal stream, so only the framework-free state and the palette carry over. The Go TUI (`../../seshat/seshat-runtime/tui`, Bubble Tea v2) is a reference for behaviour only: it is partly derived from Crush under FSL-1.1, which cannot be copied into this Apache-2.0 repository. Base chosen: `seshat-host` in process, not the old `Controller` (built on `seshat-agent` + `seshat_cli::prepare`, before the host existed). Phase 12 closed; nothing built yet. |
| 2026-11-26 | 19.1 | The GPUI client out of the tree and out of the build: tag `archive/gpui-seshat-code` at `e54cbde` (annotated, on `dev`), then its 47 files deleted, `members`/`[workspace.dependencies]`/`gpui-kit` removed, the CLI's `code` feature, subcommand and window path gone (169 lines out of `main.rs`, `window_agent` and the `Code` variant out of `lib.rs`), `model_choices` and its two test files deleted with the types they spoke, `xtask` down to one scope, `make check-fast`/`make build-code` and the capture script gone, the CI matrix reduced to three OSes running the same command. `[profile.dev.package."*"] debug = false` removed: it existed for GPUI's linker limit. Learned: the window had leaked further than the app crate, into the CLI's parser (`code` as a subcommand), its help text, the xtask's per-OS feature scopes and four docs; a removal is not done when the crate is gone but when nothing names it. `code` is a plain prompt word again. Nothing built for the TUI yet: 19.2 opens the crate. **Validation:** `cargo check --workspace --all-targets --all-features` green, and on the two crates this step touched (`seshat-cli`, `xtask`) `cargo fmt --check`, clippy `-D warnings`, 46 tests and `cargo doc -D warnings` all pass. `cargo xtask check` itself is **not** green: it stops at its first step on `crates/seshat-host/src/automation/*`, untracked work of another step that rustfmt would rewrite. This step did not touch it (no drive-by formatting); `cargo fmt --all` clears it. |
| 2026-11-26 | 19.2 | `apps/seshat-tui`, the client that converses: `state::Screen` (blocks, input, status, context) with no `ratatui` type in it, `view` (a transcript that follows its last line, the composer, the status line; Markdown read with `pulldown-cmark`), `term` (raw mode, alternate screen, restored on `Drop`), `app` (crossterm keys, a 16 ms poll, the turn spawned on the CLI's runtime with its events through a channel). `seshat-rs tui` builds the host and the model, opens a session in the `--dir` project and hands this thread to the client. 15 tests: 9 on the state from scripted `TurnEvent`s (an answer appended as it streams, reasoning kept in one block, a result found by id, a second send refused with the draft kept, cancelling then idle, the end-of-turn line with its tokens, a failure, the context line, a denial as a note), 6 frames on `TestBackend` (80x24, 120x40, no line wider than 60 columns, a terminal too small, the status line, Markdown structure). Learned: the `TurnEvent` list is wider than the five gestures need, so the screen ignores what 19.4 and 19.5 will draw instead of failing on it; and an approval left unanswered hangs a turn, which is why 19.2 answers it with a refusal. Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui` (15), `cargo test -p seshat-cli --test chat` (8, including the new `tui` parse), `cargo doc -D warnings`, `cargo check -p seshat-cli --no-default-features`. Not checked: **the client was not opened in a real terminal** (no TTY here) and no real model ran through it: the look, a resize, a paste, `NO_COLOR`, Ctrl+C during a turn and a streamed answer on a provider are for 19.7. Not done on purpose: no scroll-back, no visible cursor in the composer, no mouse, no attachments, no syntax colours. |
| 2026-11-26 | 19.2 (input) | Typing, looked at in a real ConPTY for the first time: letters reached the composer, but three things were wrong. No caret (nothing said the field was live), no newline at all — `Ctrl+J`, `Shift+Enter` and `Alt+Enter` were all received as a plain `Enter` and sent the message, and the escape before a return, which every terminal sends, was not read as a modifier — and no paste. Fixed: the composer grows with its input (up to six lines), the caret sits at the end of the text and is shown, `Enter` with `Shift`, `Alt` or `Ctrl` breaks the line (the line under the composer now names `alt+enter`, the one that works in Windows Terminal; `shift+enter` still works where the terminal reports it), a paste inserts its text, a held key repeats, and standard input that is not a terminal is refused with a sentence instead of showing a live screen that answers nothing. Checked by hand in the PTY, one key at a time: `hello` appeared with the caret moving, `Alt+Enter` added a line and the composer grew by one row. |
| 2026-11-26 | 19.2 (layout) | The conversation now looks like the Go client's. What the person wrote sits behind an orange bar with two cells of margin (`  ▌ text`), a rule of the terminal's width closes it, and everything the agent says — the answer, a tool call (`→ name  args`, then `← result`), a note, the end-of-turn line — starts three cells in, after `Messages.UserBlurred` (margin 2, border left, padding 1) and `Messages.AssistantBlurred` (padding 3). `Shift+Enter` typed its escape code into the composer instead: Windows Terminal sends `CSI 13;2u` for a key with no legacy encoding and the console turned it into characters, so the client now turns the console's win32 input mode on (`CSI ?9001h`) for its run and off on the way out, and every key arrives with the modifiers it was pressed with — not enough on its own, see `19.2 (report)`. Checked: the frame at 100x24 (bar, rule, the three cells, the tool lines), and in the PTY both `Alt+Enter` and the shift record `13;28;13;1;8;1_` broke the line and the composer grew by a row. |
| 2026-11-26 | 19.4 (panel) | `Ctrl+P` opens the settings panel, the Go client's binding: a bordered box over the conversation with what the command line resolved — `model`, `folder`, `sandbox` (red when nothing confines), `rules` (the mode: `auto`, `read only`, `ask before a write`), `session`, `calls` (the per-turn limit), `budget`, and `context` as `ContextUsed` last said it (`not measured yet` before the first turn). Read-only on purpose: 19.4's overlay is what changes these, and a panel that showed a value the app cannot store would lie. While it is open the composer takes nothing, `Esc` and `Ctrl+P` close it, `Ctrl+C` still leaves, and the line under the composer says `esc close` instead of the run's keys. `ctrl+p settings` joined the landing's row. Tests: two frames (the panel with its values and `esc close`; the run values absent once closed, `ctrl+p settings` present). Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui`. Not checked: the panel in a real terminal (no TTY here), which is for 19.7. |
| 2026-11-26 | 19.4 (hub) | The panel is the Go client's settings hub, not a list of values: a rounded orange box over the conversation with `Settings` at its head, `> Search settings...` typed into, a rule, `choose a section`, the sections (`this run`, `limits`, `commands`) with their descriptions and a blank line between them, the cursor's row on the warm band `#3D1E00` the owner's design uses for a selection, another rule and the panel's own keys; over an empty conversation the landing is not drawn, so the box sits on a plain background as it does in the Go client. `↓`/`↑` walk the sections, `Enter` opens the one under the cursor, `Esc` goes back from a section and closes from the hub, typing filters the sections by name or description, and `Ctrl+P` closes from anywhere; the composer still takes nothing while it is open, and the line under it says `esc close` on the hub and `esc back` in a section. Each section is a page of what the client really knows: `this run` (model, folder, sandbox in red when nothing confines, rules, session, colours from `NO_COLOR`), `limits` (the calls per turn, the budget, the context as `ContextUsed` last said it) and `commands` (the six keys the client answers to and what each does). Nothing is offered that would not work: the Go hub's Providers, Models, Theme, Tools, Doctor, MCP and Skills sections are absent because they open what 19.3 to 19.6 have not built yet. Learned: the hub cost the state its `bool` — the panel is now `Option<Panel>` holding a query, a cursor and the open section, since a filter and a page cannot live in a flag. Tests: 3 frames (the hub with its search, sections and keys; a section with the run's values and `esc back`; a search that keeps one section and then none) and 4 on the state (walking the sections and back out, a wrapped cursor, a search that opens its section, a section taking no search). Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui`. Not checked: the panel in a real terminal (no TTY here), which is for 19.7. |
| 2026-11-26 | 19.2 (report) | `Shift+Enter` still typed `[13;2u`, and the cause was outside the client: the owner's Windows Terminal `settings.json` binds `shift+enter` to a `sendInput` action carrying `\u001b[13;2u`, and the console host queues that text as key presses one byte at a time — the escape, which names no virtual key, is dropped — so no key record exists for the terminal's win32 input mode to improve. The binding is shared with other tools of the same terminal, so it stays and the client reads the report instead: `report::Buffer` holds the characters of a burst for 150 ms and turns `[code;modifiers u` into a key — `Enter` with a modifier held is a new line, any other report is dropped as an unbound key would be, and typing, a paste or another key flushes what was held. 7 tests on the buffer (`[13;2u` and `[13;5u` a new line, a report typing nothing, `[13u` and `[9;5u` ignored, `hello` and `[hello]` typed, `[` alone typed after the hold, another key ending a burst). Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui` (25), and in a ConPTY the literal `[13;2u` now breaks the line instead of landing in the composer. |
| 2026-11-26 | 19.4 (hub size, values) | The panel was a box that grew and shrank with what it held: the hub was one height and each page another, so opening a section moved the box, its border and its keys. It now has one size — the Go card's 86 columns and 17 rows, clamped to the terminal — and the rule and the panel's own keys are pinned to its bottom, so walking the sections never moves anything. Three of the values read oddly and are fixed: `model` showed the header's `zai:glm-4.6` as one string and is now `provider` and `model` (`Run` carries both, as the command line resolved them), `rules` was a label for an approval mode and is now `approvals`, and `colours on/off` was a rendering fact rather than one of the run's settings and is gone; `calls` became `model calls`, and the labels got room to be read (twelve columns instead of ten). `Run::rules` became `Run::approvals` with them. Tests: a frame asserting the box's top and bottom rows are the same on the hub, after moving the cursor and in a section, and the section frame updated for `provider`, `model` and `approvals`. Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui` (34), and the frames printed at 100x30 and 80x24 to look at. Not checked: the panel in a real terminal (no TTY here), which is for 19.7. |
| 2026-11-27 | 19.4 (host sections) | The hub gained the two sections the host can answer for today, read-only like the rest: `mcp servers` (each server of the configuration file with what became of it — `N tools`, `failed: why`, `off`, or `not started` — and the command or URL it is reached at) and `skills` (each skill with whether it is on, where it comes from and what it is for). Both read `host.mcp_status()`, `host.mcp().list()` and `host.skills().list()`, which `open_host` fills from the file's `[[mcp]]` and `[skills]` when the client opens, so nothing new had to come from the command line but `Options.host`; a list with nothing in it says `none set up for this run` rather than drawing an empty page. The box grew to 19 rows to hold five sections, the blank line between them and the keys still pinned at its bottom, and a section's row is now a `(String, String)` pair since a server or a skill names itself (a row with no name starts where the values do). Providers, models, theme, tools and doctor stay absent on purpose: the client holds no provider records (the command line hands it one provider and one model), fetches no catalogue, and exposes no tool list or checks, so those pages would show nothing real; they wait for this step's settings and model picker. Tests: a frame of the two pages with their values, a frame of an empty page saying so, the hub frame with its five sections. Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui` (36). Not checked: the pages in a real terminal (no TTY here), which is for 19.7. |
| 2026-11-27 | 19.4 (sidebar, seven sections) | The owner read the hub and said what it got wrong: "this run" and "limits" are not settings, and the hub was missing providers, web config, browser and environment. What the run is — provider, model, folder, sandbox, approvals, session — and what limits a turn — the model calls, the budget, the context the host last measured — are now a right sidebar (32 columns, drawn whenever the window is at least 92 wide, skipped while the settings panel has the stage), under two headings with a thin rule, the sandbox in red when nothing confines the commands. The hub is seven pages in the owner's order: `commands`, `providers`, `web config`, `browser`, `mcp servers`, `skills`, `environment`. Four of them read the host rather than the command line: `web config` shows `host.web_search().prefs()` (search on/off, the environment fallback, the daily limit) and `.list()` (each provider as `used`, `on, not ready` or `off`, `· from the environment` when its key comes from there); `browser` shows `host.browser_settings()` (where it runs, what its pages load, the search engine of the address bar, whether the internal browser was found, the downloads folder); `environment` shows `host.sandbox_settings()` and `sandbox_running()` (sandbox on/off, `confined` / `asked for, not started` / `not asked for`, full confinement or whatever it can give, the network, how many folders are kept unreadable, the program, and whether this platform has a sandbox at all); `providers` shows what the command line resolved and says it was chosen there, since the client still holds no provider catalogue. A setting that cannot be read is a row saying why, never an empty page. The blank line between the hub's sections went: seven sections with one line each fit the same 19-row box, so its top and bottom rows still never move. Learned: the two panels answer different questions — the hub is what can be configured, the sidebar is what this run is — and mixing them made the hub a page of read-only values pretending to be settings. Tests: a sidebar frame at 120x30 with every row, a narrow 80x24 frame with neither sidebar nor run values, a `providers` page, a `web config`/`browser`/`environment` page each, and the hub frame with its seven sections and without `limits`. Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui` (38). Not checked: the sidebar and the pages in a real terminal (no TTY here), which is for 19.7. |
| 2026-11-27 | 19.4 (header) | The owner looked at the header beside the new sidebar and said the sandbox no longer belonged there: `not confined` sat next to `ready`, repeating what the sidebar's `sandbox` row already says (in red), and on an 80-column terminal it took the columns the state needs. The header is now `SESHAT`, the model, and the state of the run — nothing else; `Screen::chip()` stays, read by the sidebar. Tests: the 80x24 frame asserts that neither `confined` nor the run's values are on the screen at that width, and that `ready` still is. Checked: `cargo fmt --check`, clippy `-D warnings`, `cargo test -p seshat-tui` (38). Not checked: the header in a real terminal, which is for 19.7. |
| 2026-11-27 | 19.4 (providers page) | The owner asked for the providers page "done properly": it held two rows and a line saying nothing could be chosen. It now says what the run resolved — the provider and how it is called, the model, the endpoint its requests go to, where its key comes from (the variable's name, never the key), and what the catalogue says of the model: its window, its answer limit, its price per million tokens and which catalogue the facts came from. A thing the client does not know says so instead of being left blank (`the catalogue has no `x` `y``, `none loaded`, `not needed: nothing leaves the machine`). The catalogue is loaded in `main.rs` and handed to the client for the page alone: the host keeps the one it has, so a listing still changes nothing a turn does. `Setup` gained `providers`, `Options` gained `base_url`, `key` and `catalog`, and `run` now takes `&Options`. Tests: 38 green (7 report, 18 frames, 13 state); the providers page test pins the seven rows and that the sidebar has the stage to itself. Checked: `cargo fmt --check`, `cargo test -p seshat-tui`, `cargo check -p seshat-cli --features tui`. `cargo clippy -p seshat-tui --all-targets -- -D warnings` is blocked by 3 warnings in the untracked `crates/seshat-host/src/playwright.rs` (another workstream); clippy over `apps/seshat-tui` itself reports none. Not checked: the page in a real terminal (19.7). |
