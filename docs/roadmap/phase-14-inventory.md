# Phase 14 — Inventory of the Go backend's local work (step 14.1)

What the SeshatOS frontend asks of the Go backend, class by class, and what each becomes. Method, so it can be redone:

- **Backend side:** the 131 routes registered in `../../seshat/SeshatOS/seshat-backend/internal/api/routes.go`
  (`apiV1.Handle*`, listed with `grep`), about 56 000 lines over 28 domains in `internal/`.
- **Frontend side:** every call with a literal path to `api.get/post/put/patch/delete`, `request` and the stream
  transport, in `../../seshat/SeshatOS/seshat-desktop/src/renderer` (about 140 path-and-area pairs; the same path often serves
  several areas), grouped by the folder of the caller: chat, settings, config, skills, knowledge, admin, hooks, lib.
- Paths built from a variable (`${encodeURIComponent(...)}`) were read in their caller. Calls made through helpers whose
  path is not a literal are not in this list; a missing one is found when the Tauri app (14.9) runs against the host and
  is added here.

Decisions: **host** = `seshat-host` or a crate under it (the step is named); **SDK** = behind a trait, local
implementation first (ADR 0008); **Knowledge** = the Knowledge application, not the desktop app; **cloud** =
SeshatCloud, not rebuilt; **later** = a step of 14.10; **drop** = not rebuilt.

State in Rust is as of 2026-11-15 (`seshat-*` crates and `apps/seshat-code`).

## The chat turn (what the chat cannot work without)

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| Send a message and stream the turn | `POST /query/stream` (SSE), `POST /query` | `seshat-agent` streams; `seshat-code`'s controller maps it to updates | **host**: one event stream | 14.8 |
| Request fields: `prompt`, `session_id`, `permission_mode`, `corpus_id`, `file_ids`, `agent_slug`, `provider_setting_id`, `model_id`, `regenerate` | same body | prompt, session, model: yes; the rest: no | **host**: a `Turn` request; `corpus_id` is **Knowledge** and is not offered in the desktop app | 14.7, 14.8 |
| Events the frontend reads: `turn.started`, `turn.stage`, `turn.completed`, `turn.failed`, `response.chunk`, `tool.progress`, `tool.permission_required`, `prompt.request`, `plan.submitted`, `execution_mode.changed`, `context.usage`, `context.compacted`, `agent.spawn.end` (at least; plus `session_titled`, `done`, `error`) | SSE event names | text, reasoning, tool call and result, approval, turn end exist as updates | **host**: one typed event enum, the Go names kept as the wire names where the frontend needs them | 14.8 |
| Stop a turn | `POST /sessions/{id}/interrupt` | cancel exists | **host** | 14.7 |
| Answer an approval | `POST /permissions/{id}` | approvals exist (`Approval`) | **host**, through the `Human` interface | 14.4 |
| Answer a question of the model | `POST /prompts/{id}` (`prompt.request`: choice, text, confirm) | absent | **host**: `ask_user` on `Human` | 14.4 |
| Plan: read, approve, edit | `GET/PATCH /plans/{id}` | absent | **host** | 14.6 |
| Sub-agents: cancel | `POST /subagents/{id}/cancel` | `seshat-team` exists; no tools | **host** | 14.5 |
| Compact the conversation | `POST /sessions/{id}/compact` | compaction exists in `seshat-agent` | **host**: wired to the model's window | 14.7 |

