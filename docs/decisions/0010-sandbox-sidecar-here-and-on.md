# 0010 — The sandbox sidecar comes into this repository, and Studio runs commands in it by default

- **Status:** accepted (2026-11-19, by the owner, in two answers: "Bring it here", "On by default").
- **Applies to:** a new folder `sidecars/seshat-sandboxd`, `crates/seshat-host` (the sandbox's settings),
  `apps/seshat-studio` (which ships the sidecar), step 14.9f6.
- **Follows:** phase 9 (9.3: `seshat-sandbox`, the client of the sidecar's protocol), 14.7d2 (the host's sandbox
  settings). **Changes** one rule of the Go repository's ADR-0002 (its rule 6, "off by default at first").

## Context

Studio runs the agent's commands on the person's machine, with the person's rights. `seshat-sandbox` (9.3) already
drives the sidecar that confines them, `seshat-sandboxd`, and the host already starts it from its settings (14.7d2);
a sandbox that was asked for and does not run refuses the turn. What is missing is the sidecar itself: it lives in
the Go repository, `../../seshat/seshat-runtime/rust/sandboxd` (Rust, about 4,800 lines, its own reviewed `unsafe`,
its decisions in that repository's ADR-0001 and ADR-0002, its protocol in `docs/sandboxd-protocol.md`). Studio has no
copy, and nothing in this repository builds one. SeshatOS shipped a built `seshat-sandboxd.exe` next to its backend,
off by default (ADR-0002, rule 6: "it becomes the default only after real use, in a decision of its own").

## Decision

1. **The sidecar's source comes here**, as it is at the Go repository's commit
   `5fc69d8aad5359be37f5fd32dbc1641d0d889fbd` (its last change, 2026-11-03), in `sidecars/seshat-sandboxd`: a crate of
   its own **outside the workspace** (like `apps/seshat-studio`), so the workspace's `unsafe_code = "forbid"` stays as
   it is and the sidecar keeps its own rule (`unsafe` denied, allowed call by call with the safety argument beside it).
   Its ADR-0001, ADR-0002 and protocol come with it, in its `docs/`. The Go repository is not changed; this copy is
   the one that evolves from now on. It belongs to the runtime, not to Studio: it stays here when Studio moves
   (0009).
2. **Studio ships it and runs commands in it by default** (the `project` profile of ADR-0002: writes confined to the
   project, the listed folders unreadable, reads elsewhere and the network open). It can be turned off in
   Settings > Environment. It still fails closed: when it is on and cannot start, the turn is refused, never run on
   the machine. The product says what it protects in ADR-0002's words, never "sandboxed".

## Consequences

- The identity the `project` profile needs (a capability SID made once per install) and the protection of the listed
  folders (a deny ACE written by `seshat-sandboxd protect`, taken back by `unprotect`) move into the host, as they were
  in SeshatOS's backend.
- Changing the ACL of the person's folders is now done when Studio first starts, not when they turn the sandbox on:
  the list is shown in Settings > Environment, each entry can be removed, and turning the sandbox off takes every
  ACE back (ADR-0002, rule 4, otherwise unchanged).
- `cargo xtask check` does not build the sidecar (it is outside the workspace); its own checks run in its folder.
