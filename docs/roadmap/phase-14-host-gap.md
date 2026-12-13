# Phase 14 — What `seshat-host` is still missing, and where each piece belongs (2026-11-15)

Redone after 14.2-14.6, from what `seshat-backend` does (`internal/query`, `settings`, `config`, `files`, `skills`,
`mcp`, `memories`, `preferences`, `agents`, `sandboxproject`, `documentreading`, `websearch`, `pulls`, ...), not only
from its routes (the route table is `phase-14-inventory.md`). The routes are the surface; this file is about the
behaviour behind them, because that is what the host must redo.

## The placement rule

| Place | What goes there | Test |
|---|---|---|
| **Engine crate** (`seshat-*`) | A capability with no product state: a tool, a store, a prompt, a catalogue, a loop | Could the CLI, the host and another host use it unchanged? |
| **`seshat-host`** | The orchestration of one user's local product: sessions, turns, settings, wiring, events | Does it decide *which* engine pieces run, with *which* settings, for *which* session? |
| **Platform trait** (`Identity`, `Workspace`, `Projects`) | What SeshatOS will provide as SDKs; a local implementation lives in the host | Would an organization own or share it? |
| **Knowledge** | Corpora, indexing, retrieval, embedders, rerankers, connectors | Does it need an index? |
| **SeshatCloud** | Organizations, policies, pairing, audit, the MCP catalogue | Is it about many users? |
| **Dropped** | Written for HTTP, multi-user or Electron only | Does it exist only because there were two processes? |

## What exists in Rust today (the engine side)

Loop and streaming (`seshat-agent`), models and local models (`seshat-model`, `seshat-local`), tools (`seshat-tools`),
sessions and transcripts (`seshat-store`), sub-agents (`seshat-team`), memory (`seshat-memory`), MCP (`seshat-mcp`),
skills (`seshat-skills`), sandbox (`seshat-sandbox`), egress (`seshat-egress`), web (`seshat-web`), catalogue of
providers and models (`seshat-catalog`), the system prompt (`seshat-prompt`), human questions and approvals
(`seshat-human`), tasks, plan mode and `tool_search` (`seshat-tools`).

## Behaviour of the Go backend, one line each

Priority: **P0** the host cannot run a chat without it; **P1** the chat is poorer without it; **P2** later.

### Turn orchestration (`query`)

| Go behaviour | Rust today | Missing | Place | P |
|---|---|---|---|---|
| One turn: resolve provider and model, build the context, run, stream events, persist | `Agent::stream_under`, the CLI loop | The `Turn` request, the run, the persistence in one place | host | P0 |
| Context building (`BuildContextInput`): precedence of system prompt, agent preset, memories, rich UI, attachments, natural writing, RAG | `seshat-prompt` has the fragments | The assembler that chooses and orders them from settings | host (fragments stay in `seshat-prompt`) | P0 |
| Execution policy from `permission_mode` and origin | `Policy`, `Authority` | The mapping from a mode name to a policy chain (open point 14.7) | host | P0 |
| Session ownership per user | n/a (one user) | Nothing: the local user owns everything | drop (keep the check behind `Identity`) | — |
| Permission broker and prompt broker, scoped by session | `Human`, `HumanApprover` | The implementation that parks a request, emits an event, waits for the answer | host (`Human` implementation) | P0 |
| Interrupt a turn; cancel a sub-agent | `CancellationToken` | Registry of running turns and sub-agents per session | host | P0 |
| Compaction, automatic and on demand | compaction in `seshat-agent` | Wiring to the model's window from the catalogue; result event | host | P0 |
| Titles: initial from the prompt, then by a model; untitled detection | none | Title fallback and the title model call | host | P1 |
| Regenerate the last answer | none | Truncate the transcript and rerun | host | P1 |
| Provider resolution and client cache (per setting, per model) | `seshat-model` clients | Build a client from a stored provider; cache by key | host | P0 |
| Host tools registered per turn (tool set depends on settings, mode, agent preset) | registries exist | The per-turn tool set builder, with deferral and the allowlist of an agent preset | host | P0 |
| Natural writing (anti-AI-tics) | none | The prompt fragment and its setting | `seshat-prompt` + host setting | P1 |
| Rich UI (generative UI): spec, validation, families | none | The catalogue spec and block validation; the setting; the prompt part | spec and prompt in `seshat-prompt`; validation in a small engine module; setting in host | P1 |
| Orphan session sweep (created, never used) and orphan workspace sweep | none | Both sweeps at start | host | P1 |
| RAG context (`buildRAGContext`, corpus scope) | none | Nothing in the host: a `Knowledge` tool, later | Knowledge | — |
| Attachment context | none | Path on demand: the agent reads the file (chat reading plan) | host (file store) + tool | P0 |
| User memories block | `seshat-memory` | The block builder and the on/off setting | host | P1 |

### Sessions, files, tasks

| Go behaviour | Rust today | Missing | Place | P |
|---|---|---|---|---|
| Create, list, get, rename, delete, search by title and by content | `seshat-store` | Search by content, metadata (pinned, project, source), the session record | `seshat-store` for the data, host for the commands | P0 |
| Per-session workspace folder, created before the first turn | none | Create, resolve and clean | host (`Workspace` trait, folder locally) | P0 |
| Files: attach, content, delete, per-session | none | A file store under the data directory | host | P0 |
| Task list of a session | tools exist, no persistence by session | Store the list in the session and expose it | host | P1 |
| Plans: submit, read, approve, edit | `PlanMode` | Persist the plan; events `plan.submitted` | host | P1 |
| Token activity (counted from transcripts) | none | Count; fix the Go defects (zero timestamps, last-call usage) | host | P2 |

