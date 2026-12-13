# Vision

## In one sentence

A Rust library to build AI agents, from one agent with a few tools to a team of agents or a graph of steps, that is
small, fast, safe by default and pleasant to use.

## Why

The Go runtime works and ships inside SeshatOS. It grew with the product, so its engine, its tools and its product
features are tightly bound together, and it is hard to use as a library on its own. This project starts again with:

- **A library first.** Clean packages that someone can add to their own Rust program to build an agent, the way people
  use LangGraph in Python. A product (SeshatOS, a CLI, a server) is a consumer, not part of the core.
- **Composable levels.** Each level is usable on its own and built on the one below: a model call, an agent loop,
  a graph, a team.
- **Small and fast.** Low memory, quick start, streaming everywhere, no work that the caller did not ask for.
- **Safe by default.** Tool calls go through permissions; a denied action stays denied on every path (child agents,
  graphs, background work); execution confinement is reported honestly.
- **Learned, not copied.** It uses what the Go runtime learned and what Wayland Core does well, but it is not a port
  of either. Exact parity with the Go runtime is not a goal.

## What a user should be able to write (target API, not final)

```rust
// One agent.
let agent = Agent::builder()
    .model(openai_compatible("https://api.example.com/v1", key, "model-name"))
    .instructions("You help with this repository.")
    .tools([read_file(), edit_file(), bash()])
    .permissions(Policy::ask_for(["bash", "edit_file"]))
    .build()?;

let mut events = agent.stream(session, "Fix the failing test").await?;
while let Some(event) = events.next().await { /* text, tool calls, approvals, done */ }

// A graph of steps with shared state.
let graph = StateGraph::<ReviewState>::new()
    .node("draft", draft_node)
    .node("review", review_node)
    .edge(START, "draft")
    .conditional_edge("review", |s| if s.approved { END } else { "draft" })
    .compile(checkpointer)?;

// A team: a supervisor that hands work to specialists.
let team = Team::supervisor(planner).member(coder).member(tester).build()?;
```

These snippets set the direction. The real API is designed in each roadmap step and may differ.

## Levels

1. **Core types:** messages, content blocks, tool definitions, events, errors.
2. **Models:** one trait for every provider, streaming first; a scripted model for tests.
3. **Tools:** one trait, typed arguments, a registry, a small set of built-in tools.
4. **Agent:** the loop (model, tools, model...), streaming, cancellation, limits.
5. **Safety:** permissions, human approval, hooks.
6. **State:** sessions that persist and resume; context compaction.
7. **Graph:** state graphs with nodes, edges, checkpoints, interrupts.
8. **Teams:** supervisor, handoff, pipeline and parallel patterns on top of graphs and agents.
9. **Capabilities:** MCP, skills, sandboxed execution, long-term memory, observability.
10. **Hosts:** the `seshat-host` library (the local backend of the apps, phase 14), a CLI, a local server, bindings for
    other languages. Each app consumes the host; the platform (identity, workspace, projects) is reached through traits.

## Non-goals

- A user interface in the library crates. Apps live in `apps/` and consume the library (ADR 0004, ADR 0008).
- Replacing the Go runtime on a date. The apps move to the Rust host when it covers what they need (ADR 0008); the Go
  runtime and SeshatOS are not changed from here.
- Everything Wayland Core does: channels, cron, self-evolving prompts, marketplaces, computer use stay out.
- Supporting every model provider. A small set of good adapters (OpenAI-compatible, Anthropic) plus a trait anyone can implement.

## How we will know it is good

- Each level has tests for its contract and passes them offline.
- A complete example per level runs against a real provider when asked (opt-in).
- Memory, start time and per-event overhead are measured and recorded in the roadmap, not assumed.
