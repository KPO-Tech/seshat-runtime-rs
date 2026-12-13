# Phase 25 — The files of a conversation, as the person's editor shows them

Status: **done 2026-12-01**, rules agreed with the owner the same day; 25.1 to 25.5 accepted by them, 25.6 (what 25.4
cost each command) passing its exit criteria. Taken after phase 22's panel and before [23.11](phase-23-sandbox.md), as
the owner ordered. One step at a time (`AGENTS.md`).

## 1. What the owner asks (2026-12-01)

A **Files** button in a conversation, beside the browser, GitHub and terminal ones. The changes shown as VS Code shows
them: names coloured in the tree, bars beside the lines in the file, no `++`/`−−` there. In the chat, a write or an edit
unfolds its diff, `++`/`−−` as today. What a command (`bash`) wrote counts like the rest. The file listed at the end of an
answer opens as a file, with its marks.

## 2. Today (read in the code, 2026-12-01)

| Matter | Today |
|---|---|
| The way in | no button: the Files panel opens from a tool's row or from the end card, its tree hidden |
| A write or an edit in the chat | its row opens the panel; nothing unfolds in the chat |
| The end card | opens the diff of the **last** call on the file, so a card saying "edited" can open a panel saying "written" |
| What a command changes | seen nowhere: the card and the panel read the write and edit tools alone |

## 3. The rules (agreed)

**Compared with the last commit**, staged or not, files git does not track included, as VS Code does. So the person's
own changes show too, and a commit clears the marks.

| Case | In the tree | In the file |
|---|---|---|
| A new file | name **green**, `N` | no bar |
| A changed file | name **yellow**, `M` | bars beside the lines |
| Lines added | | a **green** bar |
| Lines replaced | | a **blue** bar; a click shows the text there was |
| Lines removed, nothing in their place | | a small **red** triangle |
| A removed file | name **red**, struck, `D` | what it held, marked removed throughout |
| A renamed file | name **yellow**, `R`; the former path in the letter's bubble | bars beside the lines |
| A folder holding changes | a coloured dot | |

A **Differences** button (`±`) shows the file's `++`/`−−` against the last commit on demand.

**In the chat**: a write or an edit unfolds its diff in place, with "Open in Files". Under a command, the files it
changed. The end card lists every file changed during the answer, commands included, and opens the file with its marks.
A web page keeps opening live, as today.

**No repository** (a conversation outside a project, a project without one): the files are shown and no change is marked,
as VS Code does; Git's icon, struck, on the panel's line says why.

**One line at the top, nothing more**: no header over the file (the tree names it) and no sentence under the line. Git's
state is an icon with the number of changed files, its words in a bubble; the file's buttons (differences, word wrap,
source of a page, the system's program for a document) are beside the window's. The tree is at its narrowest until
dragged.

## 4. Design

**Host** (read only, no graphical type):

- `folder_changes(folder)` → `{state: repository|no_repository|no_git, files: [{path, kind: new|modified|removed|renamed,
  from?}], truncated}`: `git diff --name-status -z --relative HEAD` for what is tracked, `git ls-files --others
  --exclude-standard -z` for what is not; before a first commit, every file is new. At most 5,000 files, the cut said.
- `file_changes(folder, path, from?)` → `{kind?, before?, marks: [{kind: added|replaced|removed, line, lines, before}],
  binary, too_big}`, from `git diff -U0 HEAD -- <path>` and `git show HEAD:./<path>`. A file over 1 MiB, or not text,
  says so. Nothing of the working file is returned: the page reads it as it does today.
- Safety, what a repository's own configuration could make `git` run: `core.fsmonitor` and hooks off, no external diff
  nor text conversion, the filters it names replaced by the person's own setting of them (or by nothing), submodules not
  looked into, nothing fetched (no transport allowed). A filter the person's configuration names runs as it does in their
  editor. Also: literal pathspecs, `GIT_OPTIONAL_LOCKS=0` (nothing written, no index refreshed), limits of time and size,
  a path that stays inside the folder, and nothing read of a path the sandbox refuses nor of the host's secrets.
