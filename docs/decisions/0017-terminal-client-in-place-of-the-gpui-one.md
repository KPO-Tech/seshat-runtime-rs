# 0017 — The terminal client, in place of the GPUI one

- **Status:** accepted (2026-11-26, by the owner: he asked for it and opened 19.1 the same day). Phase 19 is built on it.
- **Applies to:** a new app `apps/seshat-tui`, `crates/seshat-cli` (the `tui` command and its feature), `apps/seshat-code`
  (archived), `docs/roadmap/phase-12-seshat-code.md` (closed).
- **Follows:** 0004 (the first app is seshat-code, in GPUI), 0008 (one Rust host, and the rich apps on Tauri), 0016 (the
  licences). **Changes** 0008 in one point: the GPUI client is not kept as a lab but archived, and the light client is the
  terminal one.

## Context

**What the owner asked.** On 2026-11-26 he asked to stop the GPUI `seshat-code` and turn this app into "a kind of TUI",
entirely in Rust, to develop here together, on `seshat-host` as the base. Two things came with the request: why GPUI is
not reused "to make the TUI easier", and the TUI he already wrote in Go, at `../../seshat/seshat-runtime/tui`.

**GPUI cannot draw a terminal.** GPUI is Zed's window framework: it lays out a scene and paints it as **pixels** into an
operating-system window (Metal, DirectX, Vulkan through `wgpu`). A terminal user interface is the opposite output: it
writes **characters and escape sequences** into a pseudo-terminal and lets the terminal emulator choose the font, the
cell grid and the colours. Nothing in GPUI targets that stream, so "GPUI for the TUI" produces a window that *looks* like
a terminal — which is a legitimate product (it was the owner's first idea in ADR 0004) but is not a TUI: it needs a
display, it cannot be used over SSH or in a container, and it does not run where the Go TUI runs. What does carry over
from the GPUI work is the shape, not the code: the conversation rules kept in a state object that knows no framework
(`viewmodel::Screen`, steps 12.2 and 12.3b.1), the settings, and the tokens of the palette, which become ANSI colours
instead of GPUI colours.

**What the Go TUI is.** A Go module of its own (`tui/`, `module github.com/KPO-Tech/seshat-runtime/tui`), built on Bubble
Tea v2 with Lip Gloss, Glamour and Chroma. It imports more than ten internal packages of the Go runtime (db, memory,
providers, rag, modes, tools...), so it cannot be built here, and its README says part of it is derived from
[Crush](https://github.com/charmbracelet/crush) under the **Functional Source License 1.1 (MIT Future License)** — a
licence that forbids competing use and cannot be relicensed as Apache-2.0. **It is therefore a reference for behaviour,
never a source of code** (no file, no function, no text), and no `docs/provenance.md` row is needed because nothing is
copied. What it proves is the shape of the product: a composer, a streamed transcript, folded tool rows (about forty
renderers, one per tool or block, under `internal/seshattui/ui/chat/`), a permission dialog, a diff view, a plan review,
the sessions, the settings, the shell output. Phase 19 takes the first four in terminal form; the rest is listed there as
later.

**What the repository has to build on.** `seshat-host` already holds what an app needs: `Host::start_turn(TurnRequest) ->
TurnHandle` and its `TurnEvent` stream, `Host::answer`, `sessions()`, `settings()`, `agents()` (the presets),
`tasks(session)`, `plan(session)` and `plan_versions(session)`, the `Human` interface of 14.4 (one shape for a permission
and for a model's question), the compaction, the catalogue and the prompt. The GPUI client does **not** sit on it: its
`Controller` was built in 12.2 on `seshat-agent` plus `seshat_cli::prepare`, before the host existed, and knows neither
presets, nor plan, nor tasks, nor sub-agents. Keeping it would mean either freezing the terminal client at the
`seshat-agent` level or rewriting the controller anyway.

## Decision

1. **The terminal client is its own app**: `apps/seshat-tui`, opened by `seshat-rs tui` (cargo feature `tui`, on by
   default, left out for a build with no terminal). It is not a mode of `seshat-code`, and it is not "Seshat Studio in a
   terminal": it is the client for the places a window cannot go — SSH, containers, tmux, a machine with no display.
2. **It is built on `seshat-host`, in process.** The app calls the host directly: one turn at a time through
   `start_turn`, the events read as plain data, the person's answers through `Host::answer`, the sessions, settings,
   presets, plan and tasks read from the host. No HTTP, no `seshat-serve`, no port, no second definition of a session.
   Sessions, keys, settings, plan and tasks are then the same in the terminal, in Studio and in the CLI — that is the
   reason for the host, and the reason the `Controller` is not reused.
3. **The GPUI client is archived, not repaired.** `apps/seshat-code` leaves the workspace build (its member, its
   `[workspace.dependencies]` entry, the CLI's `code` feature) after the tag `archive/gpui-seshat-code`, at the last
   commit that carried it; the code stays in that tag, in the history and in the phase 12 file as a record of what was
   learned. ADR 0004 is superseded for the
   client, and phase 12 is closed. `seshat-rs code` goes with it: the name stays free for Studio's Code area.
4. **The terminal side is `ratatui` + `crossterm`** (both MIT), pinned exactly in the workspace when step 19.2 adds them.
   `ratatui` gives the immediate-mode widgets and a testable buffer backend; `crossterm` gives raw mode, the alternate
   screen, resizes, bracketed paste and key events on Windows, Linux and macOS. No TUI framework above them (no Bubble
   Tea equivalent) and no syntax highlighter: Markdown is read with `pulldown-cmark`, already a workspace dependency.
5. **Two threads, one direction.** The host lives in the CLI's tokio runtime; the main thread belongs to the terminal
   (draw, read a key, draw again). The app never awaits on the main thread: turn events arrive on an `mpsc` channel, the
   person's answers go back through the host's channel, and a cancel is a message to the turn's handle. A guard restores
   the terminal on every exit path, a panic included.
6. **The state is separate from the terminal**, as `viewmodel::Screen` was from GPUI: one module holds what the screen
   shows (blocks, folding, scroll anchor, selection, input, overlays) with no `ratatui` type in it, one draws it into a
   `Frame`, one turns a key into an intent. The first is tested from scripted `TurnEvent`s; the second is tested against
   `ratatui::backend::TestBackend` buffers. What only a real terminal shows (colours, fonts, tmux, SSH, a resize under a
   debugger) is checked by hand and written in the journal.
7. **Nothing else in v1**: no server, no protocol, no PTY in the app (the shell panel reads the tool results, it does not
   host a terminal), no mouse, no images, no plugins, no remote attach. Each of those is a later decision, not a hidden
   part of this one.
8. **Its v1 is five gestures, not a window in a terminal**: converse, approve or refuse, answer a question, resume a
   session, see the plan and the tasks. The scope and the non-goals are in
   [phase 19](../roadmap/phase-19-terminal-client.md), and the roadmap is where they change.
9. **The Go TUI is read, never ported.** Its licence forbids it (above), and its engine is the Go one. It is cited in the
   phase as the reference for what the gestures must feel like, with its key bindings and its dialogs, and nothing else.

## Consequences

- New dependencies come with the app only: `ratatui`, `crossterm` and what they pull, plus the existing
  `pulldown-cmark`. None reaches the library crates. Their versions are pinned exactly, like GPUI's were.
- `seshat-cli` gains the feature `tui` and the `tui` subcommand, and loses `code` and the `seshat-code` dependency. A
  build without the feature is what a pipeline or a machine without a terminal uses.
- The binary stays one: `cargo install` gives `seshat-rs`, and `seshat-rs tui` opens the client. No separate installer.
- What is lost with the window: rich Markdown (tables, images, links), the visual identity of the GPUI design system,
  mouse, and the ability to show anything the terminal grid cannot hold. That is accepted: the window's client is Studio
  (ADR 0008), and this one is for the opposite situations.
- The GPUI app's 6 900 lines stop being built and maintained. The one idea worth keeping — the framework-free state —
  is rewritten against `TurnEvent`, not moved: its types are the agent's, not the host's.
- ADR 0008's "When to look again" loses its fallback: going back to GPUI now means restoring the archive tag, not
  resuming a live client. If that day comes, it is a new decision.
- The Windows dev profile's `debug = false` for dependencies exists because of GPUI's linker limit (LNK1318); step 19.1
  checks whether it is still needed and says so instead of leaving a comment that explains nothing.
- Nothing in `../../seshat/seshat-runtime` or `../../seshat/SeshatOS` changes.

## Not decided here

The key bindings, the layout and the colours (designed in 19.2 and written there); the exact version of `ratatui`; whether
the diff view uses `similar` (19.6, with its reason); what comes after v1 (attachments, shell panel, git, LSP, skills);
and whether a remote attach (a protocol over the host, `seshat-serve`) is ever wanted. Each gets its own step or ADR.
