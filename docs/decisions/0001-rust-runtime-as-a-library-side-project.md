# 0001 — A Rust agent library, written from scratch, as a long-term side project

- **Status:** accepted
- **Date:** 2026-11-12

## Context

Seshat ships a Go runtime (`seshat-runtime`) used by SeshatOS and SeshatCloud. In October 2026 a full Rust rewrite was
judged not worth it at that time; the runtime's ADR 0001 kept Rust for execution confinement only (`sandboxd`).

On 2026-11-12 a first attempt imported Wayland Core (Apache-2.0) wholesale: 49 crates, about 837,000 lines with tests,
plus copies of the SeshatOS desktop and a new local server. Most of that code was outside Seshat's scope (chat
channels, cron, self-evolving prompts, plugins, computer use), the engine depended on it directly, the renaming broke
the build, and keeping a copy of the desktop would have meant two diverging frontends.

## Decision

1. Start over in `seshat-runtime-rs` with an empty workspace. Remove the import, the desktop copy and the server.
2. Build a **library to build agents** (single agent, graphs, teams), in the spirit of LangGraph, level by level,
   following the roadmap (`docs/roadmap/`).
3. Write it for this project. The Go runtime is the reference for behavior and lessons, **without a parity
   requirement**. Wayland Core is a read-only reference from which small, tested units may be copied with provenance.
4. It is a side project: the Go runtime and SeshatOS stay the priority. No product depends on this library until a
   later ADR decides it.
5. No frontend here. A host (server compatible with SeshatOS, CLI) is decided in its own ADR after phases 1 to 8.

## Consequences

- Progress is measured by roadmap steps with exit criteria, not by lines imported.
- The runtime's ADR 0001 (Rust only for confinement) still governs the Go runtime. This repository is separate and does
  not change it.
- Copied code carries its license header and is listed in `docs/provenance.md`.
- The `sandboxd` work in the Go runtime repository is reused in phase 9.3 rather than replaced.
