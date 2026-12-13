# 0016 — Licences, and what is public and what stays private

- **Status:** the engine and the apps are **Apache-2.0** (accepted 2026-11-25: the owner follows the recommendation, option A
  below); the platform stays private; the copyright holder is **Stéphane Kpoviessi** (the owner, by his own word, 2026-11-25).
  The history is not published: the public repository starts from a single commit (the owner's choice); the files that
  carry the decision are in this repository (see *Applied*).
- **Applies to:** `seshat-runtime-rs` (this repository), `seshat-platform-rs` (private), and the apps of
  [ADR 0009](0009-apps-move-to-seshatos-rs.md).
- **Why now:** the CI of a private repository stopped for want of paid minutes; a public repository runs standard jobs for
  free. The owner also wants the app and the engine to be usable by others while the platform stays the business.

## Context

What exists:

| Part | Where | Today |
|---|---|---|
| The engine (`seshat-core`, `-model`, `-tools`, `-agent`, `-store`, `-graph`, `-team`, `-mcp`, `-skills`, `-memory`, `-web`, `-local`, `-catalog`, `-prompt`, `-human`, `-egress`, `-download`, `-sandbox`) | `seshat-runtime-rs/crates` | Apache-2.0 (`LICENSE`, `NOTICE`, every manifest) |
| The host (`seshat-host`) and its HTTP face (`seshat-serve`, `seshat-cli`) | same | Apache-2.0 |
| The sandbox sidecar | `seshat-runtime-rs/sidecars/seshat-sandboxd` | Apache-2.0 (copied from the Go runtime) |
| Seshat Studio (the Tauri app and its React page) | `seshat-runtime-rs/apps/seshat-studio` | Apache-2.0 by the repository's file, **but the React page was imported from SeshatOS, which is Apache-2.0 + Commons Clause** |
| `seshat-code` (GPUI, paused), `seshat-rag` (empty) | `seshat-runtime-rs/apps` | Apache-2.0 by the repository's file; `seshat-code` copies some SeshatOS tokens |
| The platform: identity, organisations, workspaces, applications, rights, Home, Cloud | `seshat-platform-rs` | private, "licence not chosen yet"; it depends on the runtime, never the reverse |
| The Go runtime and SeshatOS | the Go repositories, beside this one | the runtime Apache-2.0; SeshatOS Apache-2.0 + Commons Clause (no selling) |

The facts that decide the options (details and sources in [licensing.md](../licensing.md)):

- **Every third-party dependency is permissive** (Rust: 892 + 682 + 20 crates; npm: about 570 packages). The few copyleft
  names are dual licences read under their permissive choice, or file-level MPL-2.0 used unmodified. Nothing forces a
  licence on us.
- **The owner is the only author** of all three code bases (the only human in `git shortlog`; Dependabot aside). Relicensing
  his own code, including the SeshatOS-derived page, needs no one's consent. The copyright holder is written two ways
  (`KPO-Tech` in `NOTICE` and the manifests, `Stéphane Kpoviessi (Seshat)` in SeshatOS's `LICENSE`): it must be one name
  before a licence is published.
- **The history holds no secret** (a search for the usual key formats and for key files, in every commit, found nothing)
  but holds the author's email on 494 commits, and `docs/brand/` and a few paths name the owner or the machine.
- **The brand and logos are not under the code licence.** `docs/brand` is "generated from the Seshat AI identity kit"; the
  provider logos in the page (`@iconify-json/logos`, `simple-icons`) are CC0 files showing other companies' trademarks.

## Decision (proposed)

### 1. Three places

1. **`seshat-runtime-rs`, public: the engine, the host, the sidecar.** Apache-2.0, as now. It is the library other people
   build on, a public sandbox is a sandbox others can audit, and Apache's patent grant is what companies look for. The
   crates that are the **client side of the platform's SDK** (the `Identity`, `Workspace` and `Projects` traits and their
   local implementations, already behind traits since ADR 0008) are in the same repository and the same licence: the SDK
   is public by being here, the servers are not.
2. **The apps, public or not:** see **To decide** below. They leave `seshat-runtime-rs` (ADR 0009's plan) for a repository of
   their own, `seshatos-rs`, which depends on the runtime like the platform does. Until it exists, the directory stays
   where it is and is labelled in its `README`.
3. **`seshat-platform-rs`, private: identity, organisations, projects of the cloud, billing, Home's server and Cloud.**
   No licence is published. Its public face is the SDK of (1) and a documented HTTP API. It never copies code out of a
   public repository without keeping its notice (Apache requires that), and no public repository depends on it.

### 2. One copyright line

`Copyright 2026 Stéphane Kpoviessi`, the owner's own name (his choice, 2026-11-25), in `NOTICE`, in the installers'
publisher and copyright, and in every `LICENSE` or `NOTICE` added later. A dual licence, if one is ever offered, needs the
licensor to hold all the rights: the owner is the only author, and a CLA would be added before the first outside
contribution to such a part.

### 3. Contributions

A public repository receives outside code. Either **a CLA** (a contributor licenses the code to the project, so that the
owner can still offer another licence) or **the DCO** (a sign-off; the code stays under the repository's licence). The
engine is Apache-2.0 for good, so the DCO is enough there. An app that is dual-licensed needs the CLA.

### 4. Names and logos

The licence gives no right to the name "Seshat" or to the logos. A short `TRADEMARKS.md` says forks may use the code and
must rename. Registering the mark is a separate matter, for a lawyer.

### To decide: the apps' licence

| Option | What it gives | Cost |
|---|---|---|
| **A. Apache-2.0** (same as the engine) | The widest use and trust: an app that handles keys and runs commands is better when anyone can read it and package it. No CLA needed. | Anyone may take the app, rename it and sell it, or close a modified copy. The business is then only the platform. |
| **B. AGPL-3.0, with a commercial licence on request** | A company that wants a closed or hosted derivative must buy a licence; a community fork stays open. Compatible with all the dependencies (Apache and MIT go into AGPL, not the reverse). Needs the CLA, and one copyright holder. | Some companies refuse AGPL outright; copyleft protects a desktop app less than a service; a commercial offer needs someone to sell and support it. |
| **C. Keep SeshatOS's Apache-2.0 + Commons Clause** | One rule across the products; nothing can be sold. | Not an open-source licence (the OSI says so; GitHub shows "other"); the Commons Clause is loosely worded (SeshatOS's own `LICENSE` says so); many companies, and Linux distributions, will not package it. |
| **D. Close the apps** | Full control. | The CI problem is solved only by paying; trust in an app that runs commands on the machine is lower; the engine alone is not a product people can try. |

**Recommendation: A for Studio, B only if the owner plans to sell licences of it.** The value the owner described is the
platform (accounts, organisations, cloud projects, identity), which stays private either way; an app the people can read
is the best advertisement for it. If a competitor repackaging Studio is the fear, B answers it, and the CLA must be in
place **before the first outside contribution**, not after. `seshat-code` (paused) and `seshat-rag` (empty) follow
Studio.

The Go SeshatOS keeps its own licence: it is a different product, and this decision does not touch it.

## Before the first public push (the order)

1. Copyright holder and the apps' licence: decided (above).
2. Write the files: `LICENSE` and `NOTICE` in each repository and each directory that has another licence (`apps/…`),
   `licence` fields in the manifests, `SPDX-License-Identifier` headers if wanted (not required by Apache), `TRADEMARKS.md`,
   `CONTRIBUTING.md` (DCO or CLA), `SECURITY.md`.
3. Run `cargo deny check licenses` on the three Cargo trees and the npm check of [licensing.md](../licensing.md) (done once on
   2026-11-25, see there; the config is `deny.toml`), and keep them in the CI.
4. Add `docs/provenance.md` rows for what is missing: the Studio page (imported from SeshatOS) and the sidecar's own
   docs are listed or not as the table says.
5. Decide the **history**: either publish it (nothing secret was found, but 494 commits carry an email and `docs/` carries
   the owner's plans and some local paths: read them first), or publish from a **fresh history** (one squashed first commit
   per repository, the private history kept private). The second is the safer way and costs the "who changed what" trail.
6. Read `docs/` as a stranger: the roadmap and the ADRs hold the product's plans (the platform, prices, ideas such as 14.22).
   What is not to be public moves to the private repository before the push.
7. Make the repository public; turn on the standard runners; run the `bundle` job once.

## Consequences

- If accepted, the CI problem ends without paying, and the engine and the sandbox become auditable.
- The platform repository gains a licence decision of its own (proprietary notice, no public licence), tracked in its docs.
- The apps' repository split costs a few days (ADR 0009) and changes paths in the roadmap; it can wait: a public
  `seshat-runtime-rs` with `apps/` inside works the same, only with the apps' licence written in `apps/…/LICENSE`.
- Nothing here is legal advice; a lawyer should read the final texts before a commercial licence is offered.

## Applied (2026-11-25)

- The apps stay under the repository's Apache-2.0: no file of licence changes, because the repository already says so.
  The page imported from SeshatOS is relicensed by its author (the owner, the only author), which `docs/provenance.md` now
  says in a row of its own. SeshatOS itself keeps Apache-2.0 + Commons Clause.
- `license` fields in Studio's `package.json` files; `CONTRIBUTING.md` (the DCO: the engine is Apache-2.0 for good, so no CLA),
  `SECURITY.md` and `TRADEMARKS.md` (the name and the logos are not under the code licence) at the root; a `licenses` job in the CI.
- The copyright holder is the owner's name, in `NOTICE` and in the installers' publisher and copyright; the GitHub organisation
  `KPO-Tech` only hosts the repositories. SeshatOS's own `LICENSE` says `Stéphane Kpoviessi (Seshat)`: the same person.
- This **amends ADR 0009**, which put `apps/seshat-studio` in the private platform repository: Studio is public, Apache-2.0.
  The move of the apps (if it still happens) is for tidiness, not for secrecy.
- Not done: the history, `gitleaks` (a download), the move of the apps to
  `seshatos-rs` (ADR 0009, can wait), and reading `docs/` as a stranger.
