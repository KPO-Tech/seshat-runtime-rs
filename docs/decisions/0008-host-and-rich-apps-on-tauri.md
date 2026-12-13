# 0008 — One Rust host for the apps, and the rich apps on Tauri with the SeshatOS frontend

- **Status:** accepted (2026-11-17, by the owner; proposed 2026-11-15). Phases 14 to 16 are built on it.
- **Applies to:** a new crate `seshat-host` and the crates around it, `apps/seshat-code`, `apps/seshat-code-tauri`
- **Follows:** 0002 (the first host is a CLI), 0004 (the first app is seshat-code, in GPUI), 0005 (its design system),
  0007 (its settings). **Changes** 0004 in two points: the framework of the first app, and the scope it carries.

## Context

**What the owner now wants.** The products are rebuilt as independent applications, each with its own backend in Rust:

- **The desktop app** (working name **Seshat Studio**, proposed by the owner) is the current SeshatOS without Knowledge
  and the Store: the same tasks, search, settings, previews and tools, with two distinct areas, like Claude's own apps:
  a **Chat** (the chatbot, where the generative UI is available) and a **Code** area (the agent at work on a project,
  reached only by project, with the generative UI off by default and a setting to switch it on). It replaces the
  earlier idea of a separate chatbot app next to seshat-code.
- **Knowledge / RAG** is another application, apart.
- **SeshatOS** becomes the management platform: it provides the SDKs (identity, authentication, workspace, projects,
  ...) that every application uses, and the way platforms are integrated.
- `seshat-rs` (the CLI) must do locally what the Go `seshat-backend` did for the apps, so that seshat-code works whole,
  offline, without the cloud.

**What was measured** (2026-11-14 and 15, one Windows 11 machine, release builds, idle on the home screen, the same
fake model; scripts in `../seshat-spikes/bench`):

| | GPUI `seshat-code` | Tauri + the SeshatOS React frontend |
|---|---|---|
| Time to a painted sidebar (median of 10) | 539 ms | 1 211 ms |
| Memory of the interface, private | 66 MB (runtime included) | 206 MB (7 processes), plus 77 MB for the Go backend |
| Files to ship | one 45 MB binary | 12 MB shell + 21 MB frontend + a 105 MB Go backend (WebView2 not counted: Windows has it) |
| Look and feel | rebuilt by hand; a visible gap to SeshatOS remains after many rounds | identical to SeshatOS |

Not measured, and not relied on: smoothness while a long answer streams and while 500 messages scroll, text sharpness
by overlay, the Electron baseline of today's SeshatOS.

**What the scope means.** The renderer of SeshatOS is 6 MB of sources: previews of PDF, Word, PowerPoint and Excel, an
embedded terminal, Mermaid, KaTeX, charts, the settings, the search. Matching it in GPUI is months of work, and the
owner's own reading after the rounds of adjustments was that the difference gained nothing for the cost.

**What the work is, on the Tauri side.** The Electron main process is 5 600 lines of TypeScript (terminal, built-in
browser, voice, local models, updates, notifications, secure store, backend launch). The Go backend is about 56 000
lines over 28 domains. Neither is copied: each is inventoried, then rebuilt only for what the apps need.

## Decision

1. **The rich apps are Tauri + the SeshatOS React frontend**, reused and cleaned, not rebuilt: the desktop app (Seshat
   Studio: Chat and Code areas) and, apart, Knowledge. The GPUI `seshat-code` is **paused**, kept as a working lab for
   performance and for a lighter client, and it is not deleted. *(Since [0017](0017-terminal-client-in-place-of-the-gpui-one.md),
   2026-11-26, it is archived rather than paused, the light client is the terminal one, and `seshat-rs code` left with it
   in phase 19.1.)* This is reversible: see "When to look again". The name `seshat-code` then stays with the GPUI client;
   the spike's folder is renamed when the app is built on the host (14.9).
2. **The Go backend's local work moves into `seshat-host`**, a **library crate**, not into the `seshat-cli` binary. It is
   what an app links: sessions, providers and models, settings, projects and files, documents, artifacts, the approvals
   and questions to the person, the compaction, the assembly of the system prompt. `seshat-cli` stays a thin front
   (terminal, and a `serve` mode over HTTP for tests and integrations). The Tauri apps call `seshat-host` **in process**
   (Tauri commands), with no port, no CORS and no "local session without proof": the three things the spike had to work
   around.
