# Spike — language servers in the `project` profile (14.10g1)

The runtime wants the agent to get the errors of the files it edits from the
project's language server (roadmap 14.10g). A language server runs code of the
project: rust-analyzer runs build scripts and procedural macros, others load
plugins and configuration. The owner chose to run them in the sandbox. Before
changing the sidecar so it can hold a live process (a language server is spoken
to over stdin and stdout for as long as the project is open, which the protocol
does not allow today: no stdin, each command run to its end), this note measures
whether the servers work at all in the `project` profile, and what they need.

## Method

A throwaway probe (not kept), linking `seshat-sandbox` and the process helper of
`seshat-tools`. It starts this sidecar (release build of this repository) with
the `project` profile, a capability SID made up for the trial, no `deny_read`
folder and the network open, as Studio does. It makes four small projects in a
temporary folder, each with one error, and runs each tool's **batch** form (one
run to its end, which the protocol allows) both on the machine and in the
sandbox, with the environment the runtime gives commands, then with
`LOCALAPPDATA`, `APPDATA`, `TEMP` and `TMP` added.

Machine: Windows 11 Home `10.0.26200`, not elevated. rust-analyzer 1.97.1 (a
`rustup` component, added for the trial with the owner's leave), gopls
(already installed), Pyright 1.1.414, TypeScript and typescript-language-server
from `npm` in a throwaway folder (removed after), Python 3.12.10, Node from
`C:\Program Files\nodejs`. Measured 2026-11-20.

## Results

| tool | machine | sandbox |
|---|---|---|
| `python run.py` | runs; temp folder `%LOCALAPPDATA%\Temp` | runs; temp folder the sandbox's own, writable |
| `rust-analyzer diagnostics .` | E0308 `expected u32, found &'static str` | the same, 5.7 s |
| `gopls check main.go` | exit 0, nothing printed (not looked into) | `undefined: undefinedName`; 20.5 s the first time, 1.0 s after |
| `pyright --outputjson main.py` | the type error, as JSON | the same, 0.8 s |
| `tsc -p .` (`noEmit`) | TS2322 | the same, 0.5 s |

- **Every server found its error in the sandbox.** Nothing they need is
  refused by the profile.
- **Their caches go to the sandbox's own folders.** The sidecar points
  `LOCALAPPDATA`, `APPDATA`, `TEMP` and the tools' cache variables at folders of
  its own under `%USERPROFILE%\AppData\LocalLow\Seshat\sandbox` (`local`,
  `roaming`, `tmp`, `cargo`, `go`, `npm-cache`), whatever the caller passes. A
  file Python wrote to `%LOCALAPPDATA%` landed in `...\sandbox\local`. So a
  server's first run in the sandbox fills an empty cache (gopls: 20 s, then 1 s),
  and its caches never mix with the person's.
- **A build script the server runs is confined.** A second Rust project's
  `build.rs` tries to write a file outside the project; rust-analyzer ran it in
  the sandbox (its output is in the project's `target`) and the write was
  refused: `Err(Os { code: 5, kind: PermissionDenied, message: "Access is
  denied." })`. The folder outside stayed empty. This is the point of running
  servers in the sandbox.
- **The toolchain is read where it is installed.** rust-analyzer as a `rustup`
  proxy picks the toolchain as it would on the machine: `stable` here, where the
  component was not installed, until `RUSTUP_TOOLCHAIN` named the one that has
  it. A project's own `rust-toolchain.toml` decides, as in an editor; a server
  missing from that toolchain is a message to the person, not a fault of the
  sandbox.

## What this does not measure

A **live** server: these are batch runs. The protocol has no way yet to keep a
process running, write to its stdin and read its stdout as it comes. That is
the change of 14.10g2; the profile itself is not the obstacle.

## Consequences for 14.10g2 and 14.10g3

1. The sidecar needs a long-lived process: started with stdin open and no
   timeout of its own, stdin written in frames, stdout and stderr streamed as
   `chunk`s (they already are), stopped on demand or when the session ends; the
   same job object and the same profile as a run.
2. No new grant is needed for the servers: the profile and the redirected cache
   folders are enough. The first start of a server in a fresh sandbox is slow
   (its cache is empty); the runtime should start it ahead, when a project
   opens, not on the first edit.
3. Which server runs is found as on the machine (the program on `PATH`, the
   project's toolchain); a missing one is said once, not retried at each edit.
