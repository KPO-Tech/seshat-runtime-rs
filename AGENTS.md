# Seshat Runtime (Rust) — instructions for contributors and coding agents

Read this file, then `docs/vision.md`, `docs/architecture.md` and `docs/roadmap/README.md` (then the file of the phase at hand), before you change anything.
Every task in this repository is a step of the roadmap (`docs/roadmap/`). If what you are asked to do is not a step there, stop and say so.

## What this project is

A Rust library to build AI agents: one agent, a team of agents, or a graph of steps (in the spirit of LangGraph), with
models, tools, permissions, sessions and streaming. It is written from scratch, small and fast, one level at a time.

It is a **long-term project**. Since [ADR 0008](docs/decisions/0008-host-and-rich-apps-on-tauri.md) (2026-11-15) the owner
is rebuilding the apps in Rust on this library: a host library (`seshat-host`) that does locally what the Go backend did,
and the apps on top of it (a terminal client, a desktop one). The Go runtime (`../../seshat/seshat-runtime`) and the SeshatOS product (`../../seshat/SeshatOS`) stay in use
until the host covers what the apps need, and **nothing here may change them**.

## Where ideas come from

| Source | Role | Rule |
|---|---|---|
| `../../seshat/seshat-runtime` (Go) | What Seshat already does and has learned: edge cases, bugs fixed, prompts, tool behaviors | Read it to learn. Exact parity is **not** a goal: keep a behavior when it is right, do better when it is not. |
| `../../references/agents-cli/wayland-core` (Rust, Apache-2.0) | A large Rust agent engine with good pieces (providers, tools, MCP, sandbox, egress) | Read-only reference. A file or function may be **copied** when it is clearly better than rewriting it, under the rules below. Never import a crate or a whole tree. |
| LangGraph (Python) | The shape of the public API for graphs and teams: state, nodes, edges, checkpoints, interrupts | Ideas only. No code. |

`docs/references.md` lists what is worth looking at in each source, and what to ignore.

These paths are relative to the author's own folder of projects, and a clone alone does not have them. Since 2026-11-16
the projects live in one folder: this repository in `seshat-rs/` (the Rust generation, next to the coming
`seshat-platform-rs`), the Go and TypeScript repositories in `seshat/`, other people's projects in `references/<theme>/`. The docs
here use these paths. Older commits and texts copied from elsewhere may still write `../seshat-runtime`, `../SeshatOS` or
`helps/...`: read them as `../../seshat/seshat-runtime`, `../../seshat/SeshatOS` and `../../references/<theme>/...`.

## Copying from Wayland Core (or any other source)

Wayland Core is Apache-2.0, like this project, so copying is allowed if its terms are kept:

1. Copy the smallest unit that does the job (a function, a module), never a crate.
2. Keep the original copyright header if the file has one, and add at the top:
   `// Derived from wayland-core <path> (Apache-2.0, Copyright 2026 Ferrox Labs), modified for Seshat.`
3. Add a row to `docs/provenance.md`: our file, source path, what was changed.
4. Adapt it to this project: our names, our error types, our dependency choices. Remove everything the current step does not need.
5. Bring its tests with it, or write new ones. Copied code without tests is not accepted.
6. Never copy branding, product names, telemetry, URLs, keys, prompts that name another product, or upstream release tooling.

## Out of scope (do not add)

- A desktop or web frontend, except the apps of this repository's own plan: the terminal client `seshat-tui` (ADR 0017,
  phase 19) and the desktop app on the SeshatOS frontend (Electron since ADR 0018, `apps/seshat-studio`; its former Tauri generation, ADR 0008,
  was removed on 2026-11-27). The GPUI `seshat-code` is archived
  (ADR 0017) and is not worked on. The library crates hold no user interface.
- A copy of the Go backend. The host (phase 14) rebuilds only what the apps need, each part inventoried first (14.1);
  the Go backend and the SeshatOS app are not changed from here.
- Chat channel adapters (Slack, Telegram, WhatsApp, email...), cron, self-evolving prompts, marketplaces, computer use.
- Organization, billing, accounts: that is SeshatCloud. Identity, workspace and projects come from the SeshatOS SDK, behind
  traits of the host with a local implementation (ADR 0008); the host does not rebuild them as a platform.

## How to work

- **One roadmap step at a time.** Finish it (its exit criteria pass), record it in its phase file of `docs/roadmap/` (tick the box, date,
  one line of what was learned), then move to the next. Do not start the next step in the same change.
- **Small changes.** A change touches one crate and one concern. No drive-by refactors, renames or formatting of other code.
- **Design before code** for anything public: write the API sketch in the step's section of the roadmap (or an ADR in
  `docs/decisions/` for a lasting choice), then implement.
