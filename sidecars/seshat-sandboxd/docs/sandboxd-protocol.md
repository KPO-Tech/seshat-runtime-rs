# `sandboxd` — the Go ↔ Rust boundary

`seshat-sandboxd` is the sidecar that owns execution confinement. The Go engine
owns everything else: the agent loop, prompts, providers, tools, sessions, policy
decisions and the terminal interface. This document is the normative description
of the contract between the two. It is an internal contract — no public API, no
SDK, no MCP surface — and it changes with `sandboxdProtocolMajor`.

Implementation: the client [`crates/seshat-sandbox`](../../../crates/seshat-sandbox/src/lib.rs)
and the sidecar [`sidecars/seshat-sandboxd`](../) (written first in Go, `internal/sandbox/sandboxd.go`, in the Go repository).

## 1. Why a process, not a library

Three properties, in order of importance:

- **A crash does not cross.** A fault in the sandbox kills the sandbox, not the
  session that was running. Go's own execution path stays intact.
- **No C toolchain.** A `cdylib` would make `go build` depend on a native
  toolchain on every platform — the property `modernc.org/sqlite` was chosen to
  preserve. A process boundary needs neither cgo nor bindgen.
- **An audit surface that fits in a page.** The sidecar receives a command, a
  directory, limits and an environment. It never sees a prompt, a model, a
  token, a session or a conversation. What an attacker could reach through it is
  a command line.

## 2. Transport

**stdio only.** The runtime starts the binary, speaks over stdin/stdout, and
kills the process when the session ends. No TCP port, no Unix socket, no shared
daemon — therefore no authentication to design, nothing to discover, no port to
collide with, and a lifecycle that makes an orphan sidecar visible immediately
rather than after a reboot.

**Framing:** a 4-byte big-endian length followed by exactly that many bytes of
UTF-8 JSON. Lengths outside `1..=8 MiB` are refused before allocation. Each side
rejects unknown fields: a peer that sends a field this side does not know may
also mean something different by the ones it does.

**Why JSON and not protobuf.** This boundary carries shell output — arbitrary
bytes, ANSI escapes, invalid UTF-8 — which is why payloads are base64. It has to
be readable with a pipe and a hex dump when a sandbox refuses a command at 2 a.m.
The cost is a schema written twice (Go and Rust), paid for by this document and
by the shared shapes below. Protobuf would remove the duplication and add a
`protoc` toolchain to every contributor's machine and to CI; for ~10 messages on
a private boundary, that price is not justified.

## 3. Messages

One `Frame` per message: `{"type": "...", "<payload>": {...}}`, with exactly one
payload set.

| `type` | payload | direction |
|---|---|---|
| `hello` | `protocol_major`, `protocol_minor`, `client_version`, `profile`, `capability_sid`, `deny_read` | runtime → sidecar |
| `hello_ack` | `protocol_major`, `protocol_minor`, `server_version`, `level`, `capabilities`, `degraded_reasons` | sidecar → runtime |
| `run` | `run_id`, `command`, `shell`, `work_dir`, `env`, `allow_network`, `timeout_ms`, `max_output_bytes`, `input` (1.2), `writable` (1.3), `unconfined` (1.4) | runtime → sidecar |
| `chunk` | `run_id`, `stream` (`stdout`/`stderr`), `data` (base64) | sidecar → runtime |
| `exit` | `run_id`, `exit_code`, `duration_ms`, `timed_out`, `truncated`, `stdout_bytes`, `stderr_bytes`, `violations` | sidecar → runtime |
| `cancel` | `run_id` | runtime → sidecar |
| `stdin` (1.2) | `run_id`, `data` (base64) | runtime → sidecar |
| `close_stdin` (1.2) | `run_id` | runtime → sidecar |
| `error` | `code`, `message` | either |

`level` is what the sidecar can **actually enforce on this host**, never what the
runtime asked for: `full` (everything), `degraded` (a subset, with every missing
capability named in `degraded_reasons`), `none` (nothing — the runtime must
refuse to run).

