# Architecture

A Cargo workspace of a few crates with one-way dependencies. A crate exists when it has its own contract and its own
dependency boundary; we do not create a crate per small feature. Names below are the plan; a crate is created only
when its roadmap step starts.

## Crates

### Names since 2026-12-03

The crates were grouped in families and renamed: the folder is `crates/<family>-<name>`, the package `seshat-<family>-<name>`
(`seshat-` stays on the package so that no name is taken on crates.io). The table below and the older documents use the old
names; read them with this list.

| Old name | New folder | Family |
|---|---|---|
| `seshat-core`, `seshat-human`, `seshat-egress` | `core-types`, `core-human`, `core-egress` | core: what every crate shares |
| `seshat-model`, `seshat-catalog`, `seshat-local`, `seshat-embed`, `seshat-download` | `model-api`, `model-catalog`, `model-local`, `model-embed`, `model-download` | model: models and what feeds them |
| `seshat-agent`, `seshat-tools`, `seshat-prompt`, `seshat-skills`, `seshat-mcp`, `seshat-sandbox`, `seshat-memory`, `seshat-store`, `seshat-graph`, `seshat-team` | `agent-loop`, `agent-tools`, `agent-prompt`, `agent-skills`, `agent-mcp`, `agent-sandbox`, `agent-memory`, `agent-store`, `agent-graph`, `agent-team` | agent: the engine |
| `seshat-web` | `web-fetch`, `web-search`, `web-browser` | web: fetch and crawl, search, the headless browser (phase 30) |
| (split out of `seshat-tools`, phase 30.4) | `tools-documents`, `tools-code`, `tools-work`, `tools-process`, `tools-files`, `tools-calc` | tools: one crate per kind of tool, on the core of `agent-tools` |
| (new, phase 31) | `env-api`, `env-confined`, `env-manager`, `env-docker` | env: the places a session's commands run in; `env-api` holds the types, the traits and a mock place (no I/O), `env-confined` the host's place and the confined one, `env-manager` the place of each session and the files a team shares, `env-docker` the container place (opt in, on `bollard`) |
| `seshat-host`, `seshat-serve`, `seshat-cli` | unchanged | host and its command line; the apps keep their names |

