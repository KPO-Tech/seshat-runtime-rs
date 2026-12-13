# Licences: the inventory (2026-11-25)

What the code and its dependencies are licensed under, how it was checked, and what to do before the repository is made
public. The decision it feeds is [ADR 0016](decisions/0016-licensing-and-the-public-private-split.md). This is an
inventory, not legal advice.

## How it was checked, and how to do it again

| What | Command |
|---|---|
| Rust, the workspace | `cargo deny check licenses` |
| Rust, the sandbox sidecar | `cargo deny --manifest-path sidecars/seshat-sandboxd/Cargo.toml check licenses` |
| npm, Studio's page | `node scripts/npm-licenses.cjs apps/seshat-studio` (after `npm ci`) |
| The history | the searches listed under [History](#history) |

`deny.toml` holds the list of licences allowed. All three Cargo trees end with `licenses ok` (on Ubuntu 24.04 under WSL,
`cargo-deny` 0.22; install it with `cargo install cargo-deny --locked`). An `OR` expression passes when one choice
is allowed; an `AND` needs all of them.

## Rust

| Tree | Third-party crates | Licences (all allowed) |
|---|---|---|
| Workspace (engine, host, the paused GPUI app) | 892 | MIT, Apache-2.0 and their `OR` pairs (about 750); Unicode-3.0, Zlib, BSD-2/3, ISC, Unlicense, 0BSD, CC0-1.0, MPL-2.0, BSL-1.0 |
| `webpki-roots` (in the workspace: the Mozilla root certificates, added 2026-12-02) | 1 | CDLA-Permissive-2.0, a licence for data; a binary release should carry its text |
| The sandbox sidecar | 20 | MIT or Apache-2.0, BSD-3-Clause (`seccompiler` is `Apache-2.0 OR BSD-3-Clause`) |

The names that look like copyleft, and why none matters:

| Crate | Licence | Taken as |
|---|---|---|
| `r-efi` | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | MIT or Apache (UEFI only, not on our targets) |
| `self_cell` | `Apache-2.0 OR GPL-2.0-only` | Apache-2.0 |
| `cbindgen`, `dwrote`, `option-ext` (workspace); `cssparser`, `cssparser-macros`, `dtoa-short`, `option-ext`, `selectors` (Studio) | MPL-2.0 | Used as libraries, unmodified: MPL-2.0 is file-level, so their files stay MPL and nothing of ours does. A binary release should carry their notices (below). |
| `libfuzzer-sys` | `(MIT OR Apache-2.0) AND NCSA` | only in fuzzing, not built for a release |
| `ryu` | `Apache-2.0 OR BSL-1.0` | Apache-2.0 |

## npm (Studio's page, about 580 packages)

MIT (470), ISC (52), BSD-3-Clause (11), Apache-2.0 (11), 0BSD, CC0, Unlicense, BlueOak, MPL-2.0 and others. The odd ones:

| Package | Licence | Note |
|---|---|---|
| `jszip` | `MIT OR GPL-3.0-or-later` | taken as MIT |
| `dompurify` | `MPL-2.0 OR Apache-2.0` | taken as Apache-2.0 |
| `lightningcss` | MPL-2.0 | a build tool of Tailwind: it is not in the page's bundle |
| `caniuse-lite` | CC-BY-4.0 | browser-support data used at build time; credit if it is ever shipped |
| `@iconify-json/logos`, `simple-icons`, `highlightjs-vue` | CC0-1.0 | the files are free, **the logos they show are other companies' trademarks** (nominative use only) |
| `@icon-park/react` | Apache-2.0 | the icon set (the 8 MB chunk of the page) |
| `buffers`, `khroma` | no `license` field | read their repositories' files by hand before the release (both are MIT there, to confirm) |
| `@seshat/connector-catalog` | none | our own, in `apps/seshat-studio/shared`: gets the apps' licence |

## What we wrote, and where it came from

| Part | Licence now | Origin |
|---|---|---|
| `crates/*`, `xtask`, `sidecars/seshat-sandboxd` | Apache-2.0 (`LICENSE`, `NOTICE`, manifests) | ours; some files derived from the Go runtime (Apache-2.0) and from Wayland Core (Apache-2.0, headers and `docs/provenance.md`) |
| `apps/seshat-studio` (page) | Apache-2.0 by the repository's file | **imported from SeshatOS (`seshat-desktop`), Apache-2.0 + Commons Clause**: not in `provenance.md` yet |
| `apps/seshat-code` (archived 2026-11-26, ADR 0017: out of the tree and not shipped) | same | ours, with tokens, palettes and icons from SeshatOS (listed, "Apache-2.0 + Commons Clause") |
| `docs/brand/*` | none said | generated from a private identity kit: the logo is the owner's mark, not covered by the code licence |
| Studio's catalogues (`skill_catalog.rs`, `connectors`, `search_domains.json`) | Apache-2.0 | lists of names and addresses; the third-party names in them are trademarks |

The author of all three code bases is one person (`git shortlog`: 1,205 + 1,624 commits of his, and Dependabot's);
relicensing the SeshatOS-derived page is therefore the owner's choice. The copyright holder is written `KPO-Tech` (`NOTICE`,
manifests) in this repository and `Stéphane Kpoviessi (Seshat)` in SeshatOS: settled on 2026-11-25 as the owner's own name.

## History

The public repository starts from a single commit: the history before it is kept private. That history and the files
were searched for key files and key formats and held none. A scan by pattern is not a proof.

## Still to do before a packaged release

1. `THIRD-PARTY-NOTICES` in the packages: the MPL-2.0 crates, the certificates of `webpki-roots`, the icon sets, the fonts
   if any are added (`cargo about` or `cargo deny` can produce the Rust part).
2. The npm licence script in the CI (the Cargo trees are checked there already).