- Routes: `POST /api/v1/files/changes` `{workspace_path}` and `POST /api/v1/files/diff` `{workspace_path, path, from?}`.
  No new dependency: `git` is run, as for the git state today.

**Studio**: the Files panel drawn as Source in the GitHub panel (the same `FileTreeView` and `FileContentView`), the
tree given the marks and the removed files, the viewer the bars and the switch; read again after each tool's result and
when the window comes back. A title bar button; the width of the browser's panel.

**A command's changes** (25.4): where the folder has a repository, the host reads the list of changed files, with
their size and time, before and after each call of a shell (`bash`, `powershell`, the way out of the sandbox) or of a
sub-agent waited for, by the main agent. What differs between the two is the call's: made, changed or removed, at most
200 files said. It is kept with the session (`<session>.changes.json`) and given with the call's result, live and when
the conversation is read again (`metadata.changed_files`). The row and the end card read it.

**A project that is followed** (25.5, decided by the owner 2026-12-01: an empty project is given a repository by
itself; for one with files the agent proposes and the person decides). Local only, nothing is sent anywhere.

- *Empty* is a folder with nothing in it but what the system leaves (`desktop.ini`, `.DS_Store`). When such a folder is
  added as a project, from the Projects page or from a conversation, the host runs `git init`: no commit, so every file
  shows as new until one is made. What commonly holds secrets or is built (`.env*`, keys, `node_modules`, `target` and
  the like) is listed in the new repository's `.git/info/exclude`. No hook nor template runs.
- *With files*: the host makes and commits nothing. In the project's settings (the dialog that opens when it is added)
  and from Git's struck icon on the Files panel, a button puts a request to the agent in an input, for the person to read
  and send: look at the folder, propose a `.gitignore` and what a first commit would hold, leave secrets and built
  folders out, and write nothing before their agreement. The commands then go through the permissions as any other.
- Never offered: a folder already inside a repository; the person's home folder or one holding it, a drive's root, a
  system folder, a folder kept out of reach; a machine without `git`; a conversation outside a project.
- Routes: `GET` and `POST /api/v1/projects/{id}/follow` (the second only does something for an empty folder).

## 5. Steps

- [x] **25.1 The host reads a folder's changes** and one file's marks (done 2026-12-01). *Exit*: tested on real
  repositories: new, changed, removed, renamed, staged, binary, a name that is not ASCII, a folder inside the repository,
  no commit, no repository, and a repository whose configuration names a program for `git` to run.
- [x] **25.2 The Files panel**: the button, the tree with its marks, the file with its bars, the Differences switch
  (done 2026-12-01 with the owner). *Exit*: tried in the owner's window.
- [x] **25.3 The chat**: a write or an edit unfolds its diff; the end card opens the file (done 2026-12-01 with the
  owner). *Exit*: the same.
- [x] **25.4 A command's changes** in its row and in the end card (done 2026-12-01 with the owner). *Exit*: the same,
  with a command that creates, changes and removes files.
- [x] **25.5 A project that is followed**: an empty one at once; for one with files, the agent asked to propose it
  (done 2026-12-01 with the owner). *Exit*: tested on real folders (empty, already in a repository, refused places, a
  folder with files left alone), then tried in the owner's window on a folder made for it.
- [x] **25.6 Following a command's changes costs it no wait** (asked by the owner 2026-12-01: found while checking
  23.11, each shell command waits for two readings of its folder). Measured first, then designed, the design agreed
  before the code. *Exit*: set by the agreed design. Done 2026-12-01: about 0.3 to 0.45 s for a command in the owner's
  repository instead of 1.1 s; the 90 ms of each process stay, for a step to come.

**Limits**: no history but the last commit; a submodule shows as changed when its commit changed, without its files; a
repository inside the folder that is not a submodule is not listed; a file taken out of the index and still there shows
as changed, without bars; a repository whose configuration names a filter the person has not set is compared without it,
so its files may show as changed; without `git` on the machine there are no marks, and the panel says so. A command's
list: only in a repository and only the session's folder (not a worktree it entered); nothing for what a command left
running in the background changes later, for a sub-agent not waited for, or for a call interrupted before its end; what
the person changes while a command runs is counted with it; ignored files are not seen.

