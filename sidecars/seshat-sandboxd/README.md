# seshat-sandboxd

The sidecar that confines the agent's commands: one process per session, driven over stdio by
[`seshat-sandbox`](../../crates/seshat-sandbox) with the protocol in [`docs/sandboxd-protocol.md`](docs/sandboxd-protocol.md).
On Windows it runs commands in an AppContainer (`strict`) or under a restricted token with a capability SID (`project`),
as [`docs/adr/0002-windows-execution-profiles.md`](docs/adr/0002-windows-execution-profiles.md) decides.

It came here from the Go repository's `rust/sandboxd` at commit `5fc69d8a` (2026-11-03), as
[ADR 0010](../../docs/decisions/0010-sandbox-sidecar-here-and-on.md) decides; this copy is the one that evolves. Its
documents (`docs/`) came with it and still speak of the Go runtime where they were written for it.

It is outside the repository's workspace: a security boundary with its own rule (`unsafe` denied, allowed call by
call with the safety argument beside it) and its own toolchain pin. Its checks run here:

```sh
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```
