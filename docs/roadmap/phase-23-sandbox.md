# Phase 23 — A sandbox that always works, and follows what the person allows

Status: **confirmed by the owner (2026-11-28); 23.1 to 23.7 done; 23.8 (the standing check, passing on Windows and Linux) done with 23.8b, 23.8c and 23.8d; 23.8e, 23.8f, 23.8g, 23.8h (with a limit on Windows), 23.8i, 23.8j, 23.8k, 23.8l, 23.8m, 23.8n and 23.10 done; 23.9 begun (measured
without an administrator, 2026-11-30; the trial with a throwaway account waits for the owner).** Asked by the owner after commands became impossible in their own
project. Decision: [ADR 0020](../decisions/0020-the-sandbox-follows-what-the-person-allows.md). Taken one step at a
time (`AGENTS.md`).

## 1. What the owner asks

- The sandbox **must work**: in any project, whatever made its folder.
- It must be **fast**.
- It must have **what the work needs**: the person's approval widens what the agent reaches, anywhere, for files and
  commands alike; the project is the default, not a wall.
- The **secret folders stay refused**.

## 2. Where it stands (read in the code, or measured, 2026-11-28)

| Fact | How known |
|---|---|
| Windows (`project` profile): a command runs as the person with a restricted token at low integrity; it writes only where the folder is labelled low, reads everything but the refused folders, and has the network | `sidecars/seshat-sandboxd/src/project.rs`, ADR-0002 |
| Preparing a folder needs the right to change its rights: a folder owned by another account stops every command | seen in the owner's project; 14.25 improved the message only |
| Each sidecar session labels the folder again: **6.3, 5.9 and 7.0 s for 50,000 files**, already labelled or not; reading the label takes **0.02 s**. The owner's project holds 159,909 files (about 20 s, extrapolated) | measured, throwaway folder |
| A session starts for the shells, and one for each background job and language server | `crates/seshat-host/src/sandbox.rs` |
| That preparation counts against the command's time limit | `exec.rs`: the clock starts before the process is made |
| **One command at a time for the whole app**: every conversation's foreground commands and git tools share one sidecar session | `turn.rs` hands one executor to every turn; `Sandbox::run` holds its session |
| The label and the owner's grant stay after the sandbox is switched off; any low-integrity program can then write there | `grant` has no undo; only the refusals are taken back |
| File tools: the project only, plus places the person grants when the agent asks (`request_permissions`); the shells ignore those grants | `permissions_tool.rs` |
| A command can write the project's `.git/hooks` and `.git/config`, which the person's own git later runs outside any sandbox | follows from "the workdir is writable"; not tried |
| `TEMP`, `APPDATA`, `LOCALAPPDATA` and the npm, Go and Cargo caches are redirected to the sandbox's own folders: a tool finds neither its settings nor the person's cache there | `with_scratch`; the cost per tool is not measured |
| Network: `allow_network` is applied on Linux only | `confinement.rs` |

## 3. What it must do

**Places.** A conversation has a list of places: `{path, access: read | write, lasts: turn | conversation, why}`. The
project (or the conversation's folder, or the worktree it entered) is in it. Sub-agents and workflow steps use their
parent's list. A refused folder, or a place that holds one, is never added. A drive and the person's profile are never
added whole (`too_wide`).

**Asking.** One card, for every road to a place outside the list:

- a file tool that needs one **raises the card itself** (today the model has to think of asking);
- before or after a command, the model asks with `request_permissions`, which then covers the shells;
- the shell's description lists the places it may write, so that the model asks rather than retries.

The card shows the exact path, read or write, the reason, and: *This turn* · *This conversation* · *No*.

**Out of confinement.** A command that cannot work confined (it writes system folders, opens a window, needs a tool's
real settings) may be asked to run without write confinement: the model says why, the card shows the whole command, and
the answer holds for that run only. The refused folders stay refused (step 23.5 proves it first).

**When it cannot confine.** A folder whose rights the person may not change, a volume that holds no rights (exFAT, some
network shares: read from how Windows works, to be tried), a missing sidecar. The person sees why, and: **Repair**
(Windows only, when it can help) · *Run this command without confinement* · *Stop*.

**Repair.** The sidecar gains `repair <folder>`, started with Windows' administrator confirmation: it adds one entry to
the folder's rights giving the person's account full control, inherited by what it holds. It changes no owner and
removes nothing, so the program that made the folder keeps its access. `unrepair` takes it back. A drive, the profile
and the system folders are refused. To be tried with the owner, who must confirm the administrator prompt.

**Speed.** A folder is prepared only when it is not (read first: 0.02 s), once for all sessions; the preparation is
shown in Studio and does not count against a command; commands run side by side in a bounded set of sessions, one of
which is started when a conversation opens. Targets, to be measured at 23.2: a command on a prepared folder starts
within 100 ms of the host's own; two conversations never wait on each other below the bound.

**What runs later.** Inside a writable place, `.git/hooks`, `.git/config` and Seshat's own project files are written
only after the card. Which git commands this stops is measured before it is switched on.

**No trace left.** The host records every folder it prepared and every entry it added. A grant that ends removes its
mark; switching the sandbox off removes all of them, as it does the refusals; Settings lists them.

**Saying so.** Settings shows, per project, whether commands can run there and why not. Every refusal names its cause
and what to do, to the person and to the model.

## 4. The Windows boundary: what a measurement has to settle

The present identity marks a folder "low", and the mark is **the folder's, not the conversation's**: while it is there,
every confined command of every conversation may write it. Codex avoids this with a *write-restricted* token carrying
one identifier per writable folder. Our spike of 2026-11-02 could not start such a token (`0xC0000142`), without the
default rights Codex sets on it and before our commands had a desktop of their own. There is a second doubt: such a
token is not checked on reads, so the present refusal of the secret folders, which relies on it, may not hold.

**Step 23.3** measures both. Adopt it only if: a Vite project is made, installed, built and served; Git Bash runs beside
another; a write outside the list fails; a refused folder cannot be read; two conversations cannot write each other's
places. Otherwise keep the present identity, remove marks as grants end, and **say in the card that a place opened for
writing is open to every conversation's commands while it lasts**.

**Measured 2026-11-29** ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-write-restricted.md)): no identity
tried holds all five. The write-restricted token starts now and keeps conversations apart, but reads a refused folder,
stops Git Bash and fails `npm install`. A narrower form of ours keeps the rest and does not separate. **Windows keeps
the present identity**, with the card's warning and the removal of marks (23.4).

Linux needs none of this: Landlock rules are made for each run, from the list, with no mark on the disk.

## 5. Protocol (sketch)

```
run { ..., writable: ["D:\\work\\other"], unconfined: false }      // writable: 1.3; unconfined: 1.4
seshat-sandboxd check  <folder>          // ready | needs preparing | needs repair (owner) | cannot confine (why)
seshat-sandboxd prepare <folder>... / release <folder>...
seshat-sandboxd repair <folder> / unrepair <folder>                // elevated, Windows
```

A client sends `writable` only to a 1.3 sidecar; the working folder stays writable as today. In the host, `Places`
(per conversation) replaces the grants of `FileStates` as the one source both the file tools and the shells read.

## 23.1 design

**The sidecar** gains commands that need no session, each answering one line of JSON on its output.

```
seshat-sandboxd check <folder>      {"state": "ready" | "needs_repair" | "refused", "reason": "..."}
seshat-sandboxd repair <folder>     {"state": "repaired" | "declined"}            // Windows asks the person
seshat-sandboxd unrepair <folder>   {"state": "undone"}
```

- `check` writes nothing: it opens the folder asking for the right to change its label, then its rights; either one lets
  the grant work. `refused` is a folder that is not there, is no folder, or is too wide (a drive, the profile). On Linux a
  folder that is there is `ready`: Landlock marks nothing.
- `repair` (Windows) runs **nothing of the sidecar elevated**: the sidecar lives in a folder the person can write, so an
  elevated copy of it would be whatever last replaced it. It starts Windows' own `icacls`, from the system folder,
  through the administrator prompt, waits, and says `declined` when the person refuses.
- Before that it refuses: a path that is not an existing folder, or goes through a link or a junction; a drive; the
  system's folders (`Windows`, `Program Files`, `ProgramData`) and what they hold; the folder of all profiles, and a
  profile itself. It holds the folder open, so that it cannot be swapped while the person answers, and adds **one
  entry**: full control to the person's account, inherited by what the folder holds. No owner changes; nothing is
  removed.
- `unrepair` marks the folder as it was found (medium) and removes the account's entry. It needs no administrator.

**The host** asks and keeps the record. `Host::sandbox_folder(project)` answers `None` when the sandbox is off, else the
sidecar's state and whether the folder was repaired; `sandbox_repair(project)` and `sandbox_unrepair(project)`;
`SandboxSettings::repaired` lists the folders repaired. A folder is named by its **project** only: the page cannot ask
for another path.

**Routes**: `GET /projects/{id}/sandbox` → `{"state": "off" | "ready" | "needs_repair" | "refused", "reason", "repaired"}`;
`POST /projects/{id}/sandbox/repair` → the new state, or `409` with `"kind": "declined"`;
`DELETE /projects/{id}/sandbox/repair`.

**Studio**: above the composer of a project's conversation and on the project's page, when commands cannot run there:
why, and **Repair**, which says beforehand that Windows will ask for an administrator. The project's page says a folder
was repaired, with **Undo**. The state is read when the page opens, after a repair and after a turn.

Not in this step: running a command without confinement (23.5); volumes that hold no rights (23.6).

## 23.2 design

**A folder is prepared once, outside any command, from the moment its project is opened.**

- The sidecar's `grant`, before a command, **does nothing when the folder is already marked** (read from its label:
  0.02 s instead of seconds per 50,000 files). `prepare <folder>` marks a folder and all it holds, and answers
  `{"state":"prepared"}`; `check` says `"prepared": true` for a marked folder.
- The host prepares in the background, and **every command waits for it** (and for nothing else), so the wait is never
  part of a command's time limit and can be cancelled. It starts when a project's conversation or page is opened
  (`POST /projects/{id}/sandbox/prepare`), after a repair, and at the latest with the folder's first command. One
  preparation per folder at a time.
- A folder the host once prepared to the end, and still marked, makes nobody wait: it is marked again in the
  background, once per run of the app, so that files **moved** into it since (which keep their old label) get the mark.
  A folder never prepared to the end is waited for. The record (`sandbox-prepared.json` in the data folder) also says what to unmark (23.6).
- A preparation that fails stops nothing: the command runs and gets the sidecar's own refusal (23.1).

**Commands side by side.** The one sidecar session every conversation shared becomes a set of sessions: a command takes a
free one or starts another, **four at most**; the fifth waits its turn, and can be cancelled meanwhile. One is started
with the app, as before. Background jobs and language servers keep sessions of their own.

**Said in Studio**: while a folder is being prepared, the notice says so and that one can write meanwhile; the repair
says that a large folder takes a while.

**Exit**, measured on a folder of 150,000 files with the real sidecar: once prepared, a command starts within 100 ms of
the same command on the machine; two commands that each wait two seconds end together; a command sent during the
preparation succeeds, with a time limit shorter than the preparation.

## 23.4 design

**One list, the one the file tools already keep.** The places of a conversation are the grants of its `FileStates`
(18.21): no second type. A turn's grants end with the turn (now at its end, not only at the next one's start); a
conversation's grants are kept while the app runs, as today, and end with the conversation. A workflow step's session
reads and writes the list of the run's conversation.

**Asking, from every road** (`seshat-tools`):

```rust
pub struct Needed { pub path: PathBuf, pub write: bool }
pub trait Access: Send + Sync {   // what a host does when a file tool needs a place no grant covers
    fn ask<'a>(&'a self, files: &'a FileStates, needed: &'a [Needed], ctx: &'a ToolContext)
        -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}
FileStates::with_access(Arc<dyn Access>)        // read_file, write_file, edit_file, apply_patch, list_dir, glob, grep
FileStates::never_whole(folders)                // a drive, and these folders or what holds them, are never granted
FileStates::sharing_grants(&other)              // the same list, its own memory of what was read
FileStates::writable_folders() -> Vec<PathBuf>  // the folders granted for writing, as commands are given them
```

A file tool asks for the exact path it needs (for a file not there yet, the nearest folder that is). A path in a folder
kept unreadable is refused without asking. One question at a time per conversation; what was denied is not asked again
before the next turn.

**Commands.** `ProcessCommand::writable(folders)` names the folders a command may write besides its own;
`Bash::with_writable` and `Git::with_writable` give the list, read when each command starts, background jobs included.
Only folders are given: a single file granted is the file tools' alone. Language servers and the project's checks keep
to the project. The shell's description says, when commands are confined, to ask before writing elsewhere.

**Protocol 1.3.** `run` gains `writable`: absolute folders. A client sends it only to a 1.3 sidecar and refuses the
command otherwise. Windows (`project`): each is marked when it is not; `strict` refuses the field. Linux: write rules
for the run. A writable folder that is, or holds, a folder kept unreadable ends the run with an error.

**Marks are taken back** (Windows). `seshat-sandboxd release <folder> [<kept>...]` removes the label from the folder
and from everything in it, what commands made there included, without following links; each kept folder inside it is
left with its mark. The grant of the account's own control that marking may have added stays until 23.6. The host:

