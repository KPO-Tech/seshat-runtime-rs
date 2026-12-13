# 0015 — The Linux sandbox is Landlock and seccomp, applied by the sidecar to each command

- **Status:** accepted (2026-11-24): the owner asked to go ahead with the recommended option of
  [14.23c](../roadmap/phase-14-host.md#-1423-linux-support-for-seshat-studio-audited-2026-11-24-1423a-done).
- **Applies to:** `sidecars/seshat-sandboxd` (a Linux backend beside the Windows ones) and, for the platform gate,
  `seshat-host`'s `sandbox_supported()` and Studio's `start_sandbox`.
- **Follows:** [ADR 0010](0010-sandbox-sidecar-here-and-on.md) (the sidecar, on by default) and
  [ADR 0014](0014-linux-first-and-windows-supported.md) (Linux first). It replaces the sentence in the sidecar's
  comments that said Linux and macOS would get their isolation from a microVM backend (ADR 0003 of the Go repository).

## Context

On Linux the sidecar reported `level = none`, so the host refused it, and 14.23a switched the sandbox off there. A coding
agent runs commands; the first public platform cannot ship that unconfined. The choice was between a microVM (the
boundary ADR 0003 imagined: KVM, a guest image, networking, no GPU, and a heavy first start) and the kernel's own
unprivileged tools.

## Decision

The sidecar confines each command with **Landlock** (the filesystem) and **seccomp** (the network), both unprivileged,
inherited across `exec`, and present in the kernels of the distributions Studio targets (Landlock since 5.13, seccomp
long before). No microVM now; it stays possible later as a stronger, separate backend.

How it works:

1. The sidecar does not confine itself (it serves the protocol and must stay free). For each run it starts **itself**
   again as a helper, `seshat-sandboxd __confined <policy> <program> <args...>`. The helper applies the policy to its own
   process, then `exec`s the shell. No `pre_exec` is needed (the helper's `exec` is the standard library's safe
   `CommandExt::exec`), nor `unsafe` but for the mounts of the amendment below, and an error in the helper is an error,
   never a command that runs unconfined.
2. The policy is computed per run by the parent, from the session's profile and the run's `allow_network`:
   - **Writes:** the working directory, `/tmp`, `/var/tmp`, `/dev/shm` and the devices a shell needs (`/dev`, files
     only). Nowhere else.
   - **Reads, `project` profile:** everything except the `deny_read` paths. Landlock only adds permissions, so "all
     except `~/.ssh`" is built as the allowlist of every sibling along the path to each denied folder (computed at each
     run, so a folder created after the session started is readable).
   - **Reads, `strict` profile (and an empty one):** the system folders (`/usr`, `/bin`, `/sbin`, `/lib*`, `/etc`,
     `/opt`, `/proc`, `/sys`) and the working directory only; the network is always denied.
   - **Network:** when it is denied, a seccomp filter makes `socket()` fail with `EPERM` for `AF_INET`, `AF_INET6` and
     `AF_PACKET`, and refuses `io_uring` (which can create sockets by another road). It covers TCP, UDP and raw sockets
     on any kernel; Landlock's own TCP rules (kernel 6.7 and later) are not needed.
   - `PR_SET_NO_NEW_PRIVS` is set (Landlock and seccomp both require it), so a `setuid` program does not gain rights.
3. `detect()` tests, at the handshake, what this kernel really applies, and the level and capabilities come from that
   test, never from what was asked: no Landlock means `none` (the host refuses, as before), and the reasons say why.

## Amendment (2026-11-29, step 23.8b): a refused path inside a writable folder is hidden by a mount

The allowlist of point 2 keeps a denied path from the reads, not from the rule of a folder the command may write: a
folder refused inside the project, or under `/tmp`, was read and written by commands. Landlock cannot take a path back
out of an allowed folder, so for those paths alone the helper first makes a mount namespace of its own (inside a user
namespace when it is not root, the person mapped to themselves), holds in place the folders above each refused path,
covers it with an empty read-only folder or file with no rights, enters the working directory again, and, as root, gives
up `CAP_SYS_ADMIN` and `CAP_DAC_READ_SEARCH`. Landlock is applied after, and forbids any further mount. The calls are
`libc`'s, each in an `unsafe` block with its argument (`hide.rs`): no new dependency and no outside program.

Where the system refuses the namespace (Ubuntu 24.04's default for programs with no AppArmor profile, many
containers), such a command does not run and says why; a command with nothing to hide is not concerned. The design and
its limits are in [step 23.8b](../roadmap/phase-23-sandbox.md#238b-design).

## What it does not do (reported as `degraded` reasons)

- **Local sockets stay open.** A command can connect to a Unix socket it can name, such as the docker daemon's or the
  desktop's D-Bus. Landlock controls this only from its ABI 9 (kernel 6.15); the backend will use it when it is there.
  Until then the level is `degraded`, not `full`, and `require_full` refuses the sandbox on Linux.
- **Only paths are confined, not the machine.** The command still sees the same processes, users and `/proc`; it is
  not a container.
- **A denied path must exist to be left out;** a path that does not exist is skipped, as on Windows.

## Consequences

- The Linux build can turn the sandbox on by default again, with the honest level `degraded` and its reasons shown in
  Settings. `sandbox_supported()` becomes true on Linux, and Studio asks the sidecar (`seshat-sandboxd probe`) before
  enabling it, so a kernel without Landlock leaves the sandbox off with a message instead of refusing every turn.
- The sidecar gains two dependencies in its own lock file: `landlock` (the kernel interface, with ABI negotiation) and
  `seccompiler` (building the filter); both are small, Apache-2.0 or MIT, and their `unsafe` is theirs.
- Tests run the real binary over the protocol: a write outside the working directory is refused, a denied folder cannot
  be read, TCP and UDP connections fail without `allow_network` and work with it.
