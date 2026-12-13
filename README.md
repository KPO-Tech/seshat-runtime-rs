<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lockup-on-dark.svg">
    <img src="docs/brand/lockup-on-light.svg" alt="Seshat Runtime" width="420">
  </picture>
</p>

# Seshat Runtime (Rust)

A Rust library to build AI agents: a single agent, a team of agents, or a graph of steps, with models, tools,
permissions, sessions and streaming. Small core, optional capabilities behind Cargo features, built one level at a time.

On top of the library sits **`seshat-host`**, the local backend of one user's apps, and **Seshat Studio**, the desktop
app (the SeshatOS frontend in an Electron window) that runs the host in its own process
([ADR 0008](docs/decisions/0008-host-and-rich-apps-on-tauri.md)).

> **Status (2026-12-13):** the library (phases 0 to 11, 13 and 15 of the [roadmap](docs/roadmap/README.md)) is built.
> It has run real agents against OpenAI-compatible providers, a ChatGPT account and local engines (Ollama, llama.cpp);
> the Anthropic, Gemini and vLLM adapters are tested against fakes only. The host and Seshat Studio are in use and still
> in progress, as are teams of agents and isolated environments. There is no packaged release, and nothing is published
> to crates.io yet. The Go runtime ([seshat-runtime](https://github.com/KPO-Tech/seshat-runtime)) remains the runtime
> SeshatOS ships until the host covers what the apps need.

## What is in it

### The library (`crates/`)

| Level | Crates | What they do |
|---|---|---|
| Core | `seshat-core-types` | Messages, content blocks, tool specs, events, usage, errors. Plain data, no I/O. |
| Models | `seshat-model-api`, `seshat-model-catalog` | One streaming `Model` trait; providers behind features (`openai`, `anthropic`, `gemini`, `codex`) and a scripted model for tests; the models catalogue (models.dev snapshot, defaults by family, context windows). |
| Tools | `seshat-agent-tools`, `seshat-web-fetch`, `seshat-web-search`, `seshat-web-browser` | The `Tool` trait with typed arguments, the registry, file, shell, search and PDF tools, tasks, plan mode, deferred tools with `tool_search`; `web_fetch` and `web_search`. |
| Agent | `seshat-agent-loop`, `seshat-core-human`, `seshat-agent-prompt` | The loop with streaming, cancellation and limits, permissions, approvals and hooks, sessions and context compaction; the person at the other end; the system prompt. |
| State | `seshat-agent-store` | SQLite sessions and graph checkpoints. |
| Graphs and teams | `seshat-agent-graph`, `seshat-agent-team` | State graphs with checkpoints and interrupts; supervisor, handoff, pipeline and parallel patterns; sub-agent tools. |
| Capabilities | `seshat-agent-mcp`, `seshat-agent-skills`, `seshat-agent-sandbox`, `seshat-core-egress`, `seshat-agent-memory` | MCP client (stdio, streamable HTTP), `SKILL.md` skills, confined commands, one HTTP client behind a destination policy, opt-in long-term memory. |
| Local models | `seshat-model-local`, `seshat-model-download` | Ollama, llama.cpp and vLLM engines, Hugging Face search of GGUF models with a fit to the machine, resumable checksummed downloads, the one-click llama.cpp install. |
| Hosts | `seshat-host`, `seshat-serve`, `seshat-cli` | The local backend of the apps (sessions, providers and keys, settings, files, the turn, presets, MCP, skills); its HTTP face for the SeshatOS frontend; `seshat-rs`, the command line. |

The crates and their dependency direction are in [docs/architecture.md](docs/architecture.md).

### The apps (`apps/`)

| App | State |
|---|---|
| `seshat-tui` | The terminal client, on the host: the conversation streamed, in a terminal (phase 19, under way). |
| [`seshat-studio`](apps/seshat-studio/README.md) | The desktop app: the SeshatOS React page in an Electron window, over the host run beside it; the agent's browser is inside the window. In progress. |
| [`seshat-rag`](apps/seshat-rag/README.md) | The Knowledge app (import, extraction, index, search, RAG). Not started. |

## Getting started

Requirements: Rust (the toolchain is pinned by `rust-toolchain.toml` and installed by `rustup`), GNU Make, Git, and
Node.js with npm for Seshat Studio. On Windows the Makefile works from PowerShell, cmd or Git Bash.

```sh
make setup        # check the tools, fetch the Rust dependencies, install Studio's Node dependencies
make check        # format, clippy, tests and docs of the whole workspace
make help         # every target
```

### The command line

```sh
make run ARGS="--provider scripted hello"   # a smoke test with no network
make run ARGS="chat"                         # a conversation, kept between runs
make run ARGS="tui"                          # the terminal client, in the terminal
make run ARGS="login"                        # sign in with a ChatGPT account, then --provider chatgpt
make run ARGS="serve"                        # the host over HTTP, for the SeshatOS frontend
```

The API key of a hosted provider is read from `SESHAT_API_KEY`; `--provider ollama` needs none. `seshat-rs --help`
lists the options.

### Seshat Studio

```sh
make dev-web      # the host (seshat-rs serve) and the page in a browser, http://localhost:5188
make studio-dev   # the real window (Electron) with hot reload (STUDIO_FRESH=1 starts as a brand new install)
```

### Validation

`make check` (or `cargo xtask check`) runs what the CI runs on Linux, Windows and macOS: `cargo fmt --check`, clippy
with `-D warnings` on all targets and features, the tests, and the docs with `-D warnings`. Tests run offline; the few
that call a real provider return at once unless `SESHAT_LIVE_TESTS=1`.

## Documentation

- [Vision](docs/vision.md): what this library is for, and what it is not.
- [Architecture](docs/architecture.md): crates and their dependency direction.
- [Roadmap](docs/roadmap/README.md): the plan, step by step, with exit criteria and a journal per phase.
- [Decisions](docs/decisions/): lasting choices (ADRs).
- [References](docs/references.md): what to learn from the Go runtime, Wayland Core and LangGraph.
- [Provenance](docs/provenance.md): every piece of code copied from elsewhere.

## Contributing

Read [AGENTS.md](AGENTS.md) first: every change is a step of the roadmap, one crate and one concern at a time, with
its tests. Work goes on topic branches (`step/<n>-<slug>`, `fix/...`, `docs/...`) merged into `dev`; `main` receives
`dev` when it is stable.

## License

Licensed under the Apache License, Version 2.0 ([LICENSE](LICENSE), [NOTICE](NOTICE)): the libraries, the host, the sandbox
sidecar and the apps. The name and the logos are not part of it ([TRADEMARKS.md](TRADEMARKS.md)). Dependencies and what was
checked: [docs/licensing.md](docs/licensing.md); the decision: [ADR 0016](docs/decisions/0016-licensing-and-the-public-private-split.md).