- prepares a granted folder apart, as a project (23.2); the command waits for it. One that cannot be prepared is left
  out of the command, whose result says so;
- records in `sandbox-places.json` each folder it marks **because of a grant** (one that was not marked before), before
  marking it. A folder a command works in is never released;
- releases a recorded folder once no grant of any conversation covers it: at a turn's end, when a conversation is
  deleted, and when the sandbox starts (what a previous run left). Folders still needed inside it are kept.

**The card** is one, for the file tools and `request_permissions`: the exact paths, read or write, the reason, and
*Allow for this turn* · *Allow for this conversation* · *Deny*. For a write on Windows with the sandbox on, it adds:
*while this lasts, commands of every conversation can write there.*

## 23.5 design

**Measured first** ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-outside-confinement.md)): the `project`
token left at the person's integrity writes wherever they can, with their tools' settings, and still is refused the
secret folders, with what it starts. A command written to get around that can: it may change the rights of the person's
folders. The card says both.

**A tool of its own**, the host's: `run_outside_sandbox { command, reason, shell?, timeout_secs? }`.

- Offered to the main agent only, when commands run in a sandbox. Foreground only.
- The card comes **every time, in every mode**: the whole command, the reason, *Run it once* · *Deny*, and *It runs as
  you: it can change any file you can. The folders kept out of reach stay refused to it, but a command written to get
  around that could.* No approval comes before it (the card is the question); read-only and plan modes refuse the tool.
- A command denied is not asked again before the next turn. Nobody there (an automation): refused, nothing runs.
- It waits for no folder to be prepared, so it runs where the sandbox cannot work in the folder. With no sidecar
  running, nothing is offered: the refusal could not be kept.

**Library**: `ProcessCommand::unconfined()`, which an executor that confines honors and the host's own ignores.

**Protocol 1.4**: `run` gains `unconfined`. A client sends it only to a 1.4 sidecar. `strict` refuses it.

- Windows `project`: the same restricting identifiers, the person's integrity, desktop, folders and installed shell; the
  same job. When the command ends, a refusal it took off is written again and the `exit` frame's `violations` says so.
- Linux: the read rules of `project`, and write rights, without reading, everywhere.

**Unattended turns** ask nobody: an automation's turn refuses the access card too, instead of waiting for an answer
that cannot come (a fault of 23.4).

## 23.6 design

Three parts, in this order.

**a. What runs later.** The *guarded* files of a folder a command writes (its working folder and each folder given):
`.git/hooks`, `.git/config`, `SESHAT.md`, `.seshat/instructions.md`, and `.git` itself where it is a file (a worktree,
a submodule: it names where the hooks are).

- Windows `project` ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-guarded-files.md)): before each command
  the sidecar guards those that are there: entries on them and on the folders above, for the refusal identifier, with an
  *owner rights* entry. The person's own access is unchanged. `seshat-sandboxd unguard <identifier> <folder>...` takes
  them off.
- Linux: Landlock cannot take a file out of an opened folder. The sidecar keeps those files as they were and, when the
  command ends, puts back what it changed; what the command wrote is kept beside, under a name ending in
  `.seshat-refused`, and the run's `violations` says so. Commands running at once in a folder share what was there
  when the first of them started, so that none takes another's change for what was.
- On both: a guarded file that was not there and that the command made is moved aside the same way.
- The file tools, when commands run confined, ask before writing a guarded file, wherever it is, in every mode
  (`FileStates::guarding`, `fs::runs_later`): the access card names the file. A folder granted for writing does not
  cover it. For the file tools the guarded files are those of any folder, a submodule's under `.git/modules` included.
- A command that must change one (`git remote add`, `git config`) goes through `run_outside_sandbox`, which asks.

**b. No trace.** Switching the sandbox off, and each start of the app with it off, takes back what it wrote for every
folder it prepared: the mark, the guard, and the entry giving the account full control **where marking added it**
(`prepare` answers `"entry": true` then, and `release --entry` removes that entry alone). The refusals go as before. A
folder repaired by the person keeps its repair, which has its own undo. Settings lists the folders the sandbox has
marked.

**c. What marking cannot do.** `check` answers `refused` for a volume that holds no rights (exFAT, some network shares),
saying so and what to do. A confined command that fails on an access refusal makes its working folder be marked again
behind it, at most once in five minutes, and its result says to run it again: a file moved into a marked folder keeps
no mark until then.

## 23.6b design

A guarded file the sidecar watches is put back when the command ends, whoever wrote it: while a long command runs (a
background job, a language server), a write the person approved is undone with the rest. The owner chose
(2026-11-29) that the host tells the sidecar what they approved.

- `seshat-sandboxd accept <file>` reads on its input what the file now holds; `accept <file> --gone` says it was
  removed. The sidecar writes it down, with the time, where a confined command cannot write
  (`%LOCALAPPDATA%\Seshat\sandboxd`; on Linux `$XDG_RUNTIME_DIR/seshat-sandboxd`, else `~/.local/state`).
- A command that ends puts a file back to **what was accepted since it started**, else to what was. So an approved
  write stays, and what a command writes over it afterwards is still put back. Where the command could write that
  place, nothing accepted is read.
- `seshat-tools`: `Access::wrote(path, content)`, with a default that does nothing, called by the file tools once they
  have written or removed a file that runs later, where `FileStates::guarding`. The host answers it with `accept`,
  while commands are confined.
- It covers the file tools alone. What the person writes with their own editor, and what a command let out writes,
  cannot be told from a confined command's doing: put back when a watching command ends, and kept beside as before.

## 23.6c design

A confined command reads the system's credential store (23.7's measure), where Studio keeps the keys a person types.
No identity refuses it the store, so the store is made to hold nothing it can use.

- Each value is **sealed** before it is kept (ChaCha20-Poly1305, the name of the key bound to it), with a key of 32
  random bytes in `secrets.key`, in the data folder. The library is `ring`, already built for TLS.
- `secrets.key` is **always** refused to commands and to the file tools, whatever the person's list of protected
  folders holds: the host adds its own secret files to what is refused.
- Values kept before are sealed **once**, when the key is first made, from the names the host knows
  (`Host::secret_names`), before it serves anything; until all are, the key is not put in place and the next start
  goes on. Afterwards a value that is not sealed, or does not open under its name, is **ignored** and said: a command
  that writes the store cannot give the app a key of its own, nor move one under another name. It can still remove
  them.
- Left readable, until an account of its own (23.9): what other tools keep there (Git, `gh`), and, with the sandbox
  off, everything, as commands then run as the person. The Environment settings say it.
- Another version of Studio, older, does not read sealed values: its keys are typed again.

## 23.7 design

Measured first ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-tools.md)). Done: `pip`'s cache is
redirected, without which `pip install` never answered. **Confirmed by the owner (2026-11-29)**, the five, in this
order (the fifth question first, as step 23.6c):