3. **Two crates sit under the host and are useful alone:**
   - `seshat-catalog`: the models catalogue (the models.dev snapshot, merging, overrides, defaults by model family, the
     context window of each model), following the architecture already decided in the Go runtime: no hand-written lists.
   - `seshat-prompt`: the assembly of the system prompt by stages (the Go `internal/prompt`: the general and shared
     texts, the stages, the git context, modes).
4. **The platform is a set of traits, not a dependency.** `seshat-host` defines `Identity`, `Workspace` and `Projects`
   (names to settle in 14.7) and ships a **local** implementation: one user, folders as projects. The SeshatOS SDK is
   one more implementation, added when it exists. So seshat-code works alone, with no SeshatOS and no account, and each
   application stays independent.
5. **One interface to the person.** A model's question (`ask_user`) and a permission approval are two forms of the same
   thing; they go through one `Human` interface that each app implements its own way (a card in the window, a prompt in
   the terminal).
6. **The generative UI is a setting of the area and of the project**, on in Chat, off by default in Code. In the React
   frontend it already exists; this is a switch, not a build.

### Where each part of the Go backend goes

| | Goes to |
|---|---|
| Sessions, history, titles, search | `seshat-host` (exists in part: `seshat-store`) |
| Providers, models, keys by environment variable, defaults | `seshat-host` + `seshat-catalog` |
| System prompt, modes | `seshat-prompt` |
| Tools: files, shell, web, memory, skills, MCP | exist as crates; the host registers them |
| Tools missing: `ask_user`, sub-agents, tasks and plan, `tool_search`, git, browser | new, in order (phase 14) |
| Compaction | exists in `seshat-agent`; the host wires it to the model's window and the summary model |
| Documents (PDF, Office, OCR), repo map, LSP, notebooks, artifacts, image and voice | later lots, each its own step |
| Identity, organization, rights, synchronisation, admin screens | **SeshatOS SDK**, behind the traits; local stub meanwhile |
| Organization connectors, automations, administration | SeshatCloud: **not** rebuilt here |
| Notifications and social tools (Slack, Discord, e-mail, WhatsApp, Telegram, Reddit, Twitter, reviews) | dropped; may return as MCP extensions |

## Consequences

- `AGENTS.md` lists "a desktop or web frontend" and "a product backend (HTTP API for SeshatOS)" as out of scope, and calls
  the Go runtime and SeshatOS the priority. Accepting this ADR means editing it, in its own `docs:` change: the host and
  the Tauri apps become part of the plan, and the statement of priority changes with the owner's.
- ADR 0004 is superseded for the framework of the first app (GPUI to Tauri) and for the scope (a lean coding client to
  the SeshatOS chat without Knowledge and the Store). Its other decisions stand: one binary, one configuration, the
  sessions shared with the CLI.
- The Go runtime and `seshat-backend` are not changed by this work and stay in use until the Rust host covers what the
  apps need.
- The Tauri shell gets a **native bridge in Rust** for what Electron gave: files and dialogs, a terminal (pty),
  notifications, secure storage, updates, the single instance, and the built-in browser (the hardest: first a separate
  window). That is a known, listed cost of this choice.
- WebView2 (Chromium) makes Windows render as SeshatOS does. macOS (WKWebView) and Linux (WebKitGTK) are **not**
  Chromium: fonts, blur and some animations can differ, and must be tested before those platforms are promised.
- The spike in `apps/seshat-code-tauri` is a measuring tool, not the product. It is reviewed, cleaned and rebuilt on the
  host once the host exists, not before.

## When to look again

Go back on the choice of Tauri for seshat-code if, once the host is in place, any of these is true: the streamed answer
or the long history is not smooth in the webview (to measure, 80 chunks per second and 500 messages, on both
engines); the macOS or Linux webview differences cannot be closed; or the native bridge costs more than the interface it
saves. The GPUI client was the way back; since ADR 0017 it is archived (a tag, not a live client), so going back means
restoring that tag and deciding it again.

## Not decided here

The names of the traits and the shape of the host's API (14.7); how the frontend's HTTP client is adapted to commands
(14.9); the order of the later tools (browser, git, documents). Each gets its design in its own step.
