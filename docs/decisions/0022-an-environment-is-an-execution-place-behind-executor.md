# 0022 — An environment is an execution place behind `Executor`

- **Status:** accepted (2026-12-04, by the owner: Docker is enough for a trusted team's bypass, Linux first with Windows
  staying confined, the workspace mounted by default).
- **Applies to:** a new family of crates `env-*`, `seshat-host`, `crates/agent-sandbox`, `crates/tools-process`. Steps in
  [phase 31](../roadmap/phase-31-environments.md).
- **Follows:** [ADR 0010](0010-sandbox-sidecar-here-and-on.md), [ADR 0015](0015-linux-sandbox-landlock-and-seccomp.md),
  [ADR 0020](0020-the-sandbox-follows-what-the-person-allows.md). **Serves** [phase 29](../roadmap/phase-29-teams.md): a
  role's `place` (29.1) becomes something the host can resolve (29.2) and, for full access, an isolated place (29.7).

## Context

A role may work somewhere of its own: the host's folder, the confined place of phase 23, or later a container or a
virtual machine. Everything the agent runs already passes one seam, `seshat_tools_process::process::Executor`: the
shells, git, background jobs and checks. The phase 23 sandbox is one implementation of it, the host another. The host
holds one executor for every conversation, so a place of one's own per session does not exist yet.

## Decision

1. **An environment is an execution place, not a new way to run things.** It hands out an `Executor`; no tool changes to
   run in it. A new trait that also runs commands would split the tools in two and is not added.
2. **Backends execute, policy decides.** The permission modes and the danger guard stay where they are and apply before
   a command reaches any executor. A place never grants anything the person did not.
3. **One place per session, found by lookup.** The host's single executor becomes the default entry of a manager that
   returns the place of a session (a role's, the conversation's, the project's, then the host's default, most specific
   first). A session with no place of its own behaves exactly as before.
4. **The workspace is mounted by default.** The agent's folder is shared into the place, so the file tools, the git
   panel, the files panel and the board keep working on the host path. A sealed workspace (files only inside the place)
   needs a file system trait and is a later, optional mode.
5. **Report what is enforced, never what was asked.** A place says its isolation class (host, confined, container,
   micro-VM, remote) and, per limit (filesystem, network, processes, memory), whether it is enforced, advisory or
   unsupported. The gate that allows full access reads that report: it needs a class of at least container, no protected
   place mounted (the list of 27.1, the secret stores, the container socket), and a restricted network.
6. **Fail closed.** A place that was asked for and cannot start refuses the turn with the reason. Falling back to the
   host is the person's decision, as ADR 0020 says (4).
7. **Small traits and a capabilities report**, not one wide trait: a backend that cannot snapshot says so and the manager
   refuses the call with a typed error.
8. **Linux first.** Docker (through `bollard`) is the first isolated backend and the only one 29.7 needs. Windows stays
   confined; Docker inside WSL 2 is documented, not shipped. Micro-VMs (Microsandbox, Firecracker) and a remote place are
   later steps behind features, never in the default set.
9. **Crates.** A family `env`: `env-api` (types, traits, rules, a mock backend), `env-manager` (registry, lifecycle,
   placement), `env-confined` (today's host and confined places behind the traits), then `env-docker`, `env-microvm`,
   `env-remote` behind features. `agent-*`, `tools-*` and `web-*` do not depend on `env-*`; they only know `Executor`.

## What it does not promise

- A container shares the host's kernel. It is enough for the bypass of a trusted team, not for code that is not trusted;
  that needs a micro-VM, which comes later.
- A mounted workspace can be changed by a role with full access, `.git/hooks` included. The guard of 23.6 and 27.1
  bounds it; it is accepted for a trusted team.
- On Windows nothing here makes a command safer than phase 23 does today.

## Consequences

- E1 to E3 change no behaviour for anyone: types, today's two places behind them, then the lookup by session.
- `Role::place` can name an isolated place before one exists; it is refused with a clear message until then.
- The study this rests on, the clones read and the open questions are kept apart from the public roadmap.

## Alternatives considered

- **A manager of its own with its own run API**: it duplicates `Executor` and makes every tool choose between two ways.
- **A sealed workspace first**: the strongest cut, and it changes every file tool, the git panel and the board at once.
- **Docker only, with no abstraction**: quick, and the second backend would then rewrite the first.
- **Take a platform such as OpenSandbox or the iii sandbox as the base**: both run as services of their own; their ideas
  (lifecycle apart from the in-box agent, egress control) are kept, their code is not.
