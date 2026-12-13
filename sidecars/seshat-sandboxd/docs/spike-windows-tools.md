# Spike — what the tools of real projects do in the sandbox

Step 23.7 of [phase 23](../../../docs/roadmap/phase-23-sandbox.md), measured 2026-11-29. This note records the
measurement.

## Method

A throwaway project on a data volume, its commands run through the product: the host's `bash` and `powershell` tools,
confined by the release sidecar in the `project` profile, the default refusals on. Windows 11 Home 26200, a normal
account, not elevated, network open, **another Git Bash running on the machine**. The questions about the identity were
put to a copy of the sidecar with tests added, outside the repository. The project and its rights were removed
afterwards.

## What works

| Command | Seen |
|---|---|
| `git init`, `add`, `commit`, `branch`, `switch`, `log` | works, with no hook |
| `npm init`, `npm install`, `npm run`, `npx` | works; 11 packages in 12 s |
| a Node server, then Vite's, asked from a second command | both answer on `127.0.0.1` |
| `python -m venv`, `uv venv`, `uv pip install` | works; `uv` copies instead of hard-linking |
| `pip install` | **never answered**, then works once its cache is redirected (fixed in this step) |
| `go run`, `go get` | works |
| `cargo run` with no dependency | works, build and link |
| `cargo build --offline` with `CARGO_HOME` the person's, which commands cannot write | works for what is already downloaded |
| `git ls-remote https://…` with `http.sslBackend=openssl` | works |

## What does not

| Command | Seen | Cause |
|---|---|---|
| `curl.exe`, `git` over HTTPS as installed, `cargo` downloading, PowerShell `Invoke-WebRequest` | `SEC_E_NO_CREDENTIALS` | Windows' own TLS (Schannel) gives nothing to a token with restricting identifiers |
| `git` hooks, `!` aliases, credential helpers, `fetch`/`push`/`clone` of a repository on the disk | `sh.exe: NtCreateDirectoryObject … 0xC0000022` | Git starts the `sh.exe` of its install, which cannot start in the sandbox while another Git Bash runs; the private copy holds the shell but not Git |
| `ping` | `General failure` | low integrity: it answers at the person's integrity |
| `gh` | runs, not signed in | its settings are looked for in the redirected `APPDATA` |

**Schannel.** Tried with, besides the shipped identifiers, *Restricted code*, local and console logon, this
organisation, NTLM, local account, system, network service, anonymous and administrators: the same refusal each time,
at low integrity and at the person's. With no restricting identifier it works. Those identifiers are what keeps the
refused folders refused. Anthropic's [sandbox-runtime] states the same limit, with no way round, and steers Git to
OpenSSL. A command let out (23.5) carries the same identifiers, so it has the same limit.

[sandbox-runtime]: https://github.com/anthropic-experimental/sandbox-runtime

## The system's credential store is open to commands

A throwaway generic credential was made for the measure, then removed; no other was read.

| Identity | Reads the credential |
|---|---|
| as shipped | **yes** |
| a command let out | **yes** |
| with no restricting identifier | yes |
| without the account's identifier, or the logon's | programs no longer start, or their libraries fail to load |

So any confined command reads what the person's account keeps in the Credential Manager. Seshat keeps there the keys
typed into Studio, the model providers' and the GitHub account's (14.9f3, 22.1); other tools keep theirs (Git
Credential Manager, `gh`). Refusing folders does not cover it. Linux's keyring, over D-Bus, was not measured.

## After the step

Measured again through the product, on the same machine, with the step's sidecar and host:

| Command | Seen |
|---|---|
| a Git hook, a `!` alias, `push`, `fetch` and `clone` of a repository on the disk, from bash and PowerShell | work: the copy's Git starts the copy's shell |
| `git ls-remote` and `clone` over HTTPS, from both | work |
| `git credential fill` for a throwaway credential, confined | gives nothing |
| `cargo build` with a dependency already downloaded | builds; a missing one is said, with what to do |
| `pip install` in a virtual environment | works |
| `curl.exe`, PowerShell's `Invoke-WebRequest`, `ping`, `gh` | fail as before, each now said in the result |
| let out: `git ls-remote`, a `!` alias | work, with the person's credential helpers |

The copy is about 320 MB, made once for each version of Git.

## What this does not prove

- Anything about a machine where no other Git Bash runs: Git's shell was not tried there.
- That no identity both reads the profile and is refused the credential store; those listed were tried.
- `dotnet`, Java, `pnpm`, `yarn`, `poetry` were not tried.
