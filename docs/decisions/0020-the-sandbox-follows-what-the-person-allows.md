# 0020 — The sandbox follows what the person allows, and never leaves them stuck

- **Status:** accepted (2026-11-28, by the owner, with the six answers of
  [phase 23](../roadmap/phase-23-sandbox.md), section 7). Amended the same day: decision 7 below.
- **Applies to:** `sidecars/seshat-sandboxd`, `crates/seshat-sandbox`, `seshat-tools` (the file tools and the shells),
  `seshat-host`, `apps/seshat-studio`. Steps in [phase 23](../roadmap/phase-23-sandbox.md).
- **Follows:** [ADR 0010](0010-sandbox-sidecar-here-and-on.md), [ADR 0015](0015-linux-sandbox-landlock-and-seccomp.md)
  and the sidecar's [ADR-0002](../../sidecars/seshat-sandboxd/docs/adr/0002-windows-execution-profiles.md). **Changes**
  its rule 5 ("it never runs on the host instead") as said below.

## Context

On 2026-11-28 every command failed in the owner's own project: the folder belonged to another program's account, so the
sidecar could not prepare it. Nothing offered a way on but switching the sandbox off. Looking further, the sandbox and
the file tools do not follow one rule: the file tools stay in the project unless the agent asks for more
(`request_permissions`), while a command reads everything but the secret folders and can write nowhere else, whatever
the person approved.

## Decision

1. **One list of allowed places per conversation.** The project (or the conversation's folder) is in it from the
   start. A place is read only or read and write, for the turn or for the conversation. The file tools, the shells, the
   git tools, background jobs, language servers and sub-agents all follow that list.
2. **The person widens it, from a card.** Whatever needs a place outside the list asks for it: any folder on the
   machine may be asked for, except the secret ones.
3. **The secret folders are never granted.** The list the sandbox keeps unreadable stays refused to the file tools and
   to commands, whatever is allowed.
4. **Never stuck, never silently unconfined.** When a folder cannot be prepared, the person is told why and offered what
   can be done: repair it (with Windows' own administrator confirmation), run this one command without write
   confinement, or stop. **Nothing runs without confinement unless the person allows that command**: this replaces
   rule 5 of ADR-0002, whose purpose (no silent fallback) is kept.
5. **Confinement is not approval.** Approving a command says it may run; it does not widen what it may touch. Widening
   is its own question.
6. **The product says what it holds**, per system: what is confined, what stays open, and where a rule is only a guard.
7. **Two profiles on Windows, and the person chooses.** The sandbox under the person's own account is the default and
   is improved where it falls short. A reinforced one, with an account of its own and installed by an administrator, is
   offered in Settings (step 23.9).

## What it does not promise

- On Windows without an administrator's setup, a command's **reads** cannot be limited to a list: only named folders can
  be refused. The network stays open.
- The secret folders are refused to what the sandbox runs. A command the person lets out of write confinement runs as
  the person in all but that refusal, and a program written to defeat it could change the rights of the person's own
  files. Phase 23 measures this before offering it.
- A rule on the file tools or on a command line is not a sandbox.

## Consequences

- The sidecar's protocol carries the places a command may write (1.3), in terms every system has.
- The host owns the list of places and what was changed on the disk to honour it, so that all of it can be undone.
- Windows keeps its present identity unless the measurement of step 23.3 finds one that bounds writes per conversation
  without losing the refusal of the secret folders. Measured 2026-11-29: none was found
  ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-write-restricted.md)). There, a place opened for writing is
  open to every conversation's commands while it lasts, and the card says so.

## Alternatives considered

- **Run on the machine when the sandbox fails**: simple, and it makes the sandbox worthless the day it matters.
- **A dedicated Windows account made by an administrator** (what Codex does in its elevated mode): it bounds writes and reads well, and can
  close the network, but asks for elevation before the first command and gives files an owner the person is not, which is
  how the folder above became unusable. Not chosen as the default; offered as the reinforced choice of decision 7,
  which must not repeat that fault.
- **A virtual machine or a container**: the strongest boundary, and the person's own tools are then not there.