- **Ask, do not guess,** when a step is ambiguous or seems wrong. Propose a change to the roadmap instead of drifting.

## Match the references

No easy way out when it is not good for the product. Before building a part that other projects already do (a chart editor, a
dashboard, a slide editor, an agent behavior):

1. **Study how the references do it**, in their code and, where possible, in the running application.
2. **Write what we aim for** before any code: what they offer, how they do it, what ours will do, how fast it must be.
3. **Reach at least their quality**, preferably better, fitted to our needs, with very good performance. Measure it.
4. **A first version is a step, not the end**: list in the roadmap what is still missing; only the owner drops it.

Code is never copied from a project whose license does not allow it (AGPL, for example): behavior and ideas only.

## Rust rules

- Toolchain pinned in `rust-toolchain.toml`; edition 2024. Workspace lints: `unsafe_code = "forbid"`, Clippy `all` and
  `pedantic` as warnings, denied in CI. A lint is silenced only on the item, with a comment saying why.
- Library crates return typed errors (`thiserror`), never `anyhow`. No `unwrap`/`expect`/`panic!` in library code paths
  except for a proven invariant written next to it.
- Async on `tokio`. Every long operation accepts cancellation (`tokio_util::sync::CancellationToken`) and stops promptly.
  Spawned tasks, queues, retries and timeouts are bounded.
- No process-global mutable state. Configuration, clocks, storage, credentials and human interaction are injected.
- Keep the public API small: expose traits and builder types, keep implementation types private. Every public item has a doc comment.
- Optional capabilities sit behind Cargo features so a user pays only for what they use. The default feature set stays minimal.
- **Dependencies:** each new one needs a reason in the change description (what it does that we should not write).
  Prefer well-maintained, widely used crates. No new dependency for something a few lines of code do.
- Performance is a goal: no needless clones of large values, stream instead of buffering, measure before optimizing,
  and keep a benchmark for anything claimed to be fast.
- Untrusted input (model output, tool arguments) is never interpolated into a shell string; pass argv arguments.
- Never log secrets or full tool inputs that may hold them.

## Tests

- Every step ships tests for its exit criteria. Tests run offline: models are mocked with the scripted model (roadmap
  step 2.1), files live in temporary directories, no network, no real credentials.
- An administrator or root account is refused the autonomous and full-access modes, so their tests fail there: set
  `SESHAT_TEST_NOT_ELEVATED=1`, which debug builds alone read (the CI does).
- Tests that call a real provider are opt-in and never run by default: they are ordinary tests (no `#[ignore]`) that
  return at once unless `SESHAT_LIVE_TESTS=1`, and then need their variables (`SESHAT_LIVE_<PROVIDER>_*`, or the
  service's usual key such as `TAVILY_API_KEY`), failing if one is missing. A test against a local binary we do not
  build here names it with its own variable (`SESHAT_SANDBOXD`) and skips without it.
- Do not weaken an assertion, delete a test or mark it ignored to get a green build. Fix the cause or say why it fails.

## Validation (run before saying a step is done)

```sh
cargo xtask check
```

It runs, in order and stopping at the first failure (see `xtask/src/main.rs`), the same thing the CI runs on Linux,
Windows and macOS:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
```

While working, `cargo xtask check --fast` runs the same format, Clippy and test steps on the crates changed since
`origin/dev` and the crates that depend on them, with no doc step; a change outside the crates (`Cargo.lock`, a root
manifest, `xtask`) takes the full check. It is a help for the work in progress: a step is still said done, and pushed,
only after the full `cargo xtask check`.

`cargo xtask clean` removes the build folders cargo leaves behind (a `target` grows without limit, and a machine with
several sessions ends with a hundred gigabytes of them). It touches only a folder cargo itself marked (its `CACHEDIR.TAG`),
leaves alone one that changed in the last ten minutes, and `--dry-run` lists what it would free; `--tests-only` removes just the
test programs and keeps the compiled libraries. Run it in WSL too: its folders are not seen from Windows.

Report the commands you ran and their result. A check that could not run (missing tool, no network) is a limitation,
never a pass.

## Git

- The remote is `origin`, `github.com/KPO-Tech/seshat-runtime-rs`.
- Two long-lived branches: `dev`, where work comes together, and `main`, which receives `dev` when it is stable. Neither
  takes a direct commit.
- Topic branches (`step/2.1-scripted-model`, `fix/...`, `docs/...`) start from `dev` and come back to it through a pull
  request; stage explicit paths, never `git add -A`.
- Commit messages: Conventional Commits, English, say what changed and why. No `Co-Authored-By`, no "Generated with" line.
- No push, tag or publication unless the owner asks.