## Sessions, files, tasks

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| List, create, rename, delete, search sessions | `GET/POST /sessions`, `PATCH/DELETE /sessions/{id}`, `GET /sessions/search` | `seshat-store` (sessions, titles, dates) | **host** | 14.7 |
| Session metadata used by Projects (a project's sessions, pinning) | `PATCH /sessions/{id}` | partial (title, created at) | **host**, with the project trait | 14.7 |
| Attach and read files | `POST /files`, `GET/DELETE /files/{id}`, `/files/{id}/content` | absent | **host** (a file store under the data directory) | 14.7 |
| Task list of a session | `GET /tasks`, `GET/POST/DELETE /tasks/{id}` | absent | **host** | 14.6 |
| Token activity card | `GET /account/token-activity` | absent (computed from transcripts in Go) | **host**, from the session store | 14.7 |

## Models and providers

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| Providers: list, add, edit, delete, default, check a key | `/settings/providers`, `/settings/providers/{id}`, `/check-key`, `/set-default` | `seshat-code` stores settings in the session database (ADR 0007) | **host** | 14.7 |
| Catalogue of providers and models | `/settings/providers/catalog`, `/models`, `/settings/providers/{id}/models[/sync]` | none (the model list comes from the provider) | **host** + `seshat-catalog` | 14.2, 14.7 |
| Sign in to a provider by device code (ChatGPT) | `/settings/providers/{id}/oauth/{start,poll}`, `DELETE .../oauth` | `seshat-rs login` (ChatGPT) | **host** | 14.7 |
| Title model, speech-to-text, capability links | `/settings/local-title`, `/settings/local-stt`, `/settings/capability-links`, `/capability-options`, `POST /transcribe` | absent | title: **host** (14.7); speech and links: **later** | 14.7, 14.10 |

## Settings, preferences, memory

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| Preferences and appearance | `GET/PUT /users/me/preferences`, `/users/me/settings` | settings database | **host** (one user, local) | 14.7 |
| Sandbox and storage settings | `/settings/sandbox`, `/settings/storage` | `seshat-sandbox` exists, no settings | **host** | 14.7 |
| Web search providers and domains | `/web/search/{providers,settings,domain-catalog,logs}`, `/providers/{id}/test` | `seshat-web` (providers in config) | **host**: settings in the database, keys by environment variable | 14.7 |
| Long-term memories | `GET/POST /memories`, `DELETE /memories/{id}` | `seshat-memory` | **host** | 14.7 |

## Skills, agents, MCP

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| Skills: list, read, enable, install from a repository, scan sources | `/skills`, `/skills/{id}`, `/skills/repos[/{id}]`, `/skills/sources[/scan]` | `seshat-skills` (discovery, activation) | list, read, enable: **host** (14.7); repositories and sources: **later** | 14.7, 14.10 |
| Custom agents (presets) | `GET/POST /agents`, `PUT/DELETE /agents/{id}` | none | **host** | 14.7 |
| MCP servers: configure, import JSON, reload, list tools | `/mcp/config[/{id}]`, `/mcp/config/import-json`, `/mcp/reload`, `/mcp/tools` | `seshat-mcp` | **host** | 14.7 |
| MCP catalogue of the organization | `/mcp/org-catalog[/{id}/approve]`, `/admin/mcp-server-configs` | none | **SDK / cloud**: not in the host | — |

## Code, artifacts, documents

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| Git state of a folder, pull request tracking | `/git/state`, `/pulls/track` | absent | **later** (git tool and panel) | 14.10 |
| Artifacts: preview and libraries | `/artifacts/preview`, `/artifacts/lib/` | absent (planned `present_artifact`) | **later** | 14.10 |
| Document reading settings (native, Indra) | `/settings/document-reader[/...]` | absent | **later** (documents: PDF, Office, OCR) | 14.10 |
| System status, health, network diagnostics | `/system/status`, `/health`, `/system/network-diagnostics`, `/metrics` | none | **host**: a status call; the rest **drop** | 14.8 |

## Identity and the platform

| Capability | Go route | Rust today | Decision | Step |
|---|---|---|---|---|
| Local session | `POST /auth/local-session` (with a proof from a secret file) | none | **drop** in the host: in process, the local `Identity` is always there | 14.7 |
| Log in, register, log out, who am I, device sign-in | `/auth/{login,register,logout,me,device/*}` | none | **SDK**: `Identity` trait; local stub meanwhile | 14.7 |
| Users, roles, memberships, teams, invitations, organizations | `/users`, `/admin/{memberships,roles,teams,invitations}`, `/organizations` | none | **SDK / cloud** | — |
| Workspaces | `/workspaces` | none | **SDK**: `Workspace` trait; folders locally | 14.7 |
| Pairing with a SeshatCloud, handshake | `/cloud/*`, `/desktop/handshake` | none | **cloud**: not in the host | — |
| Organization policies and catalogues | `/admin/{desktop-policies,desktop-policy-bindings,agent-presets,provider-settings,connector-oauth-apps,web-search-org-policy}`, `/hooks/org-catalog`, `/audit/logs` | none | **cloud / SDK**: not rebuilt | — |

## Not for the desktop app

| Capability | Go route | Decision |
|---|---|---|
| Knowledge: corpora, sources, documents, folder plans, search, re-embed, embedder and reranker settings, connector accounts and OAuth (Drive, SharePoint) | `/corpora`, `/knowledge/*`, `/settings/{embedder,reranker}`, `/connectors/*` | **Knowledge** (its own app, own backend). The chat's knowledge selector is hidden in the desktop app |
| The Store and the plugins page (connector catalogue) | `/connectors/catalog`, `/connectors/{id}/connection` | out of the first desktop app (connectors may return as MCP servers) |

## What this says about the host

- **The core is small:** about 50 of the 131 routes (counted from the tables above) carry the chat, sessions, files, tasks, providers, settings, memory, skills and
  MCP. Everything else is a platform concern (identity, organization), Knowledge, or a later tool.
- **The host speaks events, not routes.** The frontend needs one stream of typed events (a turn) and a handful of
  commands; the HTTP shape of the Go backend is reproduced only by `serve` (14.8), for the frontend's sake and for tests.
- **Nothing here needs the SDK to run:** `Identity`, `Workspace` and `Projects` have local implementations; the three
  groups marked SDK are the only seams.
- **The frontend must be trimmed, not just rewired:** the desktop app switches off `accounts`, `cloud`, `knowledge` and
  `store` (the frontend already has these flags, `lib/edition.ts`), which removes the admin pages, the sign-in screens,
  the Knowledge panel and the Store from the build.
- **Open points for the design (14.7):** who owns the project (the `Projects` trait or the folder), the shape of
  `permission_mode`, how attachments reach the agent (path on demand, per the chat reading plan), and the wire names of
  the events.