### Providers, models, settings

| Go behaviour | Rust today | Missing | Place | P |
|---|---|---|---|---|
| Providers: CRUD, default, key check, secrets | settings DB in `seshat-code` | A settings store in the host; keys in the OS keychain or the file, never in transcripts | host | P0 |
| Catalogue, model list, sync | `seshat-catalog` | Merge the catalogue with a provider's live list | host | P0 |
| Device-code login (ChatGPT) | `seshat-rs login` | Move the flow from the CLI to the host | host | P1 |
| Preferences, appearance, sandbox and storage settings | none | One typed settings document with a version | host | P0 |
| Web search providers, domains, logs | `seshat-web` | Settings and the log | host | P1 |
| Local STT / TTS, title model | `seshat-local` | Wiring; speech tools | host + later | P2 |

### Skills, agents, MCP, hooks

| Go behaviour | Rust today | Missing | Place | P |
|---|---|---|---|---|
| Skills: list, read, enable | `seshat-skills` | The enable state per user and per project | host | P1 |
| Skills: repositories, sources, install, scan | none | Install and scan | later crate (`seshat-skills` extension) | P2 |
| Custom agents (presets: prompt, tools, model) | none | The preset record and its use in the turn | host | P1 |
| MCP servers: config, import JSON, reload, tools | `seshat-mcp` | The stored config and the reload command | host | P1 |
| Hooks (user-defined) | hooks in `seshat-agent` | The stored user hooks and their editor | host | P2 |

### Code-side capabilities

| Go behaviour | Rust today | Missing | Place | P |
|---|---|---|---|---|
| Project sandbox (`sandboxproject`) | `seshat-sandbox` | Per-project policy and the choice of backend | host | P1 |
| Git state, pull request tracking | none | `git` tools and state | new engine crate `seshat-git` | P2 |
| Artifacts: preview, libraries | none | `present_artifact`, preview | engine tool + host | P2 |
| Document reading (PDF, Office, OCR, Docling, native) | none | The readers | new engine crate `seshat-docs`; the host only configures | P2 |
| Built-in browser, repo map, LSP, notebooks, images, voice | none | Each a tool | engine tools | P2 |

### Identity, platform, cloud

| Go behaviour | Place |
|---|---|
| Login, register, roles, teams, organizations, invitations, device sign-in | SDK trait `Identity`; local stub in the host |
| Workspaces, projects | SDK traits `Workspace`, `Projects`; folders locally |
| Cloud pairing, handshake, organization policies, MCP catalogue, audit | SeshatCloud, not in the host |
| Knowledge, connectors, embedders, rerankers | Knowledge app |
| Metrics, network diagnostics, health | drop; the host exposes one status call |

## What the host is, in modules

```
seshat-host
  session     create/list/get/rename/delete/search, metadata, sweeps          (over seshat-store)
  turn        Turn request -> context assembly -> run -> events -> persist
  context     assembler: prompt fragments + memories + attachments + settings (fragments in seshat-prompt)
  policy      permission_mode -> Policy chain
  human       Human implementation: parked requests, answers by id
  running     registry of running turns and sub-agents (interrupt, cancel)
  providers   stored providers, secrets, client build and cache, live model list
  settings    one versioned document; preferences, sandbox, web search
  files       file store, attachments by path
  workspace   per-session folder (Workspace trait, local implementation)
  agents      presets;  mcp: stored config;  skills: enable state
  titles      fallback and model title
  events      the typed event stream (14.8), nothing HTTP
  platform    traits Identity / Workspace / Projects + local implementations
```

## What is not missing, though it looks so

- **Sub-agents, tasks, plan, `tool_search`, ask-user:** done in 14.5-14.6; only their persistence and events are host work.
- **The Go "runtime client cache" and its HTTP adapters:** replaced by the provider module; no adapter layer is needed.
- **Session ownership and the admin override tests:** one local user.

## Consequences for the plan

1. **14.7 is too big for one step.** Split it: 14.7a sessions + files + workspace + settings store; 14.7b providers
   (secrets, client build, live models); 14.7c turn (context assembly, policy, `Human` implementation, running registry,
   compaction, titles); 14.7d agents, MCP, skills state, memory block. The order puts what a chat needs first.
2. **Move natural writing and the rich UI spec into `seshat-prompt` now** (two prompt fragments and the catalogue
   spec): they are engine content, and 14.7c assembles them.
3. **No new crate is needed for P0 and P1.** New crates (`seshat-git`, `seshat-docs`, an artifact tool) are P2 and
   belong to 14.10.
4. **The three open design points of 14.7 are P0 blockers** and must be decided in the phase file first: who owns a
   project (`Projects` trait or the folder), the shape of `permission_mode`, the event names.
5. **Fix, don't copy:** token activity timestamps and last-call usage defects of the Go version are not ported as they
   are.

Not measured: sizes of the Rust modules to write. The Go counts (`query` 4 119 lines, `settings` 1 658, `config` 1 689,
`files` 553, `agents` 403, `memories` 272, `preferences` 411) say the P0 core is a few thousand lines, not tens of
thousands, because the loop, tools and stores already exist.
