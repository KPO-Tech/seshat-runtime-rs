## Phase 0 — Foundation

### [x] 0.1 Workspace skeleton (2026-11-12)
Create the Cargo workspace with `seshat-core` only (empty lib), shared `[workspace.package]`, `[workspace.dependencies]`
and `[workspace.lints]` (`unsafe_code = "forbid"`, Clippy `all` + `pedantic` as warnings), `rustfmt.toml`, `clippy.toml`.
- **Exit:** the four validation commands of `AGENTS.md` pass on the empty workspace.

### [x] 0.2 Local check script and CI (2026-11-12)
`scripts/check` (or `cargo xtask check`) runs the validation in one command. A GitHub Actions workflow runs it on
Linux, Windows and macOS (Linux only is fine until the repo is published).
- **Exit:** one command runs every check; the workflow file passes `actionlint`.

## Journal

One line per finished step: date, step, what was learned or measured.

| Date | Step | Note |
|---|---|---|
| 2026-11-12 | 0.2 | `cargo xtask check` (a dependency-free Rust program, so it is the same on every OS) runs fmt, clippy, test and doc with `RUSTDOCFLAGS=-D warnings`, stopping at the first failure; it caught its own formatting and a Clippy `single_match_else` on the first run. `.github/workflows/ci.yml` runs it on Linux, Windows and macOS and passes `actionlint` 1.7.12; it has not run on GitHub yet (no remote). |
| 2026-11-12 | 0.1 | Workspace with `seshat-core` only, edition 2024, resolver 3. Lints: `unsafe_code` forbidden, `missing_docs` and `unreachable_pub` warned, Clippy `all` + `pedantic` plus no `unwrap`/`expect`/`panic`/prints in library code (allowed in tests via `clippy.toml`). `.gitattributes` forces LF. The four validation commands pass. |