| # | Question | Proposed |
|---|---|---|
| 1 | Git over HTTPS | In the sandbox, Git uses OpenSSL (`http.sslBackend`) and **no credential helper**: public repositories work, as no credential reaches Git there today. A push that needs one is the person's, or let out with their approval. |
| 2 | Git's hooks, aliases and local repositories | The sidecar's private copy holds Git too (about 160 MB, copied once), so that its shell starts. Measured before it is kept. |
| 3 | Cargo | Commands use the person's `CARGO_HOME`, which they cannot write, offline: what is downloaded builds, what is not is said. Its `credentials` files join what is refused. |
| 4 | What cannot work (`curl.exe`, PowerShell's web requests, `.NET`, downloads by Cargo, `ping`, `gh` signed out) | Told to the model beforehand, and said in the result of a command that fails that way. Taking the restricting identifiers off a command let out would make them work and open the refused folders to it: not proposed. |
| 5 | The credential store, open to every command | A step of its own, before the rest: Seshat's own keys are kept so that a command cannot use them (encrypted with a key held in a refused file, or kept in a refused file). Other tools' credentials stay readable until 23.9 gives commands an account of their own: said in Settings. |

## 23.8 design

**One command**, on Windows and Linux: `cargo xtask sandbox [--live] [--files <n>]`. It runs, stopping at the first
failure:

1. the sidecar's format, lint and tests, then builds it for release;
2. the tests of `seshat-sandbox`, `seshat-host` and `seshat-cli` with `SESHAT_SANDBOXD` naming that program, so that
   those that skip without it run;
3. **the standing check** (`crates/seshat-host/tests/standing.rs`, only under this command): commands through the
   product's own tools, confined by that program, as a table printed and written to a file.

The standing check holds what the tests of 2 do not:

| Part | Held to |
|---|---|
| Timings (23.2) | a command starts within 100 ms of the same command on the machine (median of 20); two commands of 2 s from two conversations end within 3.5 s; a command with a time limit of 2 s succeeds behind a longer preparation of its folder (not run where the preparation is shorter, or where nothing is prepared); the next run of the app starts its first command within 1 s. What the preparation took is said (`--files`, 20,000 unless given; 150,000 was 23.2's measure) |
| Refused folders (23.4) | a folder refused inside the project is refused to commands and to the file tools, every card allowed, and what is beside it is read |
| Tools (23.7) | Git (a hook, an alias, push, fetch and clone on the disk, no credential helper), npm, a server asked by a second command, a Python environment where `pip` and `uv` install a package from the disk, Go, Cargo. On Windows, Git from PowerShell too, with another Git Bash running; what cannot work is said in the result |
| With `--live` | from the registries: a Vite project made, built and served; `pip`, `uv`, Go; Git over HTTPS |
| Keys (23.6c) | the file holding the key of Studio's secrets is refused to commands and to the file tools |
| No trace (23.6) | switched off, no folder stays marked |

- A check whose tool the machine lacks, or that needs `--live`, is listed **not run**, with why: it is never counted as
  passed. A failed check fails the command; the other checks still run.
- Every command has a time limit, so that a tool that never answers fails, as `pip` did.
- It works in throwaway folders, in the person's profile (the temporary folder may be writable anyway). A throwaway
  folder stands for the secret ones: the person's folders get no entry. It reads no credential and writes none.
- Not in it: the administrator prompt of a repair, and Studio's cards, which are tried by hand.
- **When**: by hand before a release, and in the CI's manual run (`workflow_dispatch`) on Windows and Linux; not on
  each pull request, for the minutes it takes.

**Exit**: it passes on Windows and on Linux (WSL), its table kept in the journal; with a protection removed from the
sidecar, it fails and names the check.

## 23.8b design

Linux only; the protocol does not change. Landlock only adds rights, so no rule takes a refused path back out of a
folder a command may write. When a refused path is inside such a folder (the project, `/tmp`, `/var/tmp`, `/dev/shm`),
or holds one, the helper hides it **before** it applies Landlock, in a mount namespace of its own:

1. as root, a mount namespace; as anyone else, a user and a mount namespace, the person mapped to themselves;
2. each folder between the outermost writable folder and the refused path is mounted on itself, so that the command
   cannot rename it and find the refused path elsewhere at its next run;
3. a refused folder is covered by an empty, read-only folder with no rights, a refused file by an empty, read-only file
   with none;
4. the working directory is entered again by its name: one entered before the mounts sees through them (measured);
5. as root, the command gives up the two capabilities that would undo this (`CAP_SYS_ADMIN`, `CAP_DAC_READ_SEARCH`);
   anyone else loses all of them when the shell starts.

Landlock then forbids any further change of the mounts. A command with nothing to hide takes none of this path.

- **A system that refuses the namespace** (unprivileged user namespaces off, as Ubuntu 24.04 sets them by default for
  programs with no profile, and many containers): the command does not run and says which path, and why. It never runs
  with the path readable.
- **A working directory inside a refused folder**: the command does not run.
- **A command let out** (23.5) takes none of this: Landlock refuses it the reads as before, and **it can write in a
  refused folder** (measured, since 23.5): the person approved it.
- Limits: a refused file or folder that another program replaces while a command runs is no longer covered for that
  command (the mount leaves with the old one); one that appears while it runs is not covered; a file moved across a
  folder held in place is copied, as between two disks.

## 23.8f design

Two ways into the app, closed one after the other.

**The host's token** (asked by the owner, 2026-11-29):

- `seshat-rs serve --token-stdin` reads the token from the first line of its standard input: not empty, at most 4,096
  visible ASCII characters, else it stops and says so without repeating it. With `--token` as well, refused. A command
  line is read by every program of the person, a pipe is not, and nothing the host starts inherits it, as it would an
  environment variable.
- The first line it prints then leaves the token out: whoever gave it knows it, and a desktop keeps a program's output
  in its logs.
- Studio gives it that way, on the pipe it already holds open for the host to stop with it. `make`'s web mode gives it
  in `SESHAT_SERVE_TOKEN`, which a confined command cannot read either (measured).

**The window's DevTools port** (measured, then confirmed by the owner, 2026-11-29):

1. Studio no longer asks for a DevTools port (`remote-debugging-port` goes from `electron/main.mjs`).
2. Its relay is rewritten on Electron's own debugger (`webContents.debugger`), for the tabs of the browser view alone.
   It answers itself the few browser calls Playwright makes (list, open and close a tab), and passes a tab's calls to
   that tab's debugger, from a list of the protocol's domains: any other is refused. Refused too: every `Target` call
   that names another target or the browser, any address that is not a web page (a file of the machine, `devtools:`),
   and files given to a page by their path. The person's panel needs none of that (settled while building); **the
   agent's tools that give a page a file of the machine, `browser_file_upload` and dropping files, no longer work in
   Studio**. A tab the agent opens goes to the conversation whose browser was seen last, and shows only if it is open.
3. The relay answers behind a secret made at each start. Studio gives it to the host in `SESHAT_BROWSER_CDP`, and the
   host gives it to the Playwright server in `PLAYWRIGHT_MCP_CDP_ENDPOINT` instead of `--cdp-endpoint`: no command line
   holds it, and it is written in no file.

Not closed by this: the browsers the host starts itself (its built-in one, and the shared Chrome of the terminal and the
server) keep a debugging port, which a confined command can drive, though not the app; on Linux a command reaches the
desktop's local sockets (X11, D-Bus), as [ADR 0015](../decisions/0015-linux-sandbox-landlock-and-seccomp.md) says,
until the kernel can refuse them.

## 23.8g design

The browser's server offers `browser_run_code_unsafe`: the code it is given runs in the server's process, as the person,
outside every confinement (tried: it writes a file and starts a program). Under *Autonomous* mode, automations
included, nothing asked. Asked by the owner (2026-11-29): kept, with an explicit permission each time. As leaving the
sandbox does (23.5), whatever MCP server offers a tool of that name:

- **A card in every mode**, with the model's reason and the whole code, and no approval before it. Two answers: run it
  once, or deny; there is no "always". A denied code is not asked again before the next turn.
- **Refused** in read-only and plan modes, with a read-only preset, and where nobody answers (an automation).
- **Only what the card shows runs**: the code is given in `code`, never `filename` (the file could change after the
  answer), at most 8,000 characters, with no character that hides or reorders what is read (control characters,
  direction marks, invisible spaces, the two line separators); the server is given that code and nothing else.
- Not covered: the command line client (`seshat-rs chat`), which runs the MCP servers of its own file; the other tools
  of a server the person added, which run as that server does.

## 23.8c design

The sandbox an app ships opens the network, as Windows' does (the owner's choice, 2026-11-29):

- `Host::sandbox_prepare` sets `allow_network` at each start. No page offers the choice, so a stored *no* is an earlier
  version's default, not a person's; closing the network is 23.9's.
- What follows from that setting follows: on Linux the sidecar applies no network filter (sockets of every family it
  refused, and `io_uring`), and `config` tells the model the network is open, on Windows too, where it said it was not.
- Unchanged: the library's own default (`SandboxConfig`, closed), and the command line's file (`allow_network`, closed
  unless written).
- Settings already say that commands can use the network.

## 23.8h design

Approved by the owner and built (2026-11-29). A browser the host starts listens on no port: it is spoken to over two
pipes that only the program driving it and the browser hold (`--remote-debugging-pipe`, messages ended by a zero byte),
which no command can open.

1. **The built-in browser, Chrome and Edge** (`seshat-web`): always over pipes.
   - Unix: no new code but the transport. The pipes are the standard input and output of `sh`, which gives them the
     numbers the browser reads (`exec "$@" 3<&0 4>&1`).
   - Windows: neither the standard library nor the shell can hand them over. The sidecar gains a verb,
     `seshat-sandboxd pipes <browser> <arguments>`: it makes its own two pipes inheritable, starts the browser with
     `--remote-debugging-io-pipes=<read>,<write>`, those two handles alone inherited, in a job that ends with it, and
     ends as the browser does. The host names that program to the browser as its launcher. New `unsafe` calls, in the
     crate that already holds them; no new dependency.
   - Windows with no sidecar (the sandbox cannot be had): the port, as today; nothing is confined there.
2. **Firefox**: unchanged. Its remote agent serves one session: while the host holds it, another client is refused a
   session and every command. Open only between its start and the host's session.
3. **The shared Chrome of the command line and the server** (not Studio, which has its own relay): the host stops
   starting it with a port; the Playwright server launches it itself, over a pipe, on the same lasting profile. The
   placing of the window beside the app (`dock_layout`, `Dock`), which no app calls since the Tauri one went, is
   removed, and the browser ends with the Playwright server.

Settled while building:

- The host names the sidecar to its browser whenever the sandbox's settings name a program that is there, the sandbox on
  or off; the command line client names the one of its file.
- The Playwright server of the host's engine is given, at each start, `--user-data-dir`, `--executable-path` and, when
  the person chose no window, `--headless`; an address an earlier version recorded is dropped. A server the person set
  up themselves runs as written. The setting that docked the window beside the app is gone.

Limits, measured on the pinned Playwright server and a throwaway browser:

- **On Windows a confined command can open some processes of the browser, and write their memory**: those the browser
  runs in its own sandbox (page, graphics and storage processes, of low or untrusted integrity), as it can any program
  of the person's at that integrity, the person's own browser included. None of their identities may read a refused
  folder, and the processes that hold the pipes cannot be opened. A command that took a page's process over would have
  what that page has, a sign-in kept by a lasting profile included. Only an account of its own can close this (23.9).
  On Linux the command opens none of them.
- The host ends the Playwright server by killing it, and its browser ends with it: **what the browser had not written
  yet is lost**, a sign-in made just before included (lost when killed at once, kept after 40 s; kept too when the
  server's input is closed and it ends by itself, in 1.4 s).
- A profile serves one server at a time: a second one on it is told the browser is already in use, so two hosts of one
  data folder (the terminal and the server at once) do not both drive it.
- A Windows browser that hands over to another process as it starts (Edge with an update waiting) loses the pipes, and
  does not start. Not tried: a Snap's Chromium on Linux.

## 23.8i design

Built (2026-11-29). Measured first, the pinned server (0.0.86) on a throwaway profile, a sign-in (a cookie with a lifetime) set just
before the end:

| How the server is ended | Windows (Chrome, headless and shown) | Linux (WSL, a trial Chromium, headless) |
|---|---|---|
| Killed | sign-in **lost** (7 of 7) | kept (6 of 6) |
| Its input closed, then left to end | ends by itself in 0.14 to 0.22 s, kept (8 of 8, two during a call) | ends by itself in 1.3 to 2.1 s, kept (4 of 4, one during a call) |

So the loss is Windows' (the browser dies with the server there, inferred from the above); ending a server through its
input is MCP's way on both.

- **`seshat-mcp`.** A server over stdio is ended by closing its input, then given **3 s** to end, then killed. Dropping
  the connection (a reload of the servers) does this behind; `McpServer::close` does it and waits, and the server is
  not started again, a connection being made given up. New: `Transport::close` (default: nothing),
  `McpClient::close`, `McpServer::close`. Where the runtime ends before a server does, it is killed, as before.
- **Why 3 s.** The longest end measured is 2.1 s; Studio kills its host 5 s after closing its input, and a server
  still given time then would be left running.
- **`seshat-host`.** `Host::close_mcp_servers` ends every server it started, at once, and waits. Removing the browser's
  engine ends its server first and waits, so that its folder can be removed.
- **A reload** (the engine's settings, plugins, connectors) ends the browser's server and waits before starting the next
  one, unless a turn still uses it. Added while building: with the real host on Linux, a browser asked at once after a
  reload opened the profile while the server before was still ending, and had no sign-in (5 of 6); with the wait, it
  had it (12 of 12, and 3 of 3 on Windows). Other servers are still started before the ones they replace end.
- **Programs.** `serve` calls it as it stops, beside `close_browsers`; the terminal client as it is left; `run` and
  `chat` at their end.
- Not taken: MCP's step between the two, asking the process to stop (`SIGTERM`), which needs a new dependency or
  `unsafe` code for a server that ignores its input.
- Limits: a server that ignores its input delays the stop by 3 s; as before, only the program started is killed, not
  what it started (`npx.cmd`); a host that is itself killed ends nothing, the system closing its servers' inputs. A
  server that a turn still holds through a reload ends with that turn, and the next one's browser may meet it on the
  same profile, as before this step (one server per profile, 23.8h).

## 23.8j design

Built (2026-11-29). Measured first, the program as committed, with a model of the trial's own that opens a page, its temporary folder a
throwaway one:

- **A temporary profile stays on the disk** once `run` or `chat` has ended: on Windows (Chrome) 6 of 6, about 5 MB
  each, 5.8 MB after 45 s; on Linux (WSL, a trial Chromium) 5 of 5 where the browser started. No process stays. No
  file of a profile left on Windows named the page visited: a temporary profile's pages open in private contexts.
- **A sign-in is not at stake by default.** These programs drive the internal browser, on that temporary profile. A
  lasting profile is theirs only where their data folder holds the choice of an installed browser, which `serve` alone
  writes, in a folder of its own by default.

The change:

- `run`, `chat` and the terminal client close the host's browsers as they stop (`close_browsers`, which `serve` already
  calls), beside the MCP servers. A temporary profile is then removed, and a browser on a lasting profile is asked to
  close before it is killed. No new API.
- The terminal client first stops a turn that still runs, so that it starts no browser again.
- Not covered: a program that is killed or crashes leaves its profile. Studio quits without waiting for its host
  (found while measuring, a program of Electron 45: its child was killed before it had finished in 2 of 3): that is
  the app's, not this step's.

## 23.8k design

Built (2026-11-29). Measured first, on the real Studio (Windows, Electron 45), on throwaway data, a page open in the
host's browser, the window closed as a person closes it: Studio had quit within 0.03 s and its host was gone with it.
The internal browser's temporary profile stayed on the disk (9 of 10: 5 of 6 without the sandbox's sidecar, 4 of 4
with it). An installed browser on its lasting profile **kept the cookies** of a page opened 7 s before (14 of 14): it
had had its order to close before the host died, so the lost sign-in that 23.8j foresaw was not found.

- **Studio holds its quitting until the host has ended.** `before-quit` hides the window, closes the host's input as it
  did, and quits once the host has ended; a host still there after 5 s is killed, and Studio quits. `stop`
  (`electron/host.mjs`) now answers when it is over.
- The terminal's shells and the helper of the window's layouts end at once, as before; the relay of the browser view
  closes once the host is gone, since the browser's server drives through it until it ends.
- Nothing shows: the window goes at once, the app's process stays for the host's end.
- Limits: a host that does not end delays the app's process by 5 s; started again during that time, Studio runs a
  second host on the same data. Windows' own end of session (shut down, sign out) does not ask the app (Electron's
  documentation), nor does a Studio that is killed: the host is then ended with it, as before. Not tried: macOS.

## 23.8d design

Built (2026-11-30). Measured first, the standing check on Linux (WSL) with the registries, every tool of 23.7 there: 13 checks pass and 7
fail, each on a cache in the person's home that a command may not write: npm (`~/.npm`: its three checks), uv
(`~/.cache/uv`: two), Go (`~/.cache/go-build`, `~/go`: two). `pip` works, its cache off. Cargo builds from what is
downloaded; a crate it has to fetch is downloaded and cannot be written (`~/.cargo`).

- **The sandbox's own caches**, as on Windows (23.7). For a confined command of the `project` profile, the sidecar
  points `npm_config_cache`, `PIP_CACHE_DIR`, `UV_CACHE_DIR`, `GOCACHE` and `GOPATH` (`GOMODCACHE` dropped) into
  `$XDG_CACHE_HOME/seshat-sandboxd-cache`, else `~/.cache/seshat-sandboxd-cache`, the person's alone (0700), which the
  command may write. These replace what the client sent. Not where that folder cannot be made, or is or holds a kept
  one. A command let out keeps the person's own; `strict` is unchanged.
- **`XDG_CACHE_HOME` itself is left**: moving it would hide from commands what their tools already keep there, such
  as the browsers Playwright downloaded.
- **Cargo** keeps the person's folder, which commands read (the owner's answer 3 of 23.7): what is downloaded builds,
  and a command that fails to write it is told to ask the person for `cargo fetch`; the shell's description says so.
- **The person's caches are not opened**: a command could leave there what the person's own programs run later.
- Limits: the sandbox's caches are shared by every confined command; what the person downloaded is not in them, so a
  tool downloads it again, and installs nothing offline from their cache; nothing empties the folder; `pnpm`, `yarn`
  and `poetry` are not tried.

