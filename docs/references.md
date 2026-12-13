# References

What to learn from each source, and what to leave alone. Read the part relevant to the current roadmap step only.

## The Go runtime (`../../seshat/seshat-runtime`)

What Seshat already knows how to do. Read it for behavior, edge cases and fixed bugs; do not copy its structure.

| Area | Where | Worth learning |
|---|---|---|
| Agent loop | `internal/engine/loop.go`, `streaming_tools.go` | Turn structure, streaming of tool calls, stop conditions |
| Interrupted turns | `internal/engine/interrupted_turn.go`, `session_rewind.go` | Repairing unanswered tool calls, keeping a stopped turn's work, the note to the model, rewinding the last turn |
| Compaction | `internal/engine/session_compact.go` | When and how to compact, what must survive it |
| Providers | `internal/providers` (`client.go`, `client_anthropic.go`, `circuit_breaker.go`, `catalog.go`) | Provider quirks, retry and circuit breaking, model catalogs |
| Tools | `internal/tools` (`files`, `bash`, `agents`, `registry`, `schema`) | Tool contracts, output limits, path safety |
| Permissions | `internal/permissions` (`engine.go`, `hooks.go`, `denialTracking.go`, `loader.go`) | Modes, rules from several sources, denial tracking, hooks |
| Sandbox | `rust/sandboxd`, `docs/adr/0001-go-rust-boundary.md`, `0002-windows-execution-profiles.md`, `docs/sandboxd-protocol.md`, `docs/spike-windows-*.md` | **Our own Rust**, measured on Windows: project and strict profiles, protocol, invariants. Reuse it first. |
| MCP, skills | `pkg/mcp`, `pkg/skills` | Formats and behaviors SeshatOS users already rely on |
| SDK | `pkg/sdk` | What a host (SeshatOS) actually needs from a runtime |

Not a target here (product features, may come much later or stay in Go): document reading and OCR (`pdfsmart`,
`nativedoc`, `documentreading`), RAG, connectors, audio, image generation, dataflow, automation.

## Wayland Core (`../../references/agents-cli/wayland-core`, Apache-2.0)

A large Rust agent engine (about 800,000 lines with tests, public beta). Read-only. Copy only small units, under the
rules in `AGENTS.md`, and record them in `docs/provenance.md`.

| Crate | Size (lines in src) | Verdict | Why |
|---|---|---|---|
| `wcore-types` | ~9,700 | **Read, maybe copy pieces** | Provider-neutral message and tool types; compare with our phase 1 design |
| `wcore-protocol` | ~18,300 | **Read** | Event stream, commands, approval manager: ideas for phases 1.3 and 5.2 |
| `wcore-providers` | ~39,500 | **Copy candidates** | Anthropic and OpenAI streaming decoders and their test fixtures; Bedrock/Vertex not needed |
| `wcore-config` | ~47,900 | **Read** | `ProviderCompat` (per-provider quirks kept out of the loop) is a good idea; the rest is product config |
| `wcore-tools` | ~89,000 | **Copy candidates** | Read, Write, Edit, Grep, Glob implementations and their tests |
| `wcore-agent` | ~211,700 | **Read only** | The engine; far too coupled (channels, cron, plugins) to copy. Look at `cancel.rs`, `approval.rs`, `compact/`, `durable_child.rs` |
| `wcore-compact` | ~2,200 | **Copy candidate** | Small compaction module |
| `wcore-mcp` | ~10,700 | **Copy candidates** | MCP client and protocol framing |
| `wcore-skills` | ~19,800 | **Read** | Skill format and activation; keep compatibility with Seshat's skills |
| `wcore-sandbox` | ~29,000 | **Read** | Linux/macOS confinement backends; Windows comes from our `sandboxd` |
| `wcore-egress` | ~2,400 | **Copy candidate** | One egress chokepoint with a policy, plus its Clippy guard |
| `wcore-permissions` | ~1,700 | **Read** | Multi-actor ACL for team mode |
| `wcore-swarm` | ~13,300 | **Read** | Worktree-isolated multi-agent dispatch: ideas for phase 8 |
| `wcore-budget`, `wcore-pricing` | ~7,400, ~1,600 | **Copy candidates** | Budget caps and pricing as data |
| `wcore-observability` | ~2,000 | **Read** | Trace schema, prompt-cache discipline |
| `wcore-memory`, `wcore-user-model` | ~17,700, ~1,300 | **Read** | Long-term memory design, for phase 9.6 |
| `wcore-repomap` | ~3,400 | **Read** | Aider-style repository map; a possible tool later |
| `wcore-plugin-*`, `wayland-*` | | **Ignore for now** | Plugin hosts (WASM, subprocess) and plugin shells |
| `wcore-channel-*`, `wcore-channels*`, `wcore-cron`, `wcore-gateway` | | **Ignore** | Chat channels, schedules, persistent gateway: out of scope |
| `wcore-evolve`, `wcore-eval`, `wcore-dispatch` | | **Ignore** | Self-evolving prompts and template routing: out of scope |
| `wcore-browser`, `wcore-cua` | | **Ignore** | Browser automation and computer use: out of scope |
| `wcore-cli`, `wcore-acp` | ~150,000, ~9,300 | **Ignore for now** | Terminal app and ACP server; read `wcore-acp` only when phase 10 starts |

Features worth understanding even if we do not build them yet: "Crucible" (a council of models that cross-check an
answer), budgets and cost tracking, durable child agents, file history for undo.

## LangGraph (ideas only)

The model for phases 7 and 8: a typed shared state, nodes that return updates, reducers that merge them, edges and
conditional edges, compiled graphs, checkpointers that save state after each step, interrupts that pause for a human
and resume, streaming of node updates, and multi-agent patterns (supervisor, handoff, hierarchical teams). Learn the
concepts from its documentation; design the Rust API for Rust (typed state, traits, no stringly-typed state).
