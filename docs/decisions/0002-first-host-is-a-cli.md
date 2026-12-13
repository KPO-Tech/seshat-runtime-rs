# 0002 — The first host is a command-line agent

- **Status:** accepted; its "no full-screen interface" is amended by [ADR 0004](0004-seshat-code-first-app.md)
- **Date:** 2026-11-13

## Context

Phases 1 to 9 built a library: models and providers, tools, the agent loop with permissions, approval and hooks,
sessions and context management, graphs with checkpoints, teams, MCP, skills, the sandbox client and egress control.
Nothing uses it yet but its tests and examples. ADR 0001 left the first host to its own decision, and the roadmap
names three: a local server compatible with the SeshatOS desktop API, a CLI, and bindings (Python, TypeScript).

What the library lacks most is a run against real conditions: step 4.4 is still open because no real provider has
driven the agent, the live examples of 8.2 and the MCP client have never met a real counterpart, and the pieces have
never been put together in one program.

## Options

1. **A local server for the SeshatOS desktop.** SeshatOS could talk to this engine instead of the Go runtime.
   - For: the largest use if it ever replaces the Go engine.
   - Against: the desktop API is large (sessions, projects, scheduling, knowledge, settings), so the first useful
     version is far away; it puts this side project on SeshatOS's critical path, which ADR 0001 rules out; two engines
     behind one desktop would have to stay in step.
2. **A command-line agent.** A program in the terminal: a prompt, the answer streamed, tools asked in the terminal.
   - For: small; touches nothing else; runs every piece for real (a provider, the file and shell tools, approvals,
     sessions, MCP servers, skills, the sandbox, the egress policy); a person can use it from day one; it is also the
     natural place to tick 4.4 and to try the live examples.
   - Against: no product uses it; a line-based terminal program is not a full-screen interface.
3. **Bindings (Python, TypeScript).**
   - For: the library reaches more people, and LangGraph users find a familiar shape.
   - Against: a second toolchain (PyO3 or napi), packaging per platform, and an API that must first prove itself in
     Rust; best done once a Rust host has shaken the API out.

## Decision

The first host is a **command-line agent**, a new crate `seshat-cli` with a binary named `seshat-rs` (not `seshat`,
which is the Go runtime's command and may be on the same PATH).

- It is a line-based program: text streamed to the terminal, approvals asked inline, Ctrl-C to cancel. No
  full-screen interface: that stays in SeshatOS and the Go runtime.
- It depends on the library crates directly. The facade crate (`seshat`) comes when a second host needs the same set.
- It is built in steps (roadmap phase 10): one-shot runs first, then conversations, then the capabilities from a
  configuration file.
- The server for SeshatOS and the bindings stay possible and need their own ADR, after the CLI has run the library
  for real.

## Consequences

- The library's public API gets its first real user; what the CLI finds awkward is fixed in the library, in the step
  where it shows, not worked around in the CLI.
- Step 4.4 is ticked once the CLI (or the agent example) runs against a real provider, by the owner.
- Live use needs keys and network: the CLI's own tests stay offline (scripted model, temporary folders); live runs
  stay opt-in, as everywhere else.
- Nothing in SeshatOS or the Go runtime changes.