## 25.6 design (agreed 2026-12-01)

**Measured** (Windows, the owner's machine, 2026-12-01). The watch reads the folder twice for each shell command. One
reading runs `git` five times, one after another (`rev-parse`, `config`, `rev-parse`, `diff`, `ls-files`).

| One reading | Time |
|---|---|
| The owner's repository (1,920 tracked files, hard disk), warm | 0.47 to 0.61 s (the first 1.15 s) |
| A repository of 3 files, SSD | 0.58 to 0.87 s |
| 20,000 files `git` does not track, no commit, SSD (nothing is said: the list is too long) | 2.8 to 3.5 s |
| The `git` commands of one reading started plainly, owner's repository | 15 to 40 ms each |
| `git --version` started by the host, and plainly | **110 ms** and 17 ms |
| The same in a job as the host starts it, alone | 106 ms, of which starting it 74 ms |

So a command in the owner's repository waits about **1.1 s** for the watch. Two causes: ten processes for each command,
and about 90 ms the host adds to **every** process it starts on Windows, commands included: the library that puts a
process in a job (`process-wrap` 10.0.1, and its latest 11.0.0 alike) resumes it by listing every thread of the machine
(7,230 then).

**Agreed**, for this step:

1. **A reading is two processes**: the filters of the configuration, then one `git status` for the repository, its
   commit, the tracked files and the others. Same lists as today, same protections.
2. **A folder whose list is too long is not read again** until the app starts anew: nothing is said of it anyway.

Computed from the figures, not measured: about 0.5 s for each command in the owner's repository instead of 1.1 s, and
nothing after the first reading where the list is too long.

**Not taken**: the reading after a command serving as the one before the next, when no other call came between. It
would halve what is left; what the person changes between two commands of an answer would then be listed under the
second.

**Not in this step**: the 90 ms of each process. Taking it away needs either a few lines of `unsafe` code (forbidden in
the workspace today, `AGENTS.md`), a change in that library, or putting the process in its job without suspending it,
which leaves it an instant to start another outside the job. To be a step of its own.

**Exit**: `cargo xtask sandbox` passes whole on Windows, and in the owner's repository a command waits less than
0.6 s for the watch.

## Journal

- 2026-12-01: asked by the owner with captures of VS Code; the chat's code read (section 2). The owner chose the last
  commit as the comparison, over the start of the conversation proposed to them, agreed the colours and the order.
- 2026-12-01: the owner took the proposal for a folder with no repository: names coloured, no bars, the reason said.
- 2026-12-01 (25.1, built): `seshat-host`'s `changes.rs` and the two routes. Learnt: reading a repository can run its
  programs by more ways than the design named. A filter named in the repository's configuration runs on a plain
  comparison, a submodule's own filter too, and a partial clone fetches a missing object through a command its
  configuration gives; each is closed and tested against a plain `git` that does run it. A filter that fails as a
  long-running process stops the whole command. Turning a repository's filter off alone would also drop the person's own
  setting of the same name (Git LFS installed in a repository), so their value is put back. `cargo xtask check` passes
  (1563 tests); the host's and the panels' tests pass on Linux too (`git` 2.43). Each protection was removed one at a time:
  of 32 removals, a test caught 28 at first; two missing tests were added (a name that reads as a pattern, a removed
  binary file), two options that did nothing on the list were taken out, and the one left uncaught on Windows is the
  second of two settings that both stop a fetch. Not tried in Studio: nothing there calls it yet (25.2).
- 2026-12-01 (25.2, built): the panel replaces the tabs of tool diffs with a tree and one file. Until 25.3, a click on a
  write or edit row opens the file with its marks in place of that call's diff; a call that failed now unfolds its error
  under its row, which the new panel has no place for. The end card opens the file the same way. Page: 227 tests, type
  check and build pass; the shell's 25 tests. Shown in the owner's window on this repository (25 changed files): the
  tree's colours and dots, green and blue bars, the former text on a click, the red triangle with 29 lines removed, the
  Differences switch, a new file, a removed one (a README set aside for a moment, then put back), a file another program
  wrote showing when the window comes back, a folder with no repository with the agent's file coloured, the end card, and
  the GitHub panel's Source on the column now shared. Seen there and corrected: deep names cut to a letter (the tree is
  wider and set in less), "Files" written twice, the file's name cut by the header's buttons. Not tried in the window: the
  refresh after a tool of a running turn (no turn was run), a renamed file, the notices for binary and big files, the
  French words. Building the page here needs the bundler's program copied off the folder the sandbox prepared (23.11), as
  Electron's: `ESBUILD_BINARY_PATH`.
