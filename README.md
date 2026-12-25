<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/lockup-on-dark.svg">
    <img src="docs/brand/lockup-on-light.svg" alt="Seshat Runtime" width="420">
  </picture>
</p>

<h3 align="center">Ask your data a question. Get the query, the chart and the dashboard.</h3>

<p align="center">
  A desktop app for AI agents, with data analysis built in, on a Rust library you can use on its own.<br>
  Your files are queried on your computer, and you choose the model: hosted, or local.
</p>

<p align="center">
  <a href="docs/media/tour.mp4"><img src="docs/media/tour.gif" alt="A question typed in Seshat Analytics, its SQL and chart, then a dashboard being rearranged and presented" width="100%"></a>
  <br><sub><a href="docs/media/tour.mp4">Watch in full quality (mp4)</a> · the app in French, on synthetic data</sub>
</p>

## Seshat Analytics

Point it at a folder of CSV, Excel or Parquet files and ask in plain words.

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/media/analytics-home.png" alt="The Analytics home page"><br><b>Start from a question.</b> Pick a project folder, send files, or let it describe the data first.</td>
    <td width="50%" valign="top"><img src="docs/media/analytics-query.png" alt="A query and its result table in a conversation"><br><b>See how each number was made.</b> Every result comes with its SQL, computed on your computer by DuckDB.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/media/dashboard.png" alt="A dashboard with key figures, a line chart and bar charts"><br><b>Build dashboards like slides.</b> Pages, free placement with alignment guides, a Format pane.</td>
    <td width="50%" valign="top"><img src="docs/media/dashboard-page-2.png" alt="The second page of the dashboard"><br><b>Let the agent compose, then adjust.</b> It works with the same tiles and the same page limits as you.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/media/presentation.png" alt="The dashboard in presentation mode"><br><b>Present it.</b> Full screen, straight from the dashboard.</td>
    <td width="50%" valign="top"><br><b>Write it up.</b> Ask for a Word or PowerPoint report built from the results.</td>
  </tr>
</table>

**What leaves your machine.** The files are read and queried locally. The model sees what it needs to answer, and that
can include rows of a result: with a hosted model, they are sent to that provider. For data that must not leave the
machine, use a local model. Seshat Analytics is a preview and makes no claim of compliance or anonymisation.

## One agent for everything else

The same window has a general agent that works inside your projects. Ask for a slide deck and it asks you about the
direction before it builds; ask for a chart and it draws one in the conversation that you can move.

<p align="center">
  <a href="docs/media/chat.mp4"><img src="docs/media/chat.gif" alt="Slides made by the agent scrolling in the project files, then a chart in the chat whose threshold is moved with a slider" width="100%"></a>
  <br><sub><a href="docs/media/chat.mp4">Watch the whole session (mp4)</a> · the request, the design choices, 12 slides, an interactive chart</sub>
</p>

