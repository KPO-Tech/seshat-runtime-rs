# 0004 — The first app is seshat-code, in GPUI

- **Status:** accepted; **superseded in part by [0008](0008-host-and-rich-apps-on-tauri.md)** (2026-11-15): the framework
  of the first app (GPUI, now paused, to Tauri) and its scope (a coding client, to the SeshatOS chat and code areas).
  **Superseded for the client by [0017](0017-terminal-client-in-place-of-the-gpui-one.md)** (2026-11-26): the GPUI app is
  archived and a terminal client takes its place. The rest stands: one binary, one configuration, the sessions shared
  with the CLI; the TUI for SSH and machines without a display, planned here in point 4, becomes that client.
- **Date:** 2026-11-14 (framework changed the same day from Slint to GPUI, at the owner's request)

## Context

Phases 0 to 11 are done: the library runs for real through the `seshat-rs` CLI against z.ai and a ChatGPT account, with
the core tools (web, the full shell with background jobs, reading of images, PDF and notebooks, tolerant editing and
patches), sessions, memory, MCP, skills, the sandbox and egress control. ADR 0002 kept every full-screen interface out
of this repository, and `AGENTS.md` lists "a desktop or web frontend" as out of scope.

The owner's target architecture (kept privately) plans public terminal tools next to the runtime: first a rich app,
then a TUI for SSH and machines without a display, both installed from the terminal only. It first described the rich
app as a window that looks like a terminal. On 2026-11-14 the owner chose instead to build **seshat-code** first: an
app for coding with the agent. The TUI comes later, by taking back the Go one the owner wrote, if it is still sound.

The framework was open: GPUI (with `gpui-component`) as the candidate from the start, or Slint, if its licence allows
our use. A first version of this decision chose Slint; the owner went back to GPUI the same day: it is tried first,
and something else only if it does not really work.

## GPUI and its components (checked 2026-11-14)

- `gpui` (Zed's UI framework) and `gpui-component` (`longbridge/gpui-kit`) are both **Apache-2.0**, like this
  project: no fee, no attribution screen, no limit on how the app uses them beyond the licence's notices.
- `gpui` on crates.io stops at 0.2.2 (October 2025); `gpui-component` 0.9.1 (November 2026) depends instead on
  `gpui-pre` `=0.3.12`, a published snapshot of Zed's GPUI, and related `gpui-pre-*` crates, at exact versions. We pin
  the same exact versions and move them together; the licence of `gpui-pre` is confirmed in step 12.1.
- GPUI is most mature on macOS; its Windows support is newer, and the work happens on Windows: that is what 12.1 checks
  first.

## Slint's licence, the fallback (checked 2026-11-14)

Slint is offered under three licences. The one that fits is the **Royalty-free License 2.0**: free use, modification and
distribution of Slint **as part of** a desktop, mobile or web application, open source or not, with no fee. Our own
code stays Apache-2.0. The conditions:

- **Attribution:** show the `AboutSlint` widget in the app's About screen (reached from its top-level menu), or show the
  Slint attribution badge on the public page where the binaries are downloaded. If Slint is ever used, we would do the
  first, and the second once a download page exists.
- **Not allowed:** embedded systems; distributing Slint alone; distributing an application that **exposes Slint's APIs**,
  in part or in whole. With Slint, seshat-code could never let third-party code (plugins, generated interfaces) drive
  Slint directly; anything of the kind would go through our own types, or need GPLv3 or the commercial licence.
- License notices in Slint's sources stay as they are.

GPLv3 would also be allowed but would put the whole application under GPL-compatible terms; the commercial licence is
paid. Slint is only the fallback if GPUI fails; this is kept so that fallback starts from a checked licence.

## Decision

1. **The first app is seshat-code**, a native window for coding with the agent, in a new crate `seshat-code` of this
   workspace, opened by `seshat-rs code`. The CLI keeps one binary and one configuration (the same `config.toml`, the
   ChatGPT sign-in, the sessions file). The app is behind a cargo feature of the CLI, on by default, so a build for a
   machine without a display can leave it out; without a display, `seshat-rs code` says so and the CLI still works.
2. **GPUI with `gpui-component`, directly.** A first step checks it against written criteria before any feature is
   built: Windows first, then Linux and macOS; streamed text (a long answer appended token by token) and a long history
   without stutter; text input with selection and IME; a code view with a monospace font; binary size; start time.
   Another framework (Slint first, under the licence checked above) is tried only if GPUI does not really work, and the
   result is written in the phase journal.
3. **The MVP**, in this order: the conversation (streamed answers, tool calls shown and folded, approvals in the window,
   several sessions, resume); the changes (every `write_file`, `edit_file` and `apply_patch` shown as a diff and accepted
   or refused before it is written); the working directory (a tree and a read-only view of a file, with syntax
   colours); the terminal (commands and background jobs, their output followed, stopped). A small MVP done well comes
   before a large one.
4. **A boundary between the window and the engine.** The window never reaches into the agent loop: it talks to a
   session controller (commands: send, cancel, approve, refuse, resume, list; events: the agent's stream as plain data).
   The controller lives in-process for now. A protocol over it (for the Go TUI, or a remote window) comes with the TUI
   phase and needs no change to the window.
5. **Installed from the terminal only**: `cargo install`, then a script (`curl ... | sh`, `irm ... | iex` on Windows),
   Windows first. No graphical installer. Signing and notarisation wait for a real release.
6. **`AGENTS.md` changes**: a desktop or web frontend stays out of scope, except the public tools of this repository's
   own plan, today seshat-code. A copy of SeshatOS, its Shell or its apps stays out.

## Consequences

- New dependencies come with the app only: GPUI, `gpui-component` and what they pull, a syntax highlighter (chosen in
  its step). None reaches the library crates. Their versions are pinned exactly and moved together.
- The file tools need a way to say what a change would do before doing it, so the window can show the diff and ask: a
  library change, made in that step, usable by every host (the CLI can show the same diff).
- The app's tests drive the session controller without a window; what only a window shows is checked by hand and
  written in the journal, with screenshots when they help.
- The steps are in [`roadmap/phase-12-seshat-code.md`](../roadmap/phase-12-seshat-code.md). The TUI, the protocol for it,
  bindings and a server for SeshatOS need their own decision, later.
- Nothing in SeshatOS or the Go runtime changes.