| Crate | Holds | Depends on |
|---|---|---|
| `seshat-core` | Messages, content blocks, tool specs, usage, stop reasons, stream events, ids, errors. Plain data and traits, no I/O. | serde |
| `seshat-model` | The `Model` trait (streamed responses), request/response mapping, the scripted test model, and providers behind features (`openai`, `anthropic`). | core, egress (providers) |
| `seshat-tools` | The `Tool` trait, typed arguments and JSON schema, the registry, the tool context (working directory, cancellation), process helpers, built-in tools behind features (`fs`, `shell`, `search`), the task list (`tasks`: `task_create`, `task_update`, `task_get`, `task_list`, `task_stop`) `ask_user_question` (`human`), deferred tools with `tool_search` (`Deferred`, BM25) and plan mode (`plan`: `enter_plan_mode`, `submit_plan`, `exit_plan_mode`, and the `Switch` the policy reads). | core |
| `seshat-agent` | The agent loop, its builder, streaming, cancellation, limits, permissions and approval, hooks, sessions and the store trait, context compaction. | core, model, tools |
| `seshat-store` | Persistent store implementations: SQLite (behind a feature), used for sessions and graph checkpoints. The in-memory session store sits next to the trait in `seshat-agent`. | core, agent (store traits) |
| `seshat-graph` | State graphs: nodes, edges, conditional edges, compile, invoke and stream, checkpoints, interrupts and resume. | core, agent |
| `seshat-team` | Multi-agent patterns built on agent and graph: supervisor, handoff, pipeline, parallel; an agent as a tool; authority limits; the sub-agent tools (`agent`, `spawn_agent`, `wait_agent`, `list_agents`, `close_agent`, `send_agent_message`) with typed children under the parent's authority. | agent, graph |
| `seshat-mcp` | MCP client (stdio, streamable HTTP): servers' tools exposed as `Tool`s. | core, tools, egress (HTTP) |
| `seshat-egress` | The one HTTP client: every outbound request, redirects included, checked against an injected destination policy. `clippy.toml` bans building another. | core |
| `seshat-skills` | Skills (`SKILL.md` folders): discovery, activation, instructions and allowed tools. | core, tools, agent |
| `seshat-sandbox` | Confined execution of commands, per OS, reporting the level actually applied. | core, tools |
| `seshat-web` | Web tools: `web_fetch` (a page as Markdown, off local addresses) and `web_search` (providers tried in order), through `seshat-egress`. | core, tools, egress |
| `seshat-download` | Resumable, checksummed downloads of big files (model weights) through `seshat-egress`, with progress and cancel. Knows nothing of where the files come from. | core, egress |
| `seshat-local` | Local model engines (Ollama, llama.cpp, vLLM, each a feature): find them, list, describe, pull and delete their models in one shape; Hugging Face as a source of GGUF models (feature `huggingface`); the one-click llama.cpp install (feature `install`). | core, model, egress, download |
| `seshat-code` | The GPUI app for coding with the agent (ADR 0004), **paused** (ADR 0008): the session controller (commands in, updates out) between a window and the engine, and the window. Kept as a lab and a lighter client. | core, agent |
| `seshat-catalog` | The models catalogue: the models.dev snapshot (embedded, 230 providers), reviewed endpoint overrides, trusted merge of a fetched catalogue (feature `refresh`), a cache, defaults by family, the window of each model. | core, egress (refresh) |
| `seshat-human` | The person at the other end of a run: the `Human` trait (the model's questions and the approvals of calls), a channel, a script and an unattended stand-in. | core |
| `seshat-host` | The local host of one user (ADR 0008): sessions with the product's fields, settings, attached files, session folders, providers with their keys (`Secrets`), the live model list merged with the catalogue, the turn (`start_turn`: model, folder, the standard tools plus tasks, plan mode, sub-agents and deferred tools, prompt, policy, the person at the other end, one turn per session), agent presets, MCP servers and web search providers (their secrets apart), skills, opt-in memory, the sandbox settings and local hooks, the GitHub account and what is read with it, and the `Identity`/`Workspace`/`Projects` traits with local implementations. | core, agent, store, model, catalog, egress, local, human, prompt, tools, team, web, mcp, skills, memory, sandbox |
| `seshat-serve` | The HTTP face of the host (step 14.8): the routes and the event stream the `SeshatOS` frontend speaks, behind a bearer token; `seshat-rs serve` runs it. | host |
| `seshat-prompt` | The system prompt: texts kept as files, lines gated by the tools in the list, a stable prefix and a dynamic suffix, the stage overlays, a bounded git block. | none (thiserror) |
| `seshat-memory` | Long-term memory, off unless a host calls it: entities per user, recall into instructions, extraction by a model. | core, model |
| `seshat-cli` | The first host ([ADR 0002](decisions/0002-first-host-is-a-cli.md)): a line-based command-line agent, binary `seshat-rs`; its `run` and `chat` are turns of `seshat-host` (14.7f). | host, and the crates it uses |
| `seshat` *(not created)* | The facade users would depend on: re-exports of the crates above behind features, plus a prelude. Not created yet: no second consumer needs it (11.5). | all, by feature |

Observability is not a crate of its own: prices live in `seshat-core`, the spans in `seshat-agent`. Later, each after
its own ADR: a host server for SeshatOS and bindings (ADR 0002 chose the CLI first).

## Inside `seshat-host`

Its modules are in folders by family since phase 30.5 (2026-12-05); `lib.rs` re-exports the public names.

| Folder | Holds |
|---|---|
| `turn/` | the turn and what lives with it: the standard tools, the session's state, goals, titles, hooks, agent presets |
| `store/` | sessions, settings, attached files, secrets, the platform traits, the jobs |
| `permissions/` | what the agent may reach and what it asks the person |
| `sandbox/` | the sandbox's settings and the preparation of folders |
| `models/` | providers, the catalogue, downloads and the local engines |
| `extensions/` | MCP, connectors, skills, the Playwright server |
| `web/` | search, the browser, the libraries of previewed pages |
| `project/` | the board, changes, checks, reviews, pull requests, workflows, language servers |
| `teams/` | teams, roles and their sessions, the mailbox, wake-ups, meetings, shared files |
| `memory/` | memory and the search of past conversations |
| `github/`, `automation/` | the GitHub account and what is read with it; the scheduled jobs |

A new module goes in its family's folder, not at the root.

## Dependency direction

```text
            seshat (facade)
                  |
     team ---- graph ---- skills    mcp    sandbox
        \       |        /           |        |
          ---- agent ----            |        |
              /     \                |        |
          model     tools -----------+--------+
              \     /
               core
```

Rules:

1. `core` depends on nothing of ours and does no I/O.
2. A lower crate never depends on a higher one. Cycles are broken with a trait in the lower crate (for example, a tool
   that starts a sub-agent receives an injected `AgentRunner`, it does not depend on `seshat-agent`).
3. Provider wire formats stay inside their provider module. The agent loop never checks which provider it talks to.
4. Permissions decide; execution backends execute. They stay separate types so a sandbox cannot be skipped by a policy
   shortcut, and a policy cannot be skipped by a backend.
5. Storage, clock, credentials, approval prompts and event delivery are injected through traits.
6. Optional pieces are features. `seshat-core`, `seshat-model` with the scripted model, `seshat-tools` without built-ins
   and `seshat-agent` compile with no network or OS-specific dependency.

## Runtime model

- `tokio` multi-thread runtime, owned by the application, not created by the library.
- Everything that produces output streams it as typed events (`futures::Stream`). Non-streaming calls are a thin
  wrapper that collects the stream.
- Cancellation flows down through `CancellationToken`; a cancelled tool call is reported as cancelled, with an unknown
  outcome when it may have run, never retried by itself.
- Errors are typed per crate and convertible into the facade's error.

## Layout

```text
Cargo.toml            workspace, shared dependencies and lints
crates/<name>/        one directory per library crate
apps/<name>/          the apps built on it: seshat-tui (the terminal client, ADR 0017), seshat-studio (Electron, the desktop
                      app: the host beside the window, ADR 0018)
                      and seshat-rag (the Knowledge app, not started)
examples/             runnable examples, one per level (opt-in live)
docs/                 vision, architecture, roadmap, references, provenance, decisions
```