The deck is made with [PPT Master](https://github.com/hugohe3/ppt-master) by Hugo He (MIT licence), a skill that Studio
installs from its own repository on first start.

## Seshat Studio

The desktop app around it, over a local host written in Rust:

- **Agents on your files**, with your approval for what changes them.
- **Your model**: a hosted provider with your own key, a ChatGPT account, or a local engine (Ollama, llama.cpp).
- **A real browser inside the window**, where you watch the agent work.
- **Skills, plugins and MCP servers**, and teams of agents and workflows (still moving).

```sh
make studio-install   # the Node dependencies and Electron
make studio-dev       # builds the host and opens the window
```

You need Rust, Node.js, GNU Make and Git. Analytics also needs [uv](https://docs.astral.sh/uv/) when run from the
sources, and an internet connection at its first start to prepare its Python environment.

> **Preview.** Built and tried on Windows. The Linux and macOS builds are less exercised, there is no published installer
> yet, and nothing is on crates.io. See the [roadmap](docs/roadmap/README.md) for what is done and what is next.

# The library: Seshat Runtime (Rust)

A Rust library to build AI agents: a single agent, a team of agents, or a graph of steps, with models, tools,
permissions, sessions and streaming. Small core, optional capabilities behind Cargo features, built one level at a time.
The app runs on it, through **`seshat-host`**, the local backend
([ADR 0008](docs/decisions/0008-host-and-rich-apps-on-tauri.md)).

The library (phases 0 to 11, 13 and 15 of the [roadmap](docs/roadmap/README.md)) has run real agents against
OpenAI-compatible providers, a ChatGPT account and local engines; the Anthropic, Gemini and vLLM adapters are tested
against fakes only. The Go runtime ([seshat-runtime](https://github.com/KPO-Tech/seshat-runtime)) remains the runtime
SeshatOS ships until the host covers what the apps need.

## Use the library

The crates are not on crates.io yet: depend on them by Git. You need Rust 1.97 or later (edition 2024). Take only the
crates you use; `Cargo.lock` keeps the commit you built, and `rev = "<commit>"` pins it in the manifest too.

```toml
[dependencies]
# The agent loop, the model trait and the message types: enough for a first agent.
seshat-agent-loop = { git = "https://github.com/KPO-Tech/seshat-runtime-rs" }
seshat-model-api = { git = "https://github.com/KPO-Tech/seshat-runtime-rs", features = ["openai"] }
seshat-core-types = { git = "https://github.com/KPO-Tech/seshat-runtime-rs" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }

# For your own tools.
seshat-agent-tools = { git = "https://github.com/KPO-Tech/seshat-runtime-rs" }
futures-util = "0.3"
schemars = "1"
serde = { version = "1", features = ["derive"] }

# For teams.
seshat-agent-team = { git = "https://github.com/KPO-Tech/seshat-runtime-rs" }
seshat-agent-graph = { git = "https://github.com/KPO-Tech/seshat-runtime-rs" }
```

`seshat-model-api` has one feature per provider API: `openai` (any OpenAI-compatible host: OpenAI, OpenRouter, Ollama,
llama.cpp, vLLM...), `anthropic`, `gemini` and `codex` (a ChatGPT account). The examples below use a local
[Ollama](https://ollama.com) (`ollama pull qwen3:8b`), so they need no key.

### A first agent

```rust
use std::sync::Arc;

use seshat_agent_loop::Agent;
use seshat_core_types::Message;
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
use seshat_model_api::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A local Ollama needs no key. For a hosted provider, change the URL and add `.with_api_key(key)`.
    let config = OpenAiConfig::new("http://localhost:11434/v1", "qwen3:8b");
    let agent = Agent::builder()
        .shared_model(Arc::new(OpenAiModel::new(config)?))
        .instructions("Answer in one sentence.")
        .build()?;

    let outcome = agent
        .run(vec![Message::user("What is Rust?")], CancellationToken::new())
        .await?;
    println!("{}", outcome.final_text());
    Ok(())
}
```

### An agent with your own tool

The events of a run are streamed: the text as it is written, each tool call, then how it ended.

```rust
use std::io::Write as _;
use std::sync::Arc;

use futures_util::StreamExt;
use schemars::JsonSchema;
use serde::Deserialize;
use seshat_agent_loop::{Agent, AgentEvent};
use seshat_agent_tools::{ToolContext, ToolOutput, ToolRegistry, TypedTool};
use seshat_core_types::{Event, Message};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};
use seshat_model_api::CancellationToken;

/// The arguments the model writes; their JSON schema is generated from this type.
#[derive(Deserialize, JsonSchema)]
struct StockArgs {
    /// The reference of the product.
    reference: String,
}

struct Stock;

impl TypedTool for Stock {
    type Args = StockArgs;

    fn name(&self) -> &str {
        "stock"
    }

    fn description(&self) -> &str {
        "Returns how many units of a product are in stock."
    }

    // A tool that changes nothing runs without asking; the others go through the permission policy.
    fn read_only(&self) -> bool {
        true
    }

    async fn run(&self, args: StockArgs, _ctx: &ToolContext) -> ToolOutput {
        ToolOutput::text(format!("{}: 12 units", args.reference))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut tools = ToolRegistry::new();
    tools.register_typed(Stock)?;

    let config = OpenAiConfig::new("http://localhost:11434/v1", "qwen3:8b");
    let agent = Agent::builder()
        .shared_model(Arc::new(OpenAiModel::new(config)?))
        .tools(tools)
        .build()?;

    let mut events = agent.stream(
        vec![Message::user("How many A-42 do we have?")],
        CancellationToken::new(),
    );
    while let Some(event) = events.next().await {
        match event? {
            AgentEvent::Step(Event::TextDelta { text }) => {
                print!("{text}");
                std::io::stdout().flush()?;
            }
            AgentEvent::Step(Event::ToolCallReady { name, input, .. }) => println!("-> {name} {input}"),
            AgentEvent::Done(outcome) => println!("\n[{:?}]", outcome.stop),
            _ => {}
        }
    }
    Ok(())
}
```

### A team

A lead delegates to members and answers; the team is a graph of steps you can run, stream and resume.

```rust
use std::sync::Arc;

use seshat_agent_graph::CancellationToken;
use seshat_agent_loop::Agent;
use seshat_agent_team::{Member, TeamState, supervisor};
use seshat_model_api::openai::{OpenAiConfig, OpenAiModel};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = OpenAiConfig::new("http://localhost:11434/v1", "qwen3:8b");
    let model = Arc::new(OpenAiModel::new(config)?);

    let member = |name: &str, role: &str| -> Result<Member, seshat_core_types::Error> {
        let agent = Agent::builder().shared_model(model.clone()).instructions(role).build()?;
        Ok(Member::new(name, role, agent))
    };

    // A lead that hands the work to its team, then answers.
    let team = supervisor(
        member("lead", "You lead the team. Ask a member for help, then answer.")?,
        [
            member("researcher", "You find the facts.")?,
            member("writer", "You write short, clear text.")?,
        ],
    )?;

    let outcome = team
        .compile()?
        .invoke(TeamState::new("Write two lines about Rust."), CancellationToken::new())
        .await?;
    println!("path: {}", outcome.path.join(" -> "));
    println!("{}", outcome.state.answer().unwrap_or_default());
    Ok(())
}
```

More, runnable from a clone: [`agent.rs`](crates/agent-loop/examples/agent.rs) (a small coding helper with the file
tools and approvals), the [team patterns](crates/agent-team/examples) and a
[review graph](crates/agent-graph/examples/review.rs).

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
| [`seshat-tui`](apps/seshat-tui/README.md) | The terminal client, on the host: the conversation streamed, in a terminal (phase 19, under way). |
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
