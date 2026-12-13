# 0009 — Where Seshat Studio and the Knowledge app live

- **Status:** superseded (2026-11-25) by [ADR 0016](0016-licensing-and-the-public-private-split.md). Proposed on 2026-11-17;
  never carried out. The file keeps its name so that links hold.
- **Applies to:** `apps/seshat-studio`, `apps/seshat-rag`, the Studio part of the Makefile (`mk/studio.mk`).
- **Follows:** [0001](0001-rust-runtime-as-a-library-side-project.md) (the runtime is a library), [0008](0008-host-and-rich-apps-on-tauri.md)
  (one Rust host for the apps, the rich apps on Tauri).

## What was proposed

Seshat Studio (Chat and Code) and Knowledge are applications of the platform, not tools of the runtime, and the
platform depends on the runtime, never the other way round. The proposal was to move `apps/seshat-studio` and
`apps/seshat-rag` into the platform's repository once step 14.9 had stopped finding missing routes every day, keeping
their history (`git subtree split`), turning the path dependencies on the host crates into pinned git dependencies, and
keeping in this repository the library crates, `seshat-host`, `seshat-serve`, `seshat-cli`, `apps/seshat-code` and `xtask`.

The reason was that the repository was meant to become public and Studio's page, imported from SeshatOS, was then under
a licence that did not allow it.

## What happened

The owner decided otherwise ([ADR 0016](0016-licensing-and-the-public-private-split.md)): he is the only author of the page,
and Studio is published under Apache-2.0 with the engine. Nothing needs to move for the licence's sake. The move, if it
is ever made, is for tidiness; the approach above (subtree split, pinned dependencies) still describes how.

What stands from this record:

- `seshat-serve` speaks the frontend's wire format. That is a protocol, written from the frontend's types (14.8a), and it
  stays in this repository, versioned with the host.
- The platform lives in its own, private repository and depends on this one.