- 2026-12-01 (25.2, done): the owner accepted the panel and asked the tree at its narrowest until dragged, the room
  being the file's; GitHub's Source, on the same column, follows.
- 2026-12-01 (25.2, after the owner's second look): they found the header over the file and the sentence about a folder
  without Git useless, and the whole made more complicated and uglier than it needed to be. Taken out: the file's header,
  its badge and every banner; without a repository nothing is coloured any more (their proposal, in place of what they
  had accepted that morning). Added on their word during the work: a word wrap button, kept on the machine; long lines
  are carried under their text, in the differences too. Every source is now drawn the same way, changed or not. Page:
  226 tests, type check and build pass, the shell's 25 tests; tried in the owner's window.
- 2026-12-01: the owner proposed that a project without a repository be given a local one, and decided: by itself for
  an empty project, proposed for one with files. Designed above (section 4), step 25.5, after 25.3 and 25.4.
- 2026-12-01 (25.3, built): a write or edit row unfolds its differences under itself, "Open in Files" an icon at the end
  of their filename row (alone where there is no line to show: a document, a notebook); a read still opens the file. The
  end card has opened the file as it stands since 25.2. Shown in the owner's window on a conversation of theirs: the row
  unfolded with the panel closed, then the file opened from the icon. Page: 226 tests, type check, build and the shell's
  25 tests pass. Not tried: a row while its turn runs.
- 2026-12-01 (25.4, built): `seshat-host`'s `command_changes.rs`, a hook of the main agent after the person's own. The
  host sent Studio a result's text only, so the end card never knew a command had touched a file; its "new" for a file a
  tool wrote and its counts of lines, which it reads from a result's data, never show either (not changed here).
  `cargo xtask check` passes (1568 tests); the host's and the panels' tests pass on Linux. Each of 12 parts removed one
  at a time is caught by a test. Page: 231 tests, type check, build and the shell's 25 tests. In the owner's window, on a
  folder made for it (a test folder) with their model: one command made, appended to and removed a file; the
  three are listed under it, marked, and in the end card as new, edited and deleted; the deleted one opens showing what
  it held, the changed one with its added line; the lists are still there after the window is loaded again. The command
  ended with an error (its last `ls`), and its files are listed all the same; the model then said nothing had been
  removed, which the list contradicts. Not tried: a sub-agent's changes in the window.
- 2026-12-01 (25.4, done; the end card put right on the owner's word): a file a write tool made said "Edited" with no
  count, the page reading data the host never sent. It now reads what the tool answers (`created`, `replaced`, `appended
  to`) and what it was asked: "New" and the lines of a file made or added to, the lines an edit changed; nothing is
  counted for a file replaced whole. Seen on the way and corrected: an `edit_file` with several replacements showed no
  difference in the chat (25.3's miss). Page: 236 tests, type check, build and the shell's 25 tests; the card of an
  earlier conversation read in the owner's window ("New", +796). Not seen in the window: an edit of several replacements.
- 2026-12-01 (25.5, measured and built): on the owner's hard disk a first commit of 1,000 files of 4 KB took 37 s,
  5,000 took 3 min, 20,000 took 11 min and 500 MB in 100 files 36 s; the time is `git add` writing one object at a time.
  With `core.fsyncMethod=batch` (and `core.fsync=loose-object`), 5,000 took 18 s and 20,000 1 min 45 s, the repository
  sound (`git fsck`); turning flushes off altogether gained nothing there. The limit was set from this. Built:
  `follow.rs`, the two routes, the proposal in a project's settings (the dialog that opens when a project is added) and
  behind Git's struck icon on the Files panel. `cargo xtask check` passes (1580 tests); the host's and the panels' tests
  pass on Linux, where the test of a commit that fails does not run (the account reads every file). Each of 20 parts
  removed one at a time is caught by a test. Page: 236 tests, type check, build and the shell's 25 tests. In the owner's
  window on folders made for it: the empty one given a repository when added; the other proposed (3 files, `.env` and
  `node_modules/` left out) in its settings and from the icon, followed on the click, one commit of the three files, a
  line then written by another program marked. Not tried: a machine without `git` (no test either: the page's words and
  the refusal are there), a refusal's words in the window, the French words.
- 2026-12-01 (25.5, not accepted as it is): the owner does not want everything committed for a folder with files, which
  they expect to get complicated: what belongs in `.gitignore` depends on the project. They ask whether the agent should
  look at the folder and propose it instead. Under discussion; the step stays open. The empty folder's `git init` stands.
- 2026-12-01 (25.5, remade as the owner decided): "the agent does not do it in the person's place, it proposes". The
  first commit, its plan and its limits are gone (the measurements above stay for whoever commits a large folder); the
  host keeps the `git init` of an empty folder, now with the exclusions. The sandbox lets a confined command run
  `git init` in a folder with no repository (23.6's guard keeps a new repository's hooks only).
- 2026-12-01: a removal check made the owner's home folder a Git repository. A test called the host's `follow` on the
  real home, trusting the refusal; the check took the guard out and `git init` ran there. The repository held nothing (no
  commit, object nor index) and was removed 15 minutes later; the full check had failed on it, two tests expecting a
  folder with no repository. Rule since: a test writes only in folders it made, and only reads real places.
- 2026-12-01 (25.5, tried in the owner's window, with their model, on a folder made for it): the button put the request
  in the input of a conversation of the project, not sent. Once sent, the agent looked at the folder (each command
  allowed by card, the `.env` read with its values masked), then submitted a plan: a `.gitignore`, the four files a first
  commit would hold and their sizes, the commands it would run; nothing was written. The plan waits for the person.
  `cargo xtask check` passes (1575 tests), page 236, the host's and the server's tests pass on Linux; nine parts removed
  one at a time are each caught.
- 2026-12-01 (25.5, done): the owner accepted it. Phase 25 is done; a machine without `git` stays untried.
- 2026-12-01 (25.4, found while checking 23.11): the watch of a command's changes costs each shell command two readings
  of the folder. In the standing check's repository (20,000 files `git` does not track) a command takes about 1.5 s
  instead of 50 ms, and the readings then say nothing, the list being too long. `cargo xtask sandbox` was not run in
  this phase, which is how it passed. To be set right: a step is proposed to the owner.
- 2026-12-01 (25.6, measured, design proposed): the figures above, from tests copied among the host's for one run and
  removed, which only read the folders. Nothing changed in the product.
- 2026-12-01 (25.6, built and done): a list is the filters of the configuration then one `git status`; the watch keeps
  the folders whose list is too long. `git status` does not say it all: a file staged one way and changed again, or in
  conflict, may be as the commit has it, and the tracked files are then compared as before (a third process); a folder
  below its repository's root asks `git` where it is (a third process too). Measured on the owner's repository, one
  reading: 0.15 to 0.22 s (0.47 to 0.61 s before). `cargo xtask sandbox`: 37 rows pass, none fails, 10 not run; a
  command of a next run of the app took 0.96 s for a limit of 1 s, its one reading of 20,000 files included. `cargo
  xtask check` passes (1584 tests); the host's and the panels' tests pass on Linux. Of 18 parts removed one at a time, a
  test missing for a folder new as a whole let one pass: added, and all are caught. The computer lost power during the
  removals, and a time limit cut an earlier run: both left a part taken out, found by reading the diff; removals now
  run in a copy of the repository. Another agent was writing `seshat-web` in the same tree: everything after the power
  cut was checked in that copy, which holds this step alone. Not tried: in Studio, and a repository on a cold disk.
