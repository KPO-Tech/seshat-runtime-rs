# Spike — can a confined command be kept from what runs later?

Step 23.6 of [phase 23](../../../docs/roadmap/phase-23-sandbox.md), measured 2026-11-29. This note records the
measurement.

## The question

A folder opened to a confined command holds files that run later, outside any sandbox: Git's hooks and its
configuration (which can name a program), and Seshat's instruction files, which steer the next turns. Can the `project`
identity be kept from changing them, while Git still works?

## Method

A copy of the sidecar with one added test, outside the repository: throwaway repositories on a data volume and in the
profile, marked as the product does, then guarded. Windows 11 Home 26200, a normal account, not elevated; Git for
Windows 2.54. All folders were removed afterwards.

**The guard**: an entry denying the refusal identifier every right that changes an object or who may (write, append,
attributes, delete, delete of a child, change of rights and owner), on `.git/hooks` (inherited), `.git/config` and
`SESHAT.md`; on each folder above them up to the project's, the same for removal and rights only; and with each, an
*owner rights* entry that leaves the owner reading the rights alone.

## Results

**A first form, without the owner rights entry and without the project's folder**, was got round: `icacls /reset` on the
file or on `.git` wrote the configuration (owning an object gives the right to change its rights), and `SESHAT.md` was
deleted through the project's folder and made again.

**The full guard held on both volumes against all 24 attempts**: writing a new hook or over one; appending to,
deleting, renaming, moving a file over the configuration; renaming or removing `.git/hooks` or `.git`; removing the
entry, granting itself, resetting the rights of the file, of `.git`, of the folder or of everything; taking ownership;
a hard link; Node; PowerShell's `Remove-Item` and `Set-Acl`; `git config core.hooksPath`; deleting `SESHAT.md` and
making it again.

The person still writes, renames and runs `git config` in the folder. **Their `git config` replaces the file, and the
new one is open until it is guarded again**: the guard is applied before each command.

**Git, under the guard, in the bash the sandbox gives:**

| Works | Stopped, because it writes `.git/config` |
|---|---|
| status, log, diff, add, commit, switch, merge, stash, tag, reset, restore, rebase, gc, fetch, pull, push, worktree add, clone and init inside | `git config`, `git remote add`, `git branch -m` |

`git push -u` and switching to a remote branch ended with success in that shell: the configuration is guarded against
every write, so what they would record in it is not written.

## Also seen, for step 23.7

Started from `cmd`, `git fetch`, `push`, `pull`, `clone` and `submodule` to a repository on the disk stop, guarded or
not: the `sh.exe` Git starts cannot start in the sandbox. The private copy the bash tool uses does not have this.

## Added 2026-11-30 (23.8m): the owner entry took too much

An owner entry leaving **reading alone** takes from the person what owning gives. Where their right to change rights
comes from marking's entry alone (a data volume), switching the sandbox off removed that entry and then nothing could
take the guard back: the folder could no longer be prepared. Both kinds of folders were tried here, never switched off.
The entry now leaves **reading and changing** the rights. The refusal before it still refuses a command both: the
attempts of the sidecar's guard test, nine of them through the rights (granting, removing, resetting, taking ownership,
on an object, on a folder above and on an existing hook), hold in the profile and on a folder the account may only
modify.

## What this does not prove

- That nothing gets round it. A repository the command creates has its own hooks, which no guard covers; neither is a
  folder `core.hooksPath` already names, nor a submodule's (`.git/modules`).
- A guarded file that is not there can be created: the sidecar moves it aside after the command.
- The product also guards a `.git` that is a file (a worktree, a submodule), which names where the hooks are; the
  spike did not, and the sidecar's test does.
- Windows only. Linux's rules cannot take a file out of a folder opened for writing: there the sidecar puts the files
  back after the command.
