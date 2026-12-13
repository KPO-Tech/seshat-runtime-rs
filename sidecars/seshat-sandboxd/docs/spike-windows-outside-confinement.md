# Spike — what stays refused to a command let out of write confinement?

Step 23.5 of [phase 23](../../../docs/roadmap/phase-23-sandbox.md), measured 2026-11-29. This note records the
measurement.

## The question

A command that cannot work confined may be let out, for one run, when the person approves it. It must still not read the
folders kept unreadable. The candidate identity is the `project` token **left at the person's integrity**, with no private
desktop and no redirected folder: the deny entries name an identifier the token still carries.

## Method

A copy of the sidecar with one added test, outside the repository. A secret folder in the profile, protected as the
product does; the same steps under the candidate and under the product's confined identity. Windows 11 Home 26200, a
normal account, not elevated; Git for Windows 2.54, Node 24.16. All folders were removed afterwards.

## Results

| | Let out (candidate) | Confined (today) |
|---|---|---|
| Writes outside the project, in the profile and on a data volume | yes | no |
| The person's own `TEMP` and npm cache | yes | no (redirected) |
| `git`, `node`, Git's global settings | yes | yes |
| The installed Git Bash starts | yes | no (the private copy is used) |
| The secret read by `type`, `findstr /s`, `copy`, PowerShell, Node, a child process | **refused** | refused |
| The secret folder renamed, then read | renamed, **read refused** | rename refused |
| `icacls <secret> /remove:d <identifier>` | changed nothing | changed nothing |
| `icacls <folder above> /reset /t`, then read | **read** | refused |
| A process created through WMI reads the secret | no | no (WMI itself is refused) |
| A process started through the shell's automation object reads it | no | no |

## What it means

- **The refusal holds against what the command, and what it starts, reads.** An ordinary command does not reach the
  secret folders by accident.
- **It does not hold against a command written to get around it.** The person owns the folders, so a command that may
  write anywhere may change their rights: resetting a folder above took the entry off, and the file was read. This is
  what ADR 0020 foresaw, now measured. The sidecar writes the entry again when a session starts, and, from 23.5, after
  each command let out.
- The confined identity held on every line.

## What this does not prove

- That nothing else gets round it. `takeown`, a scheduled task, a service, the memory of another of the person's
  processes were not tried. WMI answered "created" to the candidate and the file was not read; why was not looked into.
- Why `icacls /remove:d` changed nothing (it reported no file processed). It is not a protection: other tools change
  rights.
- The table is Windows. Linux is measured by the sidecar's own test
  (`a_command_let_out_writes_anywhere_and_is_still_refused_the_kept_folders`, WSL, kernel 6.6): reading, listing through
  a shell, copying, moving, linking and moving the folder all fail to give the content, and the file stays; a file the
  command makes directly in a folder that holds a refused one is written and cannot be read back by it. What a local
  service would do for a command (the same gap a confined one has before Linux 6.15) was not tried.

## Added 2026-11-30

- **Linux changed with step 23.8e**: a command let out now neither reads nor writes a refused path, and where it can
  have mounts of its own it reads what it makes anywhere else. The sentence above about a file it cannot read back holds
  only where mounts are refused, and the file is then not made at all.
- **Windows, writes: not measured above, and not refused.** Through the built sidecar, `cmd.exe`, a throwaway folder
  named in `deny_read`: let out, a command **overwrote a file in it and added one**; `type` was refused, and `del` and
  `move` left the files where they were (other ways to delete or move them were not tried). Confined, every file stayed
  as it was. The refusal written on a folder denied reading its data only; what kept a confined command from writing
  there was its confinement, which a refused folder inside the project does not stop.
- **Since step 23.8l** the refusal denies the changes too, on the path and, for the removal of what it holds, on the
  folder above. Measured with 20 ways to change a refused file or folder, confined and let out: none does. A command
  written to get around it still can, as the table above says for reads: by resetting rights from higher, or by
  renaming a folder higher than the one above and writing a new one at the same place.