`profile` chooses the Windows identity ([ADR-0002](adr/0002-windows-execution-profiles.md)):
`strict` (empty means this) or `project`. It is created between `hello` and
`hello_ack`, so `level` describes what exists. `deny_read` names what `project` refuses
a command: reading it and, from 23.8l, changing it (writing, adding, deleting, renaming). The refusal is a deny ACE on
`capability_sid`, which the client keeps, on the path, and a second on the folder above it, on that folder alone,
refusing the removal of what it holds; the second is left out where the person may not change that folder's rights. A
named path that exists and cannot be protected makes `level` `none`. A run whose working directory is inside one ends
with `spawn_failed`. The entries outlive the session on purpose; `seshat-sandboxd unprotect <capability-sid> <path>...`
takes them back, with no session needed, so it works after a crash. `seshat-sandboxd protect <capability-sid> <path>...`
writes them ahead of a session: a first protection, and the first one over an earlier version's, walks every file below
the path (7 s for 50 000 files, measured, then 11 ms when already done), and the handshake is bounded. Under `project`,
temporary files and tool caches are redirected to `LocalLow\Seshat\sandbox` (`pip`'s cache named too, 23.7), and Git Bash runs from a
private copy kept there, because it cannot start from its install while another Git Bash runs. That copy holds Git too
(23.7), put first on `PATH`, so that the shell Git starts is the copy's. Git is told through `GIT_CONFIG_COUNT` to take
its TLS from OpenSSL, Windows' own giving nothing to this identity, and, in a confined command, to use no credential
helper; a command let out keeps the helpers. Cargo is pointed at the person's `.cargo`, when there is one, offline:
commands read it and cannot write it.

**Folders, with no session (23.1, 23.2).** `seshat-sandboxd check <folder>` prints
`{"state":"ready","prepared":true|false}`, or `needs_repair` or `refused` with a `reason`, and writes nothing. It
refuses (23.6, Windows) a folder on a volume that keeps no rights on files, such as exFAT, FAT or some shares.
`prepare <folder>` marks the folder and all it holds, and prints `{"state":"prepared","entry":true|false}`, `entry`
(23.6) saying that marking needed an entry giving the account full control of the folder, which it did not have of its
own; a session's `run` marks a folder only when it is not marked, so that no command waits for that walk. Marking
(23.11, Windows) first gives the medium label to each program file (`.exe`, `.com`, `.scr`) that has no label, so that
it still runs at the person's level and no command writes it; nothing is raised in a folder marked already, where a
program may be a command's, nor through a link. `prepare-alone` (23.10) does the same for the folder's own files and
never marks a program. `repair <folder>` (Windows) adds
one entry giving the account full control of a folder that `needs_repair`, by starting Windows' `icacls` through the
administrator prompt, and prints `{"state":"repaired"}` or `{"state":"declined"}`; nothing of the sidecar runs
elevated. `unrepair <folder>` marks the folder as it was found and removes that entry. A failure ends the command with
1 and says why on its error output.

`release <folder> [--entry] [<kept>...]` (23.4) takes the mark off the folder and off everything in it, what commands
made there included (the medium labels of 23.11 too), without following links, and prints `{"state":"released"}`; a `kept` folder inside it keeps its
mark. With `--entry` (23.6) it also removes the account's entry that `prepare` said it added, having first completed,
in the folder and the kept ones, a guard an earlier version wrote (23.8m), as `unrepair` does. A folder that is not
there is released. On Linux nothing is marked, so nothing is done.

**A browser on pipes (23.8h, Windows).** `pipes <browser> <argument>...` starts a Chromium browser that speaks the
DevTools protocol over this command's standard input (what the browser reads) and output (what it writes), so that it
listens on no port: the browser is given `--remote-debugging-io-pipes=<read>,<write>`, the values of those two handles,
which it inherits; its own standard input and output lead nowhere, and its errors are the caller's. The browser and all
it starts are in a job that ends with this command, and the command ends with the browser's exit code. Nothing is
confined: it is the host's own browser. On Linux a shell gives a browser its pipes, and there is no such command.

**Tools' caches (Linux, 23.8d).** For a confined `run` of a `project` session, the sidecar sets `npm_config_cache`,
`PIP_CACHE_DIR`, `UV_CACHE_DIR`, `GOCACHE` and `GOPATH` (and drops `GOMODCACHE`) to folders under
`$XDG_CACHE_HOME/seshat-sandboxd-cache`, else `~/.cache/seshat-sandboxd-cache`, both read from its own environment. It
makes that folder (0700) and adds it to what the run writes. Not done where it cannot be made, or is, holds or is
inside a folder kept unreadable. Nothing changes for `strict` or a command let out. Windows `project` points its own
caches into the sandbox's folders (23.7).

**What runs later (23.6).** In `work_dir` and in each `writable` folder, some files act outside the sandbox once a
command has ended: `.git/hooks`, `.git/config`, `SESHAT.md`, `.seshat/instructions.md`, and `.git` itself where it is a
file (a worktree, a submodule). A confined `run` does not change them. Windows `project`: before the command, those that
are there are refused to the capability identifier ([spike](spike-windows-guarded-files.md)), which stays written, with
an *owner rights* entry after the refusal that leaves the owner reading and changing the rights, as owning does (23.8m:
the commands are refused that by the entry before, and the person never loses the right to take the guard back);
`unguard <capability-sid> <folder>...` takes it back, with no session. Linux `project`, and on both a file that is not
there: the sidecar keeps what was and, when the command and all it started have ended, puts it back; what the command
wrote is moved beside it under a name ending in `.seshat-refused`, and `violations` says each thing done. What the
person's own programs write there while a command runs is put back too on Linux, and kept the same way. Linux
commands running at once in a folder, in whatever sessions, share what was there when the first of them started (written
down in `$XDG_RUNTIME_DIR/seshat-sandboxd`, else `~/.local/state`, out of a command's reach), so that none takes
another's change for what was. A run whose sidecar is killed puts nothing back. In a repository
the command creates, only the hooks Git would run are moved aside. Not covered: the hooks of a repository created in a
subfolder, a folder `core.hooksPath` names, `.git/modules`. A command let out (`unconfined`) is not held.

**Accepted (23.6b).** `seshat-sandboxd accept <file>` reads on its input what a guarded file now holds, written for the
person by the runtime; `accept <file> --gone` says it was removed. A command that ends puts a file back to what was
accepted since it started (on Linux, since the first of the commands running there did), else to what was: what a
command writes over an accepted file is still undone. It is written down in `%LOCALAPPDATA%\Seshat\sandboxd` (Windows,
above a command's integrity), `$XDG_RUNTIME_DIR/seshat-sandboxd` or `~/.local/state/seshat-sandboxd` (Linux); a run
that may write there reads none of it. An older sidecar fails the command.

**Writable folders (1.3).** A `run` may name in `writable` folders the command writes besides `work_dir`, each an
absolute folder. One that is, holds or is inside a folder the session keeps unreadable ends the run with `spawn_failed`,
as does one that is not there. Linux adds write rules for that run alone. Windows `project` marks each one that is not
marked, so the mark stays after the run until `release`; `strict` refuses the field's use. A client sends `writable`
only to a 1.3 sidecar: an older one refuses the field.

**Let out (1.4).** A `run` with `unconfined: true` writes wherever the person can; `writable` is not looked at, and no
folder is marked for it. What the session keeps unreadable stays refused to it and to what it starts. Windows
`project`: the same restricting identifiers at the person's integrity, on their desktop, with the environment as sent and
the programs as installed, in the same job. Such a command may change the rights of the person's folders, a refusal
included (measured, [spike](spike-windows-outside-confinement.md)): when it has ended, a refusal it took off a named
folder is written again and the `exit` frame's `violations` says so. Linux `project` (23.8e): it neither reads nor
writes what the session keeps unreadable. Where a command can have mounts of its own (tried once per session), it reads
and writes everything else, each refused path covered by a mount before the rules; where it cannot, it reads and writes
what holds nothing refused, makes nothing directly in a folder that holds a refused one, and `violations` says so when
it fails. A working directory inside a refused folder ends the run with `spawn_failed`. `strict` ends such a run with
`spawn_failed`. A client sends it only to a 1.4 sidecar.

**Input (1.2).** A `run` with `input: true` gets a pipe as its stdin instead of the null
device, in both identities and with the same handle list (the write end stays in the
sidecar, never inheritable). The runtime feeds it with `stdin` frames (at most 1 MiB
decoded each), written in order, and ends it with `close_stdin`; the end of the run ends
it too. This is what keeps a process alive and spoken to, such as a language server: a
`run` with input and a long `timeout_ms`. `input` is absent or `false` in 1.1 and means
the null device; a 1.1 sidecar refuses the field (unknown fields are refused), so a
client checks the minor of `hello_ack` before sending it. Frames the runtime sends
during a run are read after every output event, not only when the command pauses, so a
command that never stops writing cannot starve its own `cancel` or its input. While a run
is in flight, a second `run` is answered with `error` `busy`, and `stdin` or
`close_stdin` naming another run, or a run without input, with `error` `no_input`;
outside a run, either is `idle_stdin`. None of these stops the run in flight.

Arrays are always encoded, never `null`: `"shell":[]`, not `"shell":null`. An
empty list and an absent one must not be two different shapes.

## 4. Invariants

1. **Fails closed.** If the binary is missing, the handshake fails, the major
   version differs, or `level` is `none`, the runtime refuses to execute. There
   is no fallback to the host path: an operator who asked for a sandbox and got
   none sees an error, not a command that quietly ran unconfined.
2. **One run at a time, one `run_id` per session.** Interleaving commands would
   make a violation report ambiguous about which command caused it.
3. **No environment inheritance.** The sidecar clears its own environment and
   builds the child's from `env` alone. A variable the runtime did not name — an
   API key, a proxy credential, `AWS_*` — cannot reach a model-issued command.
   One variable is added, and the reason is measured rather than chosen: on
   Windows the block also carries `LOCALAPPDATA`, because `CreateProcessW`
   inside an AppContainer fails with error 203 without it — the kernel derives
   the container's per-package profile path from that variable. It is a
   directory name the identity cannot write to, never a credential, and a value
   the client sends wins over the synthesised one.
4. **Truncation is announced.** `max_output_bytes` cuts the stream but `exit`
   carries the real byte counts and `truncated: true`, so the model can be told
   it is looking at part of the output.
5. **Killing kills the tree.** A timeout or a `cancel` terminates the command and
   everything it started; the run does not end while a grandchild still holds a
   pipe. The client gone (the end of the sidecar's input, as when an app exits
   without ending its session) cancels a run in flight the same way, and the
   sidecar then exits: a live command such as a language server must not outlive
   both sides.
6. **Violations are reported.** What the sidecar refuses or undoes itself is in
   `violations`. A sandbox that only says "no" turns every diagnosis into
   a guess.

## 5. Known gaps (phase 0)

- **On Windows, filesystem and network confinement are enforced.** Every
  command starts with `CreateProcessW` inside an AppContainer whose package SID
  is granted the run's workdir and nothing else: a write outside it is refused
  by the system, `%TEMP%` is refused, and the identity carries no capability, so
  there is no network. `level` stays `degraded` because three limits were
  measured, not assumed: the leading directories of a workdir cannot be `stat`ed
  (`git init` fails), a toolchain installed under the user profile is not
  readable, and `%TEMP%` is not writable. A profile that cannot be created makes
  the session `none`, and the runtime refuses to execute.
- **Linux and macOS** report `degraded` with no filesystem or network
  confinement yet; macOS has no backend and will report `none` rather than
  pretend.
- **stdin is not part of the protocol.** A `RunRequest` carrying stdin is refused
  by the Go side rather than run without the input it expects.
- **macOS** has no backend; it will report `none` rather than pretend.
- **A refusal of the system is never in `violations`, and that is a
  measurement rather than a placeholder** (it carries only what the sidecar puts
  back itself, 1.4 and 23.6). The refusal happens in the kernel, between the command
  and the file it asked for, so nothing in the sidecar's own process observes
  it: the command sees an error, and that error reaches the runtime as its
  stderr and exit code. What the operating system records instead is an audit
  event, and none of it is reachable without elevation on this machine —
  `auditpol /get /category:"Object Access"` fails with `A required privilege is
  not held by the client` (0x522), the Security log answers `Access is denied`,
  and the one channel that *is* readable, `AppModel-Runtime/Admin`, records
  containers being created and destroyed, not per-path refusals. Reporting a
  violation therefore needs an administrator to enable failure auditing and a
  SACL on the path, which is a machine setting a sandbox must not grant itself.
  For those refusals invariant 6 stays a promise the backends do not keep, and
  this document says so instead of guessing from stderr.
- **The Windows tree kill is a job object.** The child is created suspended,
  placed in a job whose only limit is `KILL_ON_JOB_CLOSE`, and resumed once it is
  a member, so nothing it starts can start before the assignment and nothing it
  starts can leave the job. `cancel` and a deadline call `TerminateJobObject`,
  and closing the job when a run ends ends whatever the command left running —
  the case `taskkill /T` never covered, because it only ran on a kill and always
  raced what the command was still starting. A test measures it: a detached
  grandchild proves it ran, and the file it would have written four seconds
  later never appears. `job_object` is claimed in `capabilities` for that
  reason; it means tree containment, not CPU or memory limits, which no backend
  applies yet.

## 6. Versioning

`sandboxdProtocolMajor` moves when an old peer would **misread** a frame;
`sandboxdProtocolMinor` moves when a message or field is added and an old peer
would merely reject it. A major mismatch ends the handshake with
`protocol_mismatch`. The compatibility comment lives here, in the repository —
not in a wiki that drifts.