*Exit* (the step's): the standing check passes on Linux, with a check that Cargo's refusal is said.

## 23.8e design

Measured first, the real sidecar and prototypes of it, on a throwaway home (WSL), as root and as an ordinary user, with
eleven uses a command is let out for. As built since 23.5, a command let out **moves and removes a refused folder**, and
**fails at most things in the home folder**: its read rules leave out the folder that holds a refused one, so it cannot
read back a file it makes there (`git config --global`, a new file, a push to a repository there, npm's settings).
With the refused paths covered by mounts (23.8b's) and those read rules kept, they are untouched and the same uses
fail. Covered by mounts, the command reading and writing everything else, all eleven work and they are untouched.

**The owner's choice (2026-11-30): the tools work.**

- **Where a command can have mounts of its own** (asked once per session, in a process started for it): a command let
  out reads and writes everything; before the rules, each refused path is covered as in 23.8b (an empty folder or file
  with no rights, the folders above held), and root gives up the two capabilities that would undo it. Landlock then
  forbids any change of the mounts, and reading another process's view of them.
- **Where it cannot** (user namespaces refused): no mount; it reads and writes what holds nothing refused. The refused
  paths are untouched and it fails where it did before this step: it makes nothing directly in a folder that holds one.
  A command that fails there is told so in its result. It runs, rather than not at all.
- Protocol and card unchanged: the card already says that the folders kept out of reach stay refused.
- The standing check gains a row on Linux: a command let out works beside what is refused, and neither reads nor
  changes it.
- Limits: a refused file or folder that another program replaces while a command let out runs (a token written again)
  is no longer covered for it, and it reads and writes the new one; one that appears while it runs, or did not exist,
  is not covered; a rename across a folder held in place is refused as between two disks. For an ordinary user the
  command runs in a user namespace: files of others show no owner's name there.
- Limit (measured with the built sidecar, a file put there for the trial in a mount of its own): for an ordinary user,
  `ssh` stops with `Bad owner or permissions` where `/etc/ssh/ssh_config.d` holds a file root owns, as systemd 256 and
  later install one: in a user namespace, root's files show another owner. Root is not concerned. A confined command
  meets it too, since 23.8b, where a refused path lies in a folder it writes. `ssh` names the file; making it work is
  not part of this step.

*Exit* (the step's): on Linux a command let out neither reads nor writes a refused path, and the tools it is let out
for work, or each failure is said.

## 23.8l design

Measured first (Windows 11, the built sidecar, `cmd`, PowerShell and .NET, throwaway folders, 20 ways to change a
refused file or folder). With the refusal as written, reading only: let out, a command overwrites, adds, deletes,
replaces and renames there; a **confined** command too overwrites, adds in and renames a refused folder inside the
project. With the changes refused on the refused paths as well: confined holds; let out still deletes, replaces and
renames a refused file and renames a refused folder, since the folder above lets a command remove what it holds. With
that removal refused there too: all twenty fail, confined and let out; what a command does beside them works (a new
file, deleting, renaming, replacing, removing a folder, a commit in the project); the person's own use is unchanged,
`ssh-keygen` reads and makes keys there.

**The owner's choice (2026-11-30): on the folder above too.**

- **On each refused path** (and what a link leads to): reading its data, writing, adding, deleting and changing its
  attributes are refused to the sandbox's identifier; what a folder holds inherits it. Not the change of rights: a
  command that may write anywhere can still take the entry off, as for reads (23.5).
- **On the folder above it**: removing what it holds, by that folder's right, is refused; on that folder alone, written
  without walking it. Where the person may not change its rights (a drive's root), nothing is written there.
- A refusal written by an earlier version, reading only, is completed at the next start, the folder walked once as for
  a first one.
- `unprotect` takes both back, the entry above even when the path is gone. A folder kept from inheriting stays so.
- After a command let out, an entry found missing is written again, and said.
- **A working directory inside a refused folder**: the command does not run, as on Linux (23.8b). The owner's choice
  (2026-11-30): until now a confined command could write there, reading nothing back.
- Names and protocol unchanged: `deny_read`, `protect`, 1.4.
- The standing check: a confined command and one let out change nothing in a refused folder, on Windows and Linux; once
  off, the folders above name the sandbox no more.
- Limits: a command written to get around the refusal can take it off (said, and written again when it ends), or rename
  a folder higher than the one above and write a new one at the same place, the refused content moving with its entries;
  a path that does not exist is not refused and can be made; a refused file that the person's own program replaces loses
  its entry until a session starts again, as for reads.

*Exit* (the step's): on Windows a command neither reads nor changes a refused path, the person's own use of those files
is unchanged, and what a command written to get around it can still do is said.

## 23.8m design

Found by a trial in Studio's window (2026-11-30). Where the account's right to change a folder's rights comes only from
the entry marking added (a data volume), switching the sandbox off takes the mark and that entry away, and then
`unguard` is refused (*Access is denied*): the guard's *owner rights* entry leaves the owner reading the rights alone.
The guard stays, the folder stays listed, and it can no longer be prepared: Studio says another account owns it. The
standing check works in the profile, where the account's full control is inherited, and could not see it.

- **The guard takes nothing from the person.** Its *owner rights* entry gives the owner what owning gives: reading the
  rights and changing them. A command stays refused, the refusal to its identifier coming before. Measured before it is
  kept: the attempts of 23.6 on both kinds of folders.
- **An earlier guard** (reading alone) is rewritten at the next one. Before the account's entry is taken off (`release
  --entry`, `unrepair`), the owner entries of the folder and of the folders kept in it are completed while that entry
  still allows it, so that updating and switching off at once leaves nothing behind.
- `unguard` takes back either form.
- No protocol or host change.
- **A folder left stuck** by the earlier version: nothing may change its rights without an administrator. Repair on the
  project gives the account its right back, after which switching off removes what stayed.

*Exit*: on a folder the account may only modify, switched off, nothing of the sandbox stays and the project can be
prepared again; a confined command changes none of the guarded files, on both kinds of folders.

## 23.8n design

Found by the trial in Studio's window (2026-11-30): with the browser panel closed, a click of the agent's browser
times out, and a first tab is not shown in a panel never opened. 23.8f had a tab shown "only if it is open", and the
page opens the panel by itself for tools named `browser_…`, never for the Playwright server's
(`mcp__playwright__browser_…`), which are the ones that drive these tabs.

Measured first (Windows 11, Electron 45, Studio's browser view and relay in a window of the trial's own, the Playwright
of the pinned server):

| Where a tab that is not shown is | Frames and a click | A picture |
|---|---|---|
| Off the window (as before): panel never opened, closed, another tab in front, another conversation | **none** | **fails** |
| On the window, under the app's page | impossible: the other views are drawn above the page, and cover it | |
| On the window, one pixel of it past a corner (or invisible, or clipped) | yes, but never with nothing of it on the window | fails for a tab once shown, unless Electron's own capture is asked while the call runs |

- **A tab the panel does not show stays on the window**, all of it but one pixel past the top left corner: it draws, so
  the agent clicks it, and the person sees nothing of it but that pixel. It keeps the panel's size; one whose panel was
  never shown takes the window's. A dialog over the page sends the shown tab there too.
- **The tab the agent calls is put above the others there**: in Studio's window a tab wholly under another stopped
  drawing, and a click on it timed out (found by trying the change there; the trial's own window did not show it).
- **A picture**: while the relay passes a tab's capture, it has Electron capture the tab too, which makes it draw.
- **The panel opens** when the agent starts browsing with the Playwright server's tools, as with the built-in ones: at
  the first browser call of a turn, and closed by the person, it stays closed for the rest of it. Until now it opened
  again at each call, the page forgetting the tool in use between two.
- **A tab the agent opens goes to the conversation on screen**: the page tells the shell which one it shows, panel open
  or not.
- Limits: tabs not shown go on drawing, which costs graphics work while they animate or play; one browser server serves
  every conversation, so the agent goes on with the tab it holds, wherever it was opened; a conversation not on screen
  takes no new tab of its own.

**The agent's tab follows the conversation that browses** (the owner's choice, 2026-11-30, between this and ticking the
step with the case as a limit): until then, a conversation browsing after another opened its panel on a new tab, while
the agent drove the tab it held in the other's.

Measured with the pinned server against the relay, tool by tool: every tool asks every tab its title
(`Runtime.callFunctionOn`), so that call says nothing; only the tab the server works on is navigated, sent input,
captured or brought to the front. The tools that only read send nothing else.

- The relay tells the shell each such **act** on a tab; the shell remembers the last tab acted on, the agent's.
- While the conversation **on screen** browses, from its turn's first call of the Playwright server's tools (the app's
  own browser tools drive a browser of the host) until the turn ends or the person leaves it, the page says so. The shell
  then moves the agent's tab to that conversation, at once and at each act, and makes it the shown one there. The tab
  leaves the other conversation, with its history and its sign-ins.
- Limits: a conversation that browses while another is on screen takes the tab only once the person comes to it during
  the turn. A turn that only reads a tab the server never acted on since the app started moves nothing; after the agent
  closes a tab, the one it turns to comes only at its next act on it.

*Exit*: with the panel never opened, closed, on another tab or on another conversation, the agent's click and picture
succeed; the person sees nothing of a tab not shown; the panel opens when the agent browses and shows the agent's page.

## 23.9 measurement

Measured before the design, in two parts
([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-account-profile.md)).

**Without an administrator (done 2026-11-30).** An account of its own limits reads and writes in the person's profile
only: on a data volume, and in a folder made at the root of `C:`, the rights Windows gives let any account read and
write. No restricting identifier tried bounds a command's reads and keeps programs working: the one that lets them be
read from the system's folders lets the data volume be read. So **the exit's "limits reads to the allowed places" takes
a change of rights on what must not be read** (a data volume of 390,721 files: about half a minute to a minute and a
half each way, extrapolated), given back when the profile is removed.

**With a throwaway account (done 2026-11-30, on the owner's agreement).** Starting commands as the account works
without an administrator; its denying entries hold, an allowed folder inside included; the person keeps their rights on
what it creates. **Two things an account alone does not give**: a command so started carries the person's logon
identifier and reads the memory of their programs and ends them, which a token with that identifier deny only stops;
and a firewall rule on the account closes TCP, not names, `ping` or the loopback. Not measured: two conversations apart
inside the account, a managed machine, a person who is not an administrator. The design comes next.

## 6. Steps

- [x] **23.0 This design**, confirmed by the owner (2026-11-28, the six answers of section 7).
- [x] **23.1 Never stuck on a folder** (done 2026-11-28, tried by the owner). `check`, the project's state in Studio, `repair` with the administrator prompt,
  its undo. *Exit*: the owner's project, as found, is repaired from Studio and `git log` runs in it, confined.
- [x] **23.2 Fast and side by side** (done 2026-11-28). Prepare only when needed, outside the command's time; the set of sessions.
  *Exit*: the targets of section 3, measured on a folder of 150,000 files.
- [x] **23.3 The boundary, measured** (section 4; done 2026-11-29). *Exit*: the five conditions, run, and the choice
  recorded.
- [x] **23.4 One list of places** (done 2026-11-29). `Places`, the cards, `request_permissions` for the shells, protocol 1.3, marks
  recorded and removed, and the card's warning that on Windows a place opened for writing is open to every
  conversation's commands while it lasts (23.3). *Exit*: after one approval, a file tool and a command both write the
  place; after the last grant on it ends, neither does; a refused folder cannot be asked for.
- [x] **23.5 Out of confinement, on approval** (done 2026-11-29). First prove what stays refused there. *Exit*: approved, the command runs
  and cannot read a refused folder; refused or unattended, nothing runs.
- [x] **23.6 What runs later, and no trace** (done 2026-11-29). The guarded files, volumes without rights, removal of marks. *Exit*: a
  confined command cannot plant a hook; switching the sandbox off leaves no mark.
- [x] **23.6b An approved write stays** (done 2026-11-29, asked by the owner). `accept`, `Access::wrote`.
  *Exit*: a guarded file written through a file tool while a confined command runs is still there when it ends, and
  what that command writes in such a file is still put back.
- [x] **23.6c The keys a command cannot use** (done 2026-11-29). *Exit*: what a confined command reads of
  Studio's keys in the credential store cannot be used, the file holding their key is refused to it and to the file
  tools, and the keys typed before still work.
- [x] **23.7 The tools of real projects** (done 2026-11-29). `cargo build`, `npm install`, `pip install`, `git commit`, `gh`, a dev server:
  what the redirected folders break, then the real caches offered as places. *Exit*: the list passes, or each failure is
  said where the person looks.
- [x] **23.8 The standing check** (done 2026-11-30). All the above as one suite on Windows and Linux, with the
  timings, run before a release. Built 2026-11-29; it passes on both since 23.8d.
- [x] **23.8b Linux: a refusal holds inside a folder commands may write** (asked by the owner and done 2026-11-29). A
  folder refused inside the project, or under `/tmp`, was read by a command: Landlock only adds rights, and the rule of
  the writable folder gave them back. *Exit*: on Linux neither place is read or written by a command (confined; a
  command let out is 23.5's).
- [x] **23.8c Linux: the network** (asked by the owner 2026-11-29: open, as on Windows; done the same day). Commands have no network on
  Linux, no setting opens it, and neither the person nor the model is told: a dev server asked by a second command,
  installs from a registry and Git over HTTPS fail. *Exit*: they pass on Linux, and Settings say the network is open.
  Held for a few hours until 23.8f. `npm` as it is waits for its cache (23.8d).
- [x] **23.8d Linux: the tools' caches** (found 2026-11-29, asked by the owner and done 2026-11-30). `npm` failed even
  for a package from the disk, its folder in the person's profile being read-only to a command; uv and Go the same.
  *Exit*: the tools of 23.7 pass on Linux or say why.
- [x] **23.8e Linux: a command let out writes nothing refused** (found by 23.8b, asked by the owner 2026-11-29, done
  2026-11-30). A command let out of confinement (23.5) is refused the reads of a refused folder and writes in it, while
  its card says that those folders stay refused to it. Measured first: that what is let out still works in a mount
  namespace of its own. *Exit*: on Linux a command let out neither reads nor writes a refused path, and the tools it is
  let out for work, or each failure is said.
- [x] **23.8f A confined command cannot take control of the app** (found 2026-11-29 preparing 23.8c; asked by the
  owner and done the same day; on Linux a command still reaches the desktop's local sockets, as the design says). A confined command connects to the machine's own ports and reads other programs' command lines. Studio
  gives its host's token on the command line (`electron/host.mjs`), and opens a DevTools port on its window, which asks
  for no proof (`electron/main.mjs`). With either, a command can drive the app, the sandbox's own setting included.
  Open today on Windows, and on Linux once its commands have the network. *Exit*: from a confined command, on both
  systems, neither the token nor the window can be had.
- [x] **23.8g The browser's code asks each time** (asked by the owner and done 2026-11-29). The Playwright server's tool that
  runs code in its process ran unasked in *Autonomous* mode. *Exit*: in every mode the code runs only once the person
  allowed that very code; denied, unattended or in a mode that changes nothing, nothing runs.
- [x] **23.8h A refused folder is not read through a browser of the host** (found by 23.8c, asked by the owner
  2026-11-29; done the same day). The browsers the host started itself, its built-in one and the shared Chrome of the
  command line and the server, listened on a DevTools port that asks for no proof: a confined command drove them, and
  they read any file of the person's. *Exit*: on both systems, a confined command reaches no browser of the host. It
  passes on Linux; on Windows a command drives no browser and reads no refused folder through one, and still opens the
  processes the browser keeps in its own sandbox (see the design): the owner ticks the step with that limit
  (2026-11-29).
- [x] **23.8i A browser's sign-in outlives its server's end** (found by 23.8h, asked by the owner and done
  2026-11-29). The host ended an MCP server by killing it, and the browser the Playwright server started ended with it:
  on Windows what that browser had not written yet was lost, a sign-in made just before included. The host closes a
  server's input and gives it a few seconds to end before killing it. *Exit*: on both systems, with the pinned
  Playwright server and a real browser, a sign-in made just before the host ends the server is found at the next
  start; a server that does not end is still killed, within a bounded time.
- [x] **23.8j The command line closes its browser as it stops** (found by 23.8i, asked by the owner and done
  2026-11-29). `run`,
  `chat` and the terminal client ended with their browser running: it was killed with the program, and its temporary
  profile stayed on the disk. *Exit*: on both systems, once one of them has ended, nothing of the browser it started is
  left, no process and no temporary profile; a browser on a lasting profile is asked to close first.
- [x] **23.8k Studio waits for its host to end before it quits** (found by 23.8j, asked by the owner and done
  2026-11-29). Studio told its host to stop and quit at once, and the host went with it before it had finished: its
  browser's temporary profile stayed on the disk. *Exit*: on the real Studio, closed as a person closes it, no temporary profile of the host's browser is
  left and a browser on a lasting profile is closed, not killed; a host that does not end is killed within 5 s and
  Studio quits.
- [x] **23.8l Windows: a command writes nothing refused** (found after 23.8e, asked by the owner and done
  2026-11-30). The refusal written on a refused path denied reading its data only: let out, a command overwrote a file
  there and added one ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-outside-confinement.md)). Measured
  first: what refusing the writes too holds, and what it breaks. *Exit*: on Windows a command neither reads nor changes
  a refused path, the person's own use of those files is unchanged, and what a command written to get around it can
  still do is said.
- [x] **23.8m Windows: switching off leaves a project usable** (found by a trial in Studio, asked by the owner and done
  2026-11-30). On a data volume, switched off, the guard of a repository stayed and the project could no longer be
  prepared. *Exit*: as in its design.
- [x] **23.8n The agent's browser works with its panel closed** (found by the trial in Studio, asked by the owner
  and done 2026-11-30). A click timed out unless the panel showed the tab, and the agent's page could be in no panel the person
  looked at. *Exit*: as in its design.
- [ ] **23.9 A reinforced profile, with an account of its own, as a choice** (asked by the owner 2026-11-28; section 8).
  Measured first, then designed in full. *Exit*: chosen in Settings, it passes the suite of 23.8, limits reads to the
  allowed places and can close the network; what its commands create stays the person's to change and delete; switched
  off or uninstalled, it leaves no account, rule or right behind.

- [x] **23.10 A large project is prepared in seconds, not minutes** (asked by the owner 2026-11-30: the preparation of
  their project took seven minutes, which no person will wait for). Measured first, then designed, the design agreed
  before the code. *Exit*: set by the agreed design, on a project of a hard disk that holds its build output and its
  dependencies. The owner (2026-11-30): try a way that writes nothing on the files too; both are built if both hold,
  the better one the default. Done 2026-11-30: the marks stay, and fewer files are waited for (the other way does not
  hold yet); the journal says what was measured.
- [ ] **23.11 The person's programs in a prepared folder run as theirs** (found 2026-11-30 while trying 23.10: after the
  sandbox prepared this repository, `make studio-dev` could no longer start Electron; the owner asked for the step, the
  measurement and a proposed correction). Measured first, then designed, the design agreed before the code. *Exit*: set
  by the agreed design.
- [x] **23.12 A permission is shown as a permission** (asked by the owner 2026-12-01: the host's requests for access
  appear in the panel of the model's questions, which is not made for them). Design below, agreed before the code.
  *Exit*: the three requests drawn as permission cards, the model's questions as before, tried in the owner's window.
  Done 2026-12-01 with the owner.

Order: 23.1 first, since it is what stops the owner today; 23.2 next, since it is measured and needs no decision. 23.8f
came before 23.8c, which waited for it. 23.9
comes last: the default is finished first, and the suite it must pass exists then. Step 22.5b (the shell and `gh` under
the GitHub level) builds on 23.4 and 23.5.

## 23.10 design (agreed 2026-11-30)

**Measured.** The owner's project, on a hard disk: **7 min 04 s** for about 184,000 files and folders, of which its
build output (`target`, 121,587) and `apps/seshat-studio`, mostly dependencies (57,499); about 5,000 are the rest. A
throwaway project of 32,172 (2,100 source files, 8,000 of dependencies, 20,000 of build output), its files in memory:

| Way | Hard disk | SSD |
|---|---|---|
| Today, the first time (two passes where the disk gives only Modify) | 12.0 to 15.5 s | 4.2 s, one pass |
| Today, again at each launch, behind the commands | 6.3 to 8.2 s | 4.0 s |
| Switched off | 12.4 to 13.0 s | 6.2 s |
| The folder alone, then each part, the source first | source writable after 0.4 s, all after 7.8 s | not measured |
| The three parts at once | 10.3 s | not measured |
| A prototype reading the tree once and writing each object itself, 1 and 4 threads | 8.6 s and 7.2 s | not measured |

The owner's seven minutes are about six times what these figures give for as many files: what costs is reading from a
hard disk each file whose rights are rewritten, when it is not in memory. The wait is cut by **waiting for fewer
files**, not by writing faster.

**Agreed.** Windows only: Linux prepares nothing.

1. **A folder commands work in that holds a heavy folder is prepared in parts.** Heavy: a folder named `node_modules`,
   `target`, `.venv`, `venv`, `dist`, `build`, `.next`, `.gradle` or `__pycache__`, at most four levels down; a list the
   code holds. First the folder and each folder above a heavy one are marked **by themselves**, their own files with them,
   nothing handed down; then their other folders, whole; then commands start. A folder with no heavy one is prepared
   whole, as before, and so is a folder the person grants: taking the grant back takes back all of it.
2. **A heavy folder is prepared when a command needs to write it**: a command that works in it waits for it; a command
   refused an access is told it is being prepared and to run again, and the next command waits. Which one: those the
   refusal names, else every one but `target`.
3. **Cargo builds go to a folder of the sandbox's own**, on the system disk, one for each workspace
   (`CARGO_TARGET_DIR`, replacing what the command was sent); the project's `target` is not written.
4. **Nothing is walked again at each launch.** A folder prepared to the end, and still marked, is taken as it is; it is
   marked again only after a refused command (its heavy folders left to 2).
5. **Each part is recorded when done**: closed meanwhile, the app goes on from there.
6. **Said in Studio** while commands wait: this happens once, and heavy folders only when written.

**Sidecar**: two verbs. `plan <folder>` answers `{"alone":[…],"parts":[…],"later":[…]}`, whole paths, links never
followed, all three empty when there is no heavy folder. `prepare-alone <folder>` marks the folder and its files, hands
nothing down, gives a file's inheritance no change it did not have (one switched off stays so), and answers as `prepare`.
`release` is unchanged. **Host**: the parts done and the heavy folders left are kept in `sandbox-parts.json`; every
folder given the account's entry is listed with it, so switching off takes each back; nothing refused is prepared (24.10).

**Exit**: on a project of this kind on a hard disk, commands start within 30 s of its first preparation, the next
launch waits for nothing and walks nothing, and switched off nothing stays (the standing check). Expected for the
owner's project: about 15 s before commands start (extrapolated from its 5,000 other objects), about a second on an SSD.

**Left aside**: the prototype's single reading, 30 to 45 % faster on these figures, writes by hand what Windows works
out for each file's rights: a mistake there changes the rights on the person's files.

**Limits**: a heavy folder takes its minutes the first time a command writes it; switching the sandbox off still walks
everything; a folder heavy under another name is waited for; a file moved into a folder of the profile between two
launches is refused once before it is reached; confined Cargo builds share nothing with the person's, and their folder is
emptied by nobody; a script that expects the build under the project's `target` does not find it.

## 23.11 design (agreed 2026-11-30)

**The fault.** Windows starts a program at the lower of the person's level and the level of its file. Marking a folder
gives that mark to every file in it, programs included, and to those made there afterwards. So a program of a prepared
folder runs at low integrity **when the person starts it**, outside any command. It dates from the marks themselves, not
from 23.10.

**Measured** (Windows 11 Home 26200, throwaway folders in the profile and on a data volume, the same results on both; a
low process had by starting a marked copy of `cmd.exe`):

| What | Result |
|---|---|
| A program made in a marked folder | runs **low** |
| The same file given the medium label, or one moved there without a label | runs at the person's level |
| A script in a marked folder, run by the system's interpreter | runs at the person's level |
| What a program started low can do | writes its marked folder; **refused** `%TEMP%`, `%APPDATA%`, the person's registry |
| A program given the medium label, then the folder marked again or its rights changed | keeps it |
| A confined command on such a program | **cannot** write in it nor change its label; can remove or replace it, and the new file is low; can write a DLL beside it |
| The person writes it again in place; removes it and builds it again | keeps the person's level; the new one is **low** |
| Labels handed to folders only (`(CI)`), none to files | **unreliable**: after the person had made a file there, the first files a low process made got no label (its program then ran at the person's level, and it could not write its own file again) |
| `apps/seshat-studio/node_modules` of this repository, hard disk | 52,437 files, 24 programs, listed in 14.4 s |

Seen on this repository: Electron stopped at once (`0x80000003`), and opens when started from a copy outside it.

**Agreed.** Windows only.

1. **A program that was there before the mark keeps the person's level.** Before a folder that carries no mark is
   marked, each program file in it (`.exe`, `.com`, `.scr`) that has no label of its own is given the medium one; links
   are not followed. Done first, so that a preparation cut short loses nothing: no command could write there yet.
2. **Never in a folder already marked** (again after a refusal, a later launch): a program found there may be a confined
   command's, and must not be raised.
3. **Cargo's `target` is never prepared**, even when a refusal names it: confined builds go elsewhere (23.10), so the
   person's builds there stay as theirs. This changes point 2 of 23.10, for a `target` beside a `Cargo.toml`.
4. **Said in Studio**: a program built or installed in a prepared folder afterwards starts restricted; switching the
   sandbox off gives it back.
5. **Folders prepared before this** are not repaired by themselves, since nothing tells the person's programs from a
   command's there: switching the sandbox off and on again prepares them anew.

**Sidecar**: `prepare` and `prepare-alone` do points 1 and 2. `release` is unchanged: it takes off every label, these
too. **Host**: point 3.

**Exit**: in a prepared project, the programs that were there run at the person's level and a confined command cannot
write in them; one a command makes runs low; switched off, no label stays. In the standing check on Windows.

**Left aside**: labels on folders only (measured unreliable); a watcher that would raise new programs (it cannot tell who
made them, and sees nothing while Studio is closed); another token without labels (23.3: it breaks `npm install` and Git
Bash, and reads refused folders); the profile with an account of its own (23.9) writes no label and would not have this
fault, but needs an administrator and is not built.

**Limits**: what the person builds or installs in a prepared folder afterwards (a `node_modules` installed anew, a
`go build` at the root) still starts low, as does a program whose own rights refuse the label. A program given back runs with the person's rights while a command may have
written the libraries and files beside it, as it already may the sources and scripts the person runs from the project.

## 23.12 design (agreed 2026-12-01)

**Today.** The host asks the person for itself in three places: access to places outside the working directory (a file
tool, or `request_permissions`), a command run once outside the sandbox, and code run once in the browser's server. Each
is sent as a `Question`, so Studio draws it in the panel of `ask_user_question`: radio choices, a free answer, "Next".

**Design.**

- A `Question` may carry what it authorizes (`seshat_human::Authorization`): the places and what is asked of each, the
  script and its shell, or the browser's code, with the reason the agent gave. Only the host sets it: the model's
  questions are built without, so none can pass for a permission. The text and the choices stay as they are, for a
  terminal and any client that draws questions alone.
- The server sends it with the prompt (`metadata.authorization`), named `authorization` and not `ask_user_question`.
- Studio draws it as the card of a call's approval, above the input: what is asked, each place with "read" or "read and
  change", or the code in its colours, the reason, the warnings in the page's words (what runs later, commands of every
  conversation, outside the sandbox as the person). Buttons: Deny, For this conversation, For this turn; or Deny, Run
  once. No free answer. It leaves no row of its own in the conversation: the call that asked has one.

## 7. Questions for the owner

All confirmed as proposed (2026-11-28).

| Question | Answer |
|---|---|
| Running without confinement in *Autonomous* mode: still asked? | Yes, always asked |
| In an automation with nobody there? | Refused |
| Writing `.git/hooks` and `.git/config`: asked? | Yes, after 23.6 measured what it stops |
| Commands keep reading everything but the secret folders on Windows? | Yes: Windows cannot limit reads without an administrator's setup |
| Close the network? | Not in this phase: it needs an administrator's setup on Windows |
| And on Linux, where commands have none today? | Open too, as on Windows (2026-11-29, step 23.8c): a command can then send out what it reads |
| Repair by adding a right rather than taking ownership? | Yes: it changes the least |

## 8. The default, and the reinforced choice

Decided by the owner (2026-11-28): **the present sandbox, under the person's own account, stays the default**, and is
improved where it falls short. A profile with a Windows account of its own is added as a **choice in Settings**, for
who wants more and accepts to install it as an administrator.

**What the default still lacks**, and where it is dealt with:

| Lack | Where |
|---|---|
| A place opened for writing is open to every conversation's commands while it lasts (measured, 23.3) | said in the card, and ended with the grant (done, 23.4) |
| A command that cannot work confined runs outside, for one run, once approved (done, 23.5); it can get round the refusal of the secret folders if written to | said on the card; a boundary needs 23.9 |
| A command can write `.git/hooks`; marks and rights stay after the sandbox is off | done, 23.6; the limits are in its journal line |
| A file moved into a prepared folder is refused until the folder is marked again: once per run of the app, and after a refused command (done, 23.6) | the command is run again |
| Redirected caches and settings folders; `ping` fails in the sandbox | dealt with or said (done, 23.7); `ping` fails at the sandbox's integrity |
| Windows' TLS gives nothing to the sandbox, nor to a command let out: `curl.exe`, PowerShell's requests, `.NET`, Cargo's downloads | said (23.7); only a profile with an account of its own may change it: 23.9, to measure |
| Commands read the system's credential store | Studio's keys sealed (done, 23.6c); other tools' credentials: 23.9 |
| Reads are not limited, the network is open | not possible without an administrator on Windows: 23.9 |
| On Windows a command opens the processes of a browser's own sandbox, and could take what a page has, a sign-in included | said (23.8h's design); 23.9, to measure |

**The reinforced profile** (23.9), as intended; its design is written when its measurement is done:

- *Settings > Environment*, where commands run: on this computer · **Sandbox** (default) · Reinforced sandbox.
- One administrator confirmation installs it: the account or accounts, their passwords kept where the system keeps
  secrets and never shown, and the firewall rule that closes the network.
- The lesson of this phase binds it: **every folder it is given also gives the person full control of what is made
  there**, so that no file ends up out of their reach, and the default sandbox can still prepare the folder.
- To measure before designing: `git` on files another account owns (it refuses a repository it takes for someone
  else's), the person's tools and settings as seen from the other account, the time to give rights to a large folder,
  an account without administrator rights on a managed machine, and whether two conversations can be kept apart while
  Git Bash and `npm install` still work (23.3: a write-restricted token does the first and breaks the others).
- To look at first: how Codex does it (`references/agents-cli/codex`, `windows-sandbox-rs`, Apache-2.0), under the
  copying rules of `AGENTS.md`.
- Linux needs no such profile for reads and the network: Landlock and seccomp do both (ADR 0015).

## Journal

| Date | Step | What was learned |
|---|---|---|
| 2026-11-30 | 23.10, built | With the real host and sidecar on a throwaway project of 31,271 files on the hard disk: commands may start **1.0 s** after the first preparation begins (the files made within the hour, so partly in memory), 0.30 s at the next launch with no heavy folder walked, and switched off after 4.7 s no mark and no entry stays. Removing one part at a time showed that a folder found unmarked and prepared again, then cut short, was taken as prepared at the next launch: its record is now dropped first. Linux showed the new `plan` code unused there. Windows: `cargo xtask check` (1539 tests) and the standing check, 45 of 45; Linux: 1545 tests and the standing check, no failure, 14 not run (Windows only, or the tool absent). One test of `seshat-cli` (skills in the system prompt) failed once under load and passed in the next runs. Not measured: a cold disk, the owner's own project, a dependency folder of real size prepared on demand. |
| 2026-11-30 | 23.11, measured | A marked folder's programs start low for the person too. Only the program file's label counts; giving the ones already there the medium label holds against a confined command. Labels on folders alone looked like the cure and gave two different results from one run to the next until the order of creation was tried: they are not to be relied on. Throwaway folders removed; nothing changed in the product. Not measured: a cargo or npm build of a real project outside the sandbox after preparation. |
| 2026-11-30 | 23.10, a way without marks | Neither holds today ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-file-brokering.md)): the file broker's rules are added at once, without elevation, and give an AppContainer nothing; Microsoft's newer process container is undocumented, and reported to fail on this machine's very build. The marks stay the default. Its SDK was not run: it waits for the owner's agreement. |
| 2026-11-30 | 23.10, measured | Throwaway trees on the hard disk and the SSD, today's sidecar and two other ways (table in the design); the trees removed after. The figures had come from an SSD or from memory: a first preparation on a hard disk had never been timed. Not measured: a cold disk (it cannot be emptied from memory without an administrator) but for the owner's own seven minutes. Nothing changed in the product. |
| 2026-11-28 | design | Read: the sidecar, its protocol and spikes, the host's sandbox, `request_permissions`, and how Codex handles Windows (`references/agents-cli/codex`: an administrator's setup with accounts of its own, writable folders per token, escalation asked per command). Measured: labelling 50,000 files costs about 6 s each time. Nothing was changed on the owner's folders. |
| 2026-11-28 | 23.1 | Built: `check`, `repair`, `unrepair` in the sidecar, the host's record, the routes, and Studio's notice in a project's conversation and page. A test showed that a handle asking for attributes alone does not stop a folder from being renamed: the repair holds it asking to list it. A repair runs Windows' `icacls` elevated, never our own program. `check` on the owner's project, which writes nothing, answers `needs_repair`. Sidecar: 48 tests; root: format, Clippy, 1,423 tests and the documentation of every crate but `seshat-web`; page: 151 tests; seen in a headless browser on throwaway folders, the undo included. Not tried: the administrator prompt itself, and a command in the repaired folder. |
| 2026-11-28 | 23.1, closed | The owner repaired the project from Studio and commands run in it. It took long: the new right reaches every file of the folder (the 2026-11-02 spike measured 17.5 s for 50,000), then the first command marks them. The owner asks that people not be left waiting: 23.2 prepares a folder when its project is opened, outside any command, and says so. The former desktop app had the same sandbox on (`project`, read from its own settings) with the same grant: this folder, made by another program's account, would have stopped it too. |
| 2026-11-28 | 23.2 | A marked folder is no longer walked before a command; the host prepares it apart, commands wait for that alone, and run in four sessions at most. Measured on 150,000 files with the release sidecar: the first preparation 56 s, a second marking 40 s, a command with a 5 s limit succeeded behind them; on the prepared folder a command took 31 ms (median of 20) against 95 ms on the machine; two commands of 2 s ended in 2.3 to 2.5 s; the next run of the app started its first command in 66 ms. A file moved into a marked folder keeps its label until the folder is marked again, which the app does behind the commands once per run: a command that meets it before that is refused it. `ping` does not work in the sandbox. Sidecar: 49 tests; root: format, Clippy, 1,427 tests and the documentation of every crate but `seshat-web`; page: 154 tests; the notice seen in a headless browser. Not yet tried by the owner in Studio. |
| 2026-11-29 | 23.3 | Measured on throwaway folders, on a data volume and in the profile: the present identity passes four of the five conditions and does not keep conversations apart. A write-restricted token, as Codex's, starts now and keeps them apart, but reads a refused folder (Windows checks its identifiers for writes only), stops Git Bash and fails `npm install` (`spawn EPERM`). Removing *Authenticated Users* from our token does not separate them: marking a place grants the person's account, which must stay for commands to read the profile. Choice: the present identity stays. Seen on the way, for 23.7: a first `npm install` of 14 packages with an empty cache took 2 minutes in the sandbox, not compared with the machine. No product code changed. |
| 2026-11-29 | 23.4 | The file tools and the commands follow one list: the grants of the conversation. A file tool that needs a place raises the card itself; protocol 1.3 gives a command the folders allowed; a folder marked for a grant is recorded and released once no grant covers it, what commands made in it included. Checked with the real sidecar: after one approval a file tool and a command wrote the folder; after the turn, the command was refused both a new file and the one already there. On 50,000 files, marking took 10 to 11 s and taking the mark back 16 s, behind the commands: a large folder allowed "for this turn" pays both at each turn. The account's own entry that marking may add stays until 23.6. In Studio, the card took the place of the agent's previous question (old text, old options) and came back after the answer: both fixed. Found and not fixed: a call of `ask_user_question` with two questions shows only the second, and the turn never ends. The Linux lint of the sidecar, broken since 23.1, is repaired. Root, before another session's commit to `seshat-web`: format, Clippy, 1,439 tests and the documentation of every crate but `seshat-web`; sidecar: 51 tests on Windows, 29 on Linux (WSL); page: 156 tests; seen in a headless browser with a scripted model. Not yet tried by the owner in Studio. |
| 2026-11-29 | after 23.4 | The two questions of one call are now answered one after the other in Studio, and the turn ends (158 tests of the page; seen in a headless browser). |
| 2026-11-29 | 23.5 | Measured first: the same restricting identifiers at the person's integrity write anywhere, with the person's tools and settings, and are still refused the secret folders, with what they start; resetting the rights of a folder above takes the refusal off and the file is read ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-outside-confinement.md)). On Linux the kernel holds it (read, copy, move and link refused), and a file made beside a refused folder cannot be read back. Built: protocol 1.4, a refusal a command took off written again and said; the host's `run_outside_sandbox`, whose card comes in every mode with no approval before it, refused in read-only and plan modes and where nobody answers; a command let out waits for no folder, so it runs where the sandbox cannot work. Repaired on the way: an automation's run waited until its time limit on any question, the access card of 23.4 included. Checked with the real sidecar: denied, nothing runs; approved, it writes outside and does not read the refused folder. At the commit before the card's fences: format, Clippy, 1,447 tests and the documentation of every crate but `seshat-web`; sidecar: 52 tests on Windows, 30 on Linux (WSL). Not yet tried by the owner in Studio. |
| 2026-11-29 | after 23.5, asked by the owner | In Studio, commands are in code colours and no longer bold, a Python or Node program inside one in its own; the opened view shows how the command ended, its output, its errors and what was refused. It had shown no output since the host's shells: it read the former engine's form. Checked: the card tests of the host, the page's 166 tests; seen in a headless browser in both themes. |
| 2026-11-29 | 23.6 | Denying the refusal identifier on a file is not enough: its owner gives itself the right back, and the folder's own right deletes it; an *owner rights* entry and the folders above close both (24 attacks held, [spike](../../sidecars/seshat-sandboxd/docs/spike-windows-guarded-files.md)). Found while building: a `.git` that is a file named the hooks and was open; on Linux, of two commands at once, the second put back what the first had planted (reproduced by a test, then fixed); an app started with the sandbox off asked the host nothing, so what was written stayed; the page said Landlock after the switch. Checked: with the real sidecar through the host, a confined command plants no hook, changes no Git configuration or instructions, and with the sandbox off no folder keeps its mark or guard; the sidecar's 59 tests on Windows and 36 on Linux (WSL), 1,462 tests of the workspace before the Linux fix, the page's 166; Settings seen in a headless browser. `cargo xtask check` stops on another session's `seshat-web` (format, then docs): the other steps passed. Not tried: a drive without rights, a file really moved in. Limits: Git commands that write `.git/config` need to be let out (`push -u` succeeds without recording); not guarded are the hooks of a repository made in a subfolder, a `core.hooksPath` folder, and, for commands, `.git/modules`; what Windows cannot hold (a file not there yet) and everything on Linux is put back only when the command ends, so while a long one runs (a background job, a language server) a planted file is there, and what the person or an approved tool writes to such a file is moved aside at that end (asked of the owner); a sidecar that is killed puts nothing back; folders marked before 23.6 keep the account's full-control entry. |
| 2026-11-29 | 23.6b | Putting a file back to what was cannot tell who wrote it: the runtime says what it wrote for the person, with its content, so that a command writing over it afterwards is still undone. Checked with the real sidecar through the host: instructions written by the file tools while a confined command runs stay, and what that command wrote over one of them is put back and kept beside; the sidecar's 60 tests on Windows and 38 on Linux (WSL), 428 of the host, the server and the command line. Still undone when a watching command ends: what the person writes with their own editor, and what a command let out writes. |
| 2026-11-29 | 23.7, measured | Through the product's own tools: git without hooks, npm, a dev server, uv, go and cargo without dependencies work; `pip install` never answered (Python loops on a cache it may not write: redirected, fixed); Windows' TLS gives nothing to the sandbox's identity (`curl.exe`, git as installed, cargo's downloads, PowerShell's requests), nor can a command let out use it; Git's hooks and local repositories fail while another Git Bash runs. **Found: a confined command reads the system's credential store**, where Studio keeps the models' keys and the GitHub account's (measured with a throwaway credential, removed; no other was read). It is so since the keys moved there (14.9f3); the refused folders never covered it. |
| 2026-11-29 | 23.6c | A store every program of the account reads can only be made to hold nothing usable: sealing, and a value not sealed refused once all are, so that a command cannot give the app a key of its own either. Sealing needs the names of what is kept, the host's, since the stores list their entries each in its own way. Checked with the real program, sidecar and Windows store on a throwaway data folder and a fake key, removed afterwards: what an earlier version kept in clear is sealed at start; the app sends the key to its model; a confined command reads the sealed value only, is refused the key's file and the app's memory, and the file tools are refused the file; a value planted afterwards is ignored. Linux: the program's sealing tests and lint in WSL; its keyring was not tried. Left: other tools' credentials stay readable until 23.9. A credential written with another persistence than the app's sits beside it (met in the trial). |
| 2026-11-30 | 23.8n | Measured first: a tab off the window draws nothing, so a click and a picture failed unless the panel showed it, and no view can be placed under the page, the others being drawn above it. Built: a tab not shown stays on the window by one pixel; Electron's own capture is asked while a picture is taken; the panel opens for the Playwright server's tools, once a turn; a new tab goes to the conversation on screen. The trial's own window passed and Studio's did not: there a tab wholly under another at the corner stops drawing (no frame, against 30 for the one above), so the tab the agent calls is raised. Found on the way: the page forgets the tool in use between two calls, so the panel would have opened again at each. Checked: 16 shell tests and 169 page tests on Windows, 12 of the shell's on Linux; 18 parts removed one at a time each fail a test; in the trial's window, nine states of the panel and the window pass, a minimized window included, whose picture failed before; in Studio with a real model, a click and a picture with the person on another page, two tabs stacked over the agent's and no panel at any look, then a new turn opening the panel. 23.8m seen there too: switched off, no trace on a project of a data volume; on again, it is ready; off, no trace. Not tried: a window on Linux or macOS, the graphics cost of tabs kept drawing, a person's click on the corner pixel. Left open: a conversation browsing after another shows a new tab while the agent drives the other's. Found, not changed: with a picture in a conversation, the fallback model, which reads text alone, refused the next turn (seen once; the picture stays in the history); the browser server writes its captures in the folder the host was started from, and gives the model a link to a file it cannot read. |
| 2026-11-30 | 23.8n | Closed on the owner's choice: the agent's tab follows the conversation that browses. Measured with the pinned server: every tool asks every tab its title, and only the tab it works on is navigated, sent input, captured or brought to the front, so the relay tells the shell of those calls and the page of the conversation on screen that browses; no tool name or result is read for the tab. Checked: 21 shell tests and 171 page tests on Windows, 17 of the shell's on Linux, the typecheck; 23 parts removed one at a time each fail a test; against the real server, the tab it acts on is the only one told of, none while it connects or reads. In Studio with a real model, three conversations: the first opens a page; the second clicks without navigating and its panel shows that page, gone from the first; a third that only reads takes it too; back in the first, a navigation brings it back, with no empty tab beside it. The real folders' rights are unchanged. Found, not changed: a notice at the bottom of the window (the offer of a titles model) hides the whole browser view until it is closed. |
| 2026-11-30 | 23.8m | Found by driving Studio on a folder of a data volume: switched off, a repository's guard stayed, the project could no longer be prepared, and Studio blamed another account. The guard's owner entry left the owner reading the rights alone, so once marking's entry was gone nothing took it back; the standing check worked in the profile, where that right is inherited. The entry now leaves what owning gives, behind the refusal that stops the commands. An earlier guard is rewritten at the next command, and completed before the account's entry is taken off. Tests first: four failed, one with Studio's refusal. Each of nine parts removed fails a test; a first round showed an earlier guard in the profile not held. The new rows of the standing check fail with the earlier sidecar (tried with its wait cut to a minute). Windows: `cargo xtask check` 1,496 tests, standing check 31 of 31; Linux: 23 passed, 2 not run. A folder already stuck takes Repair, with an administrator: not tried. Not covered, read in the code: an earlier guard on a folder granted inside a released one; a kept folder inside a released place may stay marked, having no entry of its own. Found on a real data volume with the earlier sidecar too, not changed: a file moved into a project keeps its label though marked again; below a refused folder, the identity's refusal yields to marking's entry (the product starts no command there). The same trial found, not changed: a click of the agent's browser fails while its panel is closed, and a first tab is not shown in a panel never opened; `request_permissions` is approved on a card showing the access alone; a message holding `$` is drawn as mathematics. |
| 2026-11-30 | 23.9, with an account | Two series, one confirmation each, everything removed. The finding that decides the design: `CreateProcessWithLogonW` gives the command the person's logon identifier, so it opened, read the memory of and ended a process of the person's; with that identifier deny only in a token made inside the command, all refused. The firewall rule on the account leaves the system's resolver, `ping` and the loopback. First series: two probes of `curl` were mistyped and run again in the second. |
| 2026-11-30 | 23.9, first measures | Without an administrator: an account of its own would read and write every data volume, so limiting reads takes rights changed outside the allowed places; no restricted token tried bounds reads and runs a program (without *Users* none starts; `ALL APPLICATION PACKAGES` is refused as a restricting identifier). One entry on 50,000 files costs 3 to 9 s. Codex's accounts are members of *Users* and its read entries only add. This machine already holds accounts of two other tools' sandboxes, not touched. No product code changed. |
| 2026-11-30 | 23.8l | The gap was wider than seen after 23.8e: a confined command too wrote in a refused folder inside the project. Refusing the changes on the refused paths stopped that, but a command let out still deleted or replaced a refused file through the folder above; the owner chose to refuse that removal there too. A folder whose rights are written alone must be kept from inheriting if it was, as a profile is. One test promised that a confined command writes in a folder below a refused one: the owner chose that no command starts there, as on Linux. The new rows of the standing check fail with the earlier sidecar; each part removed fails a test (11). Standing check: Windows 28 of 28, Linux 23 of 24 (one without object); Windows `cargo xtask check`: 1,496 tests; the rights of the refused folders and of those above them, read before and after, unchanged. |
| 2026-11-30 | after 23.8e, Windows | Asked whether Linux's gap is also Windows'. Measured on a throwaway folder: let out, a command overwrites a file in a refused folder and adds one, while the card says those folders stay refused; the refusal denies reading only (23.5 measured reads). Confined, nothing is written. Nothing was changed: the owner decides ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-outside-confinement.md)). |
| 2026-11-30 | 23.8e | It was worse than reads: since 23.5 a command let out moved and removed a refused folder, and failed at most things in the home folder, its read rules leaving out the folder that holds a refused one. Covering the refused paths and keeping those rules fixed the first only. The owner chose that the tools work: covered by mounts, the command reads and writes everything else, and the eleven uses tried work, as root and as an ordinary user; where mounts are refused, the old rules apply to writes too, and a command that fails says why. Each part removed fails a test; the new row of the standing check passed without mounts at first, because it looked for a word the error message repeated. Limit kept: `ssh` for an ordinary user where root owns a file of `/etc/ssh/ssh_config.d`. Standing check: Linux 22 of 23 (one without object), Windows 26 of 26; Windows `cargo xtask check`: 1,496 tests. |
| 2026-11-30 | 23.8d, and 23.8 closed | Before, on Linux with every tool of 23.7 there: 13 checks pass and 7 fail, each on a cache in the person's home (npm, uv, Go); Cargo builds what is downloaded and cannot keep what it fetches. Built as designed. Checked: `cargo xtask sandbox --live` on Linux (WSL, root), 430 tests and 21 checks of 22, the one not run being about the preparation of folders, which Linux does not do, with uv, Go and a Python of a folder of the trial's own and the system's Node 18; on Windows the same command, 449 tests and 26 checks of 26, the person's protected folders unchanged by it, and `cargo xtask check`, 1,496 tests. After a test added to the sidecar and one to the host, on Linux: the sidecar's Clippy and 46 tests, the host's Clippy and its two new tests. Each of the seven parts of the sidecar's change, and the host's saying, taken out, fails a test; the first round showed one not held, a cache folder already open to others, and its test now starts from one. 23.8 is ticked: its command passes on both. Not tried: `pnpm`, `yarn`, `poetry`, an account that is not root, a real model's turn, the CI's manual job on a runner. |
| 2026-11-29 | 23.8k | A first set of measures was thrown away: the trial's home had no `AppData` folders, Chrome never ran, and the trial did not check that the page had opened; it does now. Measured again, the temporary profile stayed and the lasting profile did not lose its cookies. Built: `before-quit` holds the quit until the host has ended, 5 s at most. On the real Studio, closed as a person closes it, a page open in a real Chrome: no temporary profile left (0 of 14, with the sidecar and without; 9 of 10 before); Studio quit 0.18 to 0.73 s after the close, the host having ended by itself, code 0, first (4 of 4 where recorded); a lasting profile kept its cookies, as before (the same spread of numbers, runs alternated); a host frozen by the trial was killed and Studio quit at 5.02 s (3 of 3). Windows: Studio's 8 shell tests (2 new), types and 166 page tests; Linux (WSL): the 2 new tests. The wait, the kill and the closing of the host's input, each taken out, fail a test; the holding of the quit in `main.mjs` has the trials only. No Rust changed. Not tried: macOS, a window on Linux, the end of a Windows session, Studio started again during the wait, an MCP server of the person's under Studio. |
| 2026-11-29 | 23.8j | Taken up as a sign-in that might be lost; read and measured, it was not so by default: these programs drive a temporary profile, and that is what stayed on the disk. Before: left by `run` and `chat` (Windows 6 of 6, Linux 5 of 5 where the browser started) and by the terminal client (Windows 6 of 6; Linux 2 of 3 left after a turn, none of 3 during one, not looked into). Built: the three close the host's browsers as they stop. Checked on HEAD and this step's files, another session changing `seshat-web`: Windows, format, Clippy and 1,494 tests of the workspace with the real sidecar and a real Chrome, and the documentation of every crate but `seshat-web`, whose two links to private items failed before; Linux (WSL), Clippy and the 105 tests of the command line and terminal crates. With the real program and a real browser, on both systems: no temporary profile and no process left after `run` and `chat` (6 of 6) and after the terminal client, left after a turn or during one (6 of 6, its profile there just before). A run's closing and a chat's, taken out, each fail the new test; the terminal client's has the trials only, and none shows that stopping its turn first is needed. A lasting profile is closed by the same call, which keeps its sign-in in `seshat-web`'s test; not tried through these programs, whose pages may not open one of this machine. Found, not changed: Studio quits without waiting for its host (Electron 45, a small program quitting as it does: its child was ended before it had finished in 2 of 3, in none of 3 when it waited), so the 5 s of its `stop`, which 23.8i counted on, may not be given. Not tried: a program killed, macOS. |
| 2026-11-29 | 23.8i | A server killed loses a sign-in on Windows only (measured); ending it through its input keeps it on both systems. The real host on Linux showed what the server alone did not: asked at once after a reload, the next browser found no sign-in while the server before was still ending (5 of 6), so a reload ends the browser's server first. Checked on HEAD and this step's files alone, another session changing `seshat-web` meanwhile: Windows, format, Clippy and 1,493 tests of the workspace with the real sidecar and a real Chrome, and the documentation of every crate but `seshat-web`, whose two links to private items failed before; Linux (WSL), Clippy and 515 tests of the MCP, host, server, command line and terminal crates. The exit criterion, with the host's library driven by a trial program, the pinned server and a real browser (shown on Windows, headless on Linux): the sign-in kept when the program stops (Windows 3 of 3, Linux 3 of 3) and after a reload (3 of 3, 12 of 12), the engine removed while its server ran (3, 3); ended as before this step, lost on Windows (3 of 3). A server that does not end is killed (a server of the tests' own, both systems). Each of 15 protections taken out fails a test. Not tried: Studio, the terminal client as it is left, a Ctrl-C in a terminal, the real browser through the `seshat-rs` program, macOS. |
| 2026-11-29 | 23.8h, closed | The owner ticks it with the Windows limit recorded: the exit criterion holds in full on Linux; on Windows no browser is driven and no refused folder read through one, and a command still opens the processes of a browser's own sandbox, left to 23.9 to measure. Learned: a browser over pipes closes the port without closing the processes a command of the same account may open. The owner asks for 23.8i, the sign-in lost when the server is killed. Nothing run again: the checks are those of the row below. |
| 2026-11-29 | 23.8h, built | The built-in browser is spoken to over pipes, given on Unix by a shell and on Windows by a new command of the sidecar (`pipes`, no new dependency); the Playwright server starts its own browser over a pipe; the docking of the window is removed. Checked: on Windows, format, Clippy and 597 tests of the browser, host, server and command line crates with the real sidecar and a real Chrome over pipes, on the base after another session's browser commit, and their documentation but two links of `seshat-web` to private items, failing before this step; the sidecar's 66 tests on Windows and 44 on Linux (WSL); on Linux 599 tests of the four crates, then, on the new base, Clippy and the 156 tests of `seshat-web`; Studio's types and 166 tests. Each of six protections taken out fails a test. The pinned Playwright server with a real Chrome and the new arguments drives it and nothing listens on a port. The exit criterion, tried with a browser held as the host holds it and a confined command, with the same search unconfined as a control: Linux, no port and none of 52 descriptors of the browser opened (25 unconfined); Windows, Chrome and Edge, no port, the pipes held by the sidecar and the browser's main process alone, neither openable, **but the command opens the processes of the browser's own sandbox** (12 of 17 for Chrome, 3 of 20 for Edge), none of whose identities may read a refused folder (access check, in the profile and on a data drive). Found, not changed: a sign-in made just before the server is killed is lost; a second server on the profile is refused. Twice, on Linux, just after a build, one browser test (the first started) got no answer within the 20 s a start is given, and passed when run again: a first start of the trial's Chromium alone once took 77 s; that this is the cause is inferred, not shown. Not tried: Studio's screen, a real model's turn, an Edge with an update waiting, a Snap's Chromium, macOS. |
| 2026-11-29 | 23.8h, measured | Windows 11, Chrome and Edge 158, throwaway profiles. Given its pipes as descriptors 3 and 4 by a parent that can (Node), or as handle values on its command line (`--remote-debugging-io-pipes`), the browser answers over them and listens on no port; the redirections of `cmd.exe` do not carry them. Firefox with one client holding its session refuses a second one the session and every command, `browser.close` included, and goes on serving the first. Not measured: the Unix way, and a confined command against a browser over pipes. |
| 2026-11-29 | 23.8c | The sandbox an app ships now opens the network at each start (`sandbox_prepare`): no page offers the choice, so a stored *no* was an earlier version's. Checked: Windows, the whole `cargo xtask sandbox --live` (63 tests of the sidecar, 374 of the crates, 26 checks of 26), the machine's refused folders unchanged by the run; Linux (WSL), 44 and 377 tests, then 11 checks pass, 3 fail on `npm`'s cache (23.8d), 7 not run: Git over HTTPS and a server asked by a second command now pass, and through the real sidecar `npm install` from the registry, its cache kept in the project, fails with the network closed (`EAI_AGAIN`) and succeeds open. Found, on Windows, and not changed: **a confined command, refused a folder, reads it through a browser started as the host starts its own** (headless, its flags, a DevTools port): 23.8h; on Linux this opens with the network (not measured there). Also found: the settings' text of the sandbox speaks of Windows' credential store on Linux too. And the test of 23.8g had started the machine's Chrome, a window each run, because its server was recorded as `playwright`: fixed, its profiles removed from the temporary folder. |
| 2026-11-29 | 23.8g | The tool is wrapped in the host whatever server offers it, its name cut or not, and the turn's policy allows exactly the tools so wrapped, so that the card is the only question. A card is only worth what it shows: a file as the code, a code too long to read, and characters that hide or reorder it are refused before anyone is asked, and the server is given the approved code alone. Checked: the card's own tests, and through the host with an MCP server of the test offering a tool of that name, in *Autonomous*, *Smart* and *Ask* (one card, no approval before it, the code run only once allowed) and *Read-only* (no card, nothing runs); each of five protections taken out fails a test. An approval asked before the card first showed as a test that waited for ever: it now waits 30 s. Host: format, Clippy, 295 tests and its documentation. The pinned Playwright server's own tool takes `code` as given here. Not tried: the card on Studio's screen, a real model's call. Not covered: `seshat-rs chat`, which runs the servers of its own file. |
| 2026-11-29 | 23.8f, the window | Studio opens no DevTools port; its relay answers on Electron's debugger of the browser view's tabs, behind a secret of the start, which the host gives the Playwright server in its environment and records nowhere. Checked with the relay's tests (each of its six protections, taken out, fails one), and with Studio's own browser view and relay in a window of the trial's own, driven by the pinned Playwright server with the address in its environment only: tabs listed (the window not among them), navigation, snapshot, typing, a click and its effect, a screenshot, a tab opened with the panel hidden without covering the window, a page closing itself, a tab closed by the agent, and 7 raw calls at the window or a file, none allowed; Electron listens on the relay's port and the trial's only. The former code, run the same way, fails the same on a screenshot with the panel hidden (not a change), and could not open a new tab ("Not supported"), which now works. A window off the screen draws no frames on Windows: a click waits for ever until the trial turns that detection off. Found, not changed: the Playwright server offers `browser_run_code_unsafe`, which runs code in the server's process, outside the sandbox. Studio started whole on throwaway data (its window off the screen, no sandbox): no debugging switch, neither the token nor a secret address on any command line, a Playwright server recorded as before started without its old address, and no port listening but the relay's and the host's, the relay answering nothing without its secret. The host: format, Clippy and 290 tests (its sandbox tests skipped, no sidecar named). Not tried: a conversation's turn driving the browser inside the whole app, Linux, the packaged installer. The 22 refusals the test runs had left on the owner's folders were removed with the owner's approval; every other right is as saved before. |
| 2026-11-29 | 23.8f, the token | The host reads it from its input (`--token-stdin`) and no longer prints it; Studio gives it that way. Checked: the crate's tests on Windows and the tests of `serve` on Linux, and Studio's own start of the built host on a throwaway folder, whose command line, read by another program, does not hold it. The page keeps it in memory only. **For the DevTools port, measured** with a hidden Electron 45 and the Playwright of the pinned server (`playwright-core` 1.66 alpha): a relay on `webContents.debugger` serves it with no port besides its own (pages, a frame of another site, tabs opened and closed, the accessibility snapshot; a screenshot only with the window shown), and **its filter is what keeps the window out**: without it, a tab's session lists the Studio window, attaches to it and reads it, and opens files of the machine. Found on the way and fixed: the test of `serve` wrote the sandbox's refusals for a throwaway identifier on the machine's real secret folders whenever `SESHAT_SANDBOXD` was set, as `cargo xtask sandbox` does; 22 identifiers are on the owner's folders, left until the owner says (they take no right away: nobody holds them). |
| 2026-11-29 | 23.8c, before | Measured through the real sidecar with a process of the trial's own holding made-up tokens, on Windows and WSL: a confined command **reads another program's command line** on both, token included, and cannot read that program's environment (Linux refuses it; Windows refuses to open the memory that holds it). **On Windows it connects to the program's loopback port**; on Linux it cannot today, and can once the network is allowed. Read in the code, not played: Studio's host takes its token on the command line and answers any request that shows it, the sandbox's setting included; Studio's window has an unauthenticated DevTools port. So the open network of Windows is already a way out of the sandbox (23.8f), and 23.8c is held. |
| 2026-11-29 | 23.8b | Landlock cannot take a path out of an allowed folder, so such a path is covered by a mount in a namespace of the command's own, before Landlock. Measured first: a working directory entered before the mounts reads what they cover, so it is entered again; the folders above are held, else a command renames one and reads at its next run. Checked on WSL (kernel 6.6) through the real sidecar, as root and as an ordinary user: its 16 tests over the protocol, the two new ones trying reading, copying, linking, moving, unmounting, a namespace of the command's own, `/proc`, and the system call that copies a tree without its mounts. Each of the four protections taken out in turn makes a test fail (root's capabilities are the one that stops that system call). With user namespaces refused, the command does not run and names the path. The standing check's refusal row now passes on Linux: 9 pass, 5 fail (network, `npm`'s cache), 7 not run, behind 368 tests of the crates; a command there started in 13 ms with a refused folder to hide, against 4 ms outside (7 and 11 ms in two earlier runs that hid nothing). Sidecar: format, Clippy and tests on Windows (63) and Linux (44). Found and not changed: a command let out writes in a refused folder on Linux. Two runs misled by one trap: a shared build folder kept the binary of another copy of the sources (a trial's sidecar, then `xtask` with the removed copy's path built in, which now asks cargo where the repository is). Not tried: a system that refuses the namespace by AppArmor itself (simulated with its limit at zero), a kernel other than WSL's. |
| 2026-11-29 | 23.8, built | One command, `cargo xtask sandbox [--live] [--files <n>]`, and a manual job of the CI, not yet run on a runner. **Windows, `--live`, passes**: the sidecar's checks (63 tests), 365 tests of the sandbox, host and command line with the real sidecar, and the 26 checks (20,000 files prepared in 3.2 s behind a command limited to 2 s; a command starts in 48 ms against 99 ms on the machine, median of 20; two commands of 2 s end in 2.07 and 2.10 s; the next run's first command in 0.07 s; switched off in 7.2 s). With the guard of refused folders taken out of the sidecar, it failed and named the two refusal checks (2,000 files, without `--live`). **Linux (WSL), `--live`, fails**: the sidecar's 38 tests and 368 of the crates pass; of the checks, 8 pass, 6 fail, 7 are not run (nothing is prepared there; no `python3-venv`, `uv` or Go). Three causes: **a command reads a refused folder** inside the project or under `/tmp` (23.8b); no network, unsaid (23.8c); `npm` cannot write its cache (23.8d). With the network opened by hand for one trial, 10 pass and 4 fail. Found outside the sandbox, not fixed: `seshat-rs serve` opens the desktop's keyring before it prints its address, so with a locked keyring it waits for the person's dialog without limit, and its test reaches that real keyring (88 minutes in one Linux run until the dialog ended; 14 s with no session bus). The first failures of the suite were its own: a bare repository's branch, timings that counted the turn's start, a data folder in `/tmp`, a package published a minute before. |
| 2026-11-29 | 23.7 | Most failures had two roots: Windows' TLS, which no restricted identity gets, and Git starting the shell of its install. The first is only avoided where a tool brings its own TLS (Git told to), else said; the second is fixed by holding Git in the private copy. `pip` looped for ever on a cache it could not write, as any Python program may. Checked through the product's tools with the release sidecar: hooks, aliases, local and HTTPS Git from bash and PowerShell, no credential given to a confined Git, Cargo offline from the person's cache, pip; each remaining failure said in the result with what to do. The whole workspace: lint and 1,469 tests; format and documentation stop on another session's `seshat-web`; one test of `seshat-agent` (spans) failed once among the others and passed five times alone. Not tried: `dotnet`, Java, `pnpm`, `yarn`, `poetry`; a machine with no other Git Bash; Cargo's credential files refused (none here to try). |
- 2026-12-01 (23.12, built and tried, waiting for the owner's word): a question of the host carries
  `seshat_human::Authorization`; the server names such a prompt `authorization` and sends what it is about; Studio keeps
  it beside the answer being written (it is no block of the conversation, so it leaves no row) and draws the card of an
  approval. A kind or a shape the page does not know is asked as the question it also is, so that a newer host is still
  answered. Tried in the owner's window: access to a folder made for it (allowed for the turn, the file written), a
  command outside the sandbox and code in the browser's server (both refused, nothing ran), then a question of the
  model, in its panel as before. `cargo xtask check` passes (1577 tests), the page's 243 tests and its build, the host's
  and the server's tests concerned on Linux; twenty parts removed one at a time are each caught. The answer's removal of
  the card is in the page's hook, with no test of its own: seen in the window.
- 2026-12-01 (23.12, done): the owner accepted the card. The trial folders and conversations of 25.5 and 23.12 were removed.
- 2026-12-01 (23.11, built, waiting for the owner's trial): the sidecar gives the medium label to the unlabelled
  programs before it marks a folder, and `prepare-alone` marks no program; the host never prepares a `target` beside a
  `Cargo.toml`, named or not, recorded by an earlier version or not; Studio's list of prepared folders says what stays
  restricted. `cargo xtask check` passes (1579 tests), the page's 243 tests and its build, on Linux the host's tests,
  the standing check's build and the sidecar's tests; fourteen parts removed one at a time are each caught, and the
  standing check's two new rows fail with the sidecar from before. Time added to a first preparation: not seen, hidden
  in the variation between runs (20,200 files on the hard disk, in memory, 1.1 to 6.4 s before, 1.6 to 3.1 s after).
  The standing check on Windows does **not** pass whole: 35 rows pass, 2 of 23.2 fail on time, the same with the
  sidecar from before. Cause: since 25.4 each shell command lists the folder's changes before and after it; taken out
  for one run, 37 rows pass and 10 are not run (a command's median 47 ms instead of 1.5 s, in a repository of 20,000
  untracked files). Not tried: the owner's repository, which keeps its old marks until the sandbox is switched off and
  on, and a cold disk.
