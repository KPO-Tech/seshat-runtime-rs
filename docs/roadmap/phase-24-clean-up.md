# Phase 24 — What was found and left, set right before the GitHub panel

Status: **done (2026-11-30), asked by the owner:** what was seen broken and not changed, and what was
built and never tried, is set right first; the GitHub panel (phase 22) comes after. One step at a time (`AGENTS.md`);
each design is written under its step before its code.

Each finding below was seen in a trial (phases 14 and 23, their journals) and found still in the code on 2026-11-30,
except where a step says it is to be reproduced first.

## Steps

- [x] **24.1 A model that reads text only is never sent an image** (done 2026-11-30). A picture kept in a conversation made the fallback
  model, which reads text alone, refuse every later turn. *Exit*: to a model the catalogue knows to read no image, a
  picture of the conversation goes as a line saying one was left out; to any other, as today; what is kept is unchanged.
- [x] **24.2 The browser server's files are where the model can read them** (done 2026-11-30). The server writes its captures and page
  snapshots under the folder the host was started from, and answers with a link relative to it. *Exit*: they are written
  in a folder of the conversation or of the data folder that the file tools read, the link given reaches them, and
  nothing is written where Studio was started.
- [x] **24.3 A request for access is asked once, saying what for** (done 2026-11-30). In Smart mode a first card asks to approve "Request
  Permissions" and shows the word "write" alone, before the card of the access itself. *Exit*: one card, naming the
  places and what is asked of them.
- [x] **24.4 What the person typed is shown as typed** (done 2026-11-30). A script pasted with `$` signs is drawn as a formula. *Exit*: a
  person's own message draws no formula; an answer's formulas are drawn as before.
- [x] **24.5 A file tool says it wrote only once it has** (done 2026-11-30). The row reads "Wrote pre-commit" while the approval still
  waits. *Exit*: before the call has succeeded, the row does not say it is done; refused or failed, it says so.
- [x] **24.6 A refusal outside the working folder says nothing of preparing it** (done 2026-11-30). A command refused outside the project
  is told the folder is being prepared again. *Exit*: that is said only when the refusal can come from the folder.
- [x] **24.7 The browser's settings describe Studio's browser** (done 2026-11-30). They announce a real Chrome window that opens beside
  Studio; in Studio the agent drives the panel's own tabs. *Exit*: each app reads what it does, in English and French.
- [x] **24.8 A notice does not blank the browser panel** (done 2026-11-30). The offer of a titles model, at the bottom of the window,
  hides the whole browser view until it is closed. *Exit*: the view stays unless something is drawn over it.
- [x] **24.9 The token activity card shows the tokens used** (done 2026-11-30). It asks `/account/token-activity`, which the host does not
  serve (14.8). *Exit*: the card shows the tokens of the kept conversations by day, and the zero state with none.
- [x] **24.10 Windows: a refusal holds below a refused folder, and a moved-in file is told apart** (done 2026-11-30). On a data volume a
  file moved into a prepared folder keeps its own mark, and the identity refusal below a refused folder gives way; three
  older tests of the sidecar fail there. Reproduced and designed first. *Exit*: as in its design.
- [x] **24.11 The whole is checked, and the installed app is tried** (done 2026-11-30). `cargo xtask check` whole on Windows and Linux,
  the standing check, the page's and the shell's tests, then the Windows installer built and the installed program
  tried: window, host, sidecar, browser. *Exit*: all pass, or each failure is a step of its own.
- [x] **24.12 What was built and never tried is tried** (done 2026-11-30). What can be tried on this machine, with throwaway data: the
  cards of 23.8g and 23.8h in Studio with a real model, the terminal client left by Ctrl-C (23.8i), Studio started
  again while its host ends and an MCP server of the person's (23.8k), the window dragged to an edge (14.28). *Exit*:
  each is tried and written down, and what fails is a step of its own.
- [x] **24.13 The measures of 23.9 with a throwaway account** (agreed by the owner and done 2026-11-30): the account made and
  removed by one administrator confirmation, nothing written on the owner's folders. *Exit*: the ten matters of the
  [spike](../../sidecars/seshat-sandboxd/docs/spike-windows-account-profile.md) measured or said why not, and nothing
  left.
- [x] **24.14 `dotnet`, Java, `pnpm`, `yarn` and `poetry` in the sandbox** (agreed, the tools installed, done
  2026-11-30), left by 23.7 and 23.8d. *Exit*: each builds or installs a small project confined, or what stops it is a
  step.
- [x] **24.17 A test that counted on a second** (found by 24.3's and 24.10's checks, done 2026-11-30). The turn waits 1 s for its repo map
  and the test of the map in the prompt supposed it made by then: it failed twice among the whole suite. *Exit*: the
  test no longer depends on the machine's speed, and the wait of the product is unchanged.
- [x] **24.16 Windows: a file moved into a project of a data volume** (found by 23.8m, measured by 24.10, authorized
  and done 2026-11-30). *Exit*: a command writes it, or the command's answer says why and what to do.
- [x] **24.15 Windows: `pnpm` in the sandbox** (found by 24.14, authorized and done 2026-11-30). pnpm 12 locks its store in
  `%LOCALAPPDATA%\pnpm-store-operation-locks`, found without reading any variable. *Exit*: a package is added
  confined, or the owner keeps the limit.

## 24.1 design

The host builds every model of a turn (the conversation's, the fallback, a summary's, a title's) in one place. When the
catalogue knows the model and lists no `image` among what it accepts, the model is wrapped: each picture of a request,
in a message or in a tool's answer, is replaced by a line saying that one was there and was not sent. The request alone
changes: the conversation keeps its pictures, and a model that reads them gets them at its next turn. A model the
catalogue does not know is sent them, as today. Limit: a model the catalogue wrongly lists as text only answers
without seeing them.

## 24.2 design

The Playwright server of the host's engine (not one the person set up) starts in `<data>/browser/files`, is told to
write what it captures there, to give each file by its whole path, and to keep at most 200 MB, removing its oldest. Each
turn lets the file tools read that folder, without asking. Limits: one folder for every conversation, as there is one
server; a file the agent names without a path goes there; a file to send to a page is read from there alone (before,
from the folder the host was started in).

## 24.14 design

Measured first, confined (the standing check with the registries): Java and Yarn work whole, Poetry from the disk. Three
do not:

| Tool | What is met | Cause |
|---|---|---|
| .NET | no command runs | its first run writes in the person's profile |
| .NET, a package from the registry | refused | Windows' TLS, as for `curl.exe` (23.7) |
| Poetry, from the registry | refused | its cache and `virtualenv`'s data are in the profile, found without reading `LOCALAPPDATA`, as `pip`'s (23.7) |
| pnpm 12 | no package is added | it locks its store in a folder of the person's local profile, which no variable moves |

- The sidecar gives a confined command a home for .NET and folders for Poetry's cache and `virtualenv`'s data among
  its own, and has .NET make no development certificate. .NET keeps the person's downloaded packages, which commands
  read: what is there builds, as with Cargo.
- The host says, in a command's answer, that Windows' TLS cannot connect when .NET says so, and that pnpm cannot lock
  its store, with what to do.
- pnpm itself is left to the owner's choice (24.15): it takes writing a right on that folder of their profile.
- Linux: not tried.

## 24.3 design

`request_permissions` asks the person itself, with a card naming each place, what is asked of it and why. The turn's
policy lets it run without a first approval, as it does the tool that leaves the sandbox: in the modes that ask before a
change. In read-only mode and in plan mode it stays refused, and a policy a program gives of its own is unchanged.

## 24.6 design

The folder is marked again, and the command told so, unless the lines of its output that speak of a refusal name places,
all of them outside the working folder. A refusal that names no place, or a name read from the folder, may be the
folder's: said as before. Paths are compared whatever their slashes, their case, or the form Git Bash gives a drive.
Limit: a place of the folder named in another way (a short name of Windows, a link) is taken for another.

## 24.4, 24.5, 24.7 and 24.8, as built

Small changes of the page; their designs were not written here before their code, as `AGENTS.md` asks.

- **24.4.** A person's own message is read as Markdown without formulas.
- **24.5.** A file tool's line says it is writing or editing while the call runs, the past once it succeeded, and the
  plain verb when it did not happen.
- **24.7.** In Studio the browser's settings speak of the panel's tabs, in the other app as before.
- **24.8.** The browser's view leaves for a modal dialog, or for one drawn over it; the offer of a titles model stands
  beside the panel. A dialog that covers the page without saying it is modal takes the view off only where it is drawn
  over it.

## 24.9 design

Each conversation, a sub-agent's included, keeps the tokens it spent by day (input, output, and what the prompt cache
read or wrote), added when a turn ends and when a sub-agent's work is kept; the last 400 days. `GET
/account/token-activity` answers today and the days, added over the kept conversations, as the card asks:

```rust
pub struct TokenActivity { pub today: String, pub days: Vec<TokenDay> }
pub struct TokenDay { pub date: String, pub input_tokens: u64, pub output_tokens: u64, pub cache_tokens: u64 }
impl Sessions { pub async fn token_activity(&self) -> seshat_core::Result<TokenActivity>; }
```

Limits: days are UTC's; nothing was kept by day before this step, so the card starts from it; a deleted conversation
takes its days with it; a turn that fails before it ends, titles, summaries made outside a turn and a sub-agent's cache
are not counted.

## 24.10 design

Reproduced on a data volume, the sidecar's tests given their folders on `D:` (3 of 69 fail, as found), then measured
with throwaway folders where the application goes:

| Case | A command of another folder |
|---|---|
| A folder inside a refused one, prepared (what the app does for a command or the opening of a project there, before the sandbox refuses it) | **reads and writes** it |
| A folder prepared, then refused with what holds it | **reads** it, until its mark is taken back; then refused |
| A file with rights of its own moved into a refused folder | refused |

Marking gives the account an entry of its own on such a folder, which is read before the refusal that comes from above.
So the host:

- prepares nothing that is, or is inside, a folder kept unreadable, and lists nothing there;
- when the sandbox starts with its list, takes back the marks, the account's entry included, of every folder it had
  marked there.

The other two failing tests:

- a grant below a refused folder gives way in the sidecar's own test, which calls the identity with none of the checks
  that refuse the command first: left as it is, the host now never preparing there;
- the test of the account's entry supposed the profile for its second part: the folder is given the rights it supposes.

A file moved into a prepared folder of a data volume keeps rights of its own, which neither marking again nor a command
reaches: writing an entry on each such file would change rights the person set on their files. Left to the owner (24.16).

## 24.17 design

`Host::with_repo_map_wait(wait)` sets how long a turn waits for its repo map, 1 s unless given; the test gives it a
minute.

## 24.15 design

Authorized by the owner (2026-11-30). Measured first, confined, on throwaway projects, with pnpm 12.23.0: once its lock
folder, `%LOCALAPPDATA%\pnpm-store-operation-locks`, carries the mark a working folder carries, pnpm adds a package from
the disk and from the registry and runs scripts; it keeps its store in the project's `node_modules`, the person's store
not being opened. Without the mark it fails on the lock.

- When the sandbox starts with the `project` profile on Windows, and pnpm is on `PATH` or that folder exists, the host
  prepares it (making it first), as a working folder: listed, and taken back when the sandbox is switched off.
- A folder that is a link or a junction is neither prepared nor released: a command, which writes this one, could make
  it one, and the sidecar follows links.
- A command refused because the project's packages come from another store is told to run pnpm outside.

Limits: confined commands write that folder, so they can hold or remove pnpm's locks (the person's pnpm then waits or
locks anew), as can any process of low integrity of the person's. A project installed outside is refused a new package
confined, and one installed confined is refused one outside until the person runs `pnpm install` there (both measured).

## 24.16 design

Authorized by the owner to change rights if needed (2026-11-30); not needed. Measured first on `D:`: Windows itself
switches off the inheritance of a file moved into a prepared folder, whose rights became automatic when it was marked,
so it cannot be told from a file the person protected, and marking again cannot reach it without adding rights to it. A
command reads such a file and may **replace it**: a copy moved over it takes the folder's rights; a moved folder renamed
aside and copied back does too.

- Nothing of the file's rights is changed.
- The note added to a command refused in its working folder says how to replace the file or the folder.

Limits: the old copy of a moved folder cannot be wholly removed by a command; the note comes with the first refusal of
five minutes, as the marking again does.

## Left to the owner

| What | Why it waits |
|---|---|
| The administrator's prompt of a folder's repair (23.1) | only the person answers it |
| Linux with a real desktop, macOS | the owner's second machine, later; no Mac |
| The CI on GitHub | the owner's choice (2026-11-30): no paid plan; it runs once the licences are settled and the repository is public |
| `dev` into `main` | the owner says when |

## Journal

| Date | Step | What was learned |
|---|---|---|
| 2026-11-30 | 24.16 | No right needs changing: a command replaces a moved file or folder with a copy, which takes the folder's rights (measured on `D:`). The move itself switches the file's inheritance off, so re-marking and handing the folder's rights down again reach nothing. `cargo xtask check` whole on Windows (1,526 tests); the note taken out fails its test. |
| 2026-11-30 | 24.15 | One mark on one folder is enough: pnpm then installs from the disk and from the registry, its store in the project. Checked: the standing check on Windows with the registries, 41 passed, 1 not run, the real folders' rights and pnpm's folder as before; 7 parts removed one at a time each fail a test; `cargo xtask check` whole on Windows. Not tried: Studio, Linux (the standing check there has no pnpm), a pnpm other than 12.23.0. |
| 2026-11-30 | 24.11 | Everything passes. `cargo xtask check` whole: Windows (1,505 tests), Linux in WSL from a fresh copy of `dev` (1,511). The sandbox's standing check: Windows 40 passed, 1 not run (24.10); Linux 23 passed, 11 not run (tools not installed there, or Windows' matters). Types, 189 page tests, 25 shell tests on Windows and Linux (on the fresh copy, the one dependency the shell's tests need had to be copied in). The Windows installer built (216 MB, unsigned), installed silently in a folder of the trial's own and tried with throwaway data: window, host and sidecar from its own resources, the settings' routes, a page opened in the browser panel; closed, nothing ran on; uninstalled, no entry nor shortcut left, the installed SeshatOS untouched, the real folders' rights unchanged. A window launched from the editor's shell never appeared until the editor's crash pipe variable was removed (Electron, not looked into). Not tried: Linux packages, a model's turn in the installed app. |
| 2026-11-30 | 24.12 | On Windows, throwaway data, home and a folder on `D:`; nothing failed. **23.8g**: the card showed the code, the reason and what it can reach; run once, the code ran. **23.8h**: the browser's settings and a real model's turns driving the panel's browser; the host's own browser over pipes was not driven in Studio, the engine being on. **23.8i**: the terminal client in a pseudo console, a model of the trial's own, the pinned Playwright server with a real Chrome, headless: left by `Ctrl+C` after a turn (3 of 3) and by two during one (3 of 3), it ended with code 0 in 2.1 to 2.6 s, a server of the person's wrote down and ended, no process stayed, and the next start found the sign-in made just before. **23.8k**: Studio closed and started again 0.37 s later, its host still ending: the person's server of the old host ended before the new one's started, the new window had its conversations and both servers; Chromium said it could not create its disk cache, still held, and ran without (tried once). **14.28**: dragged by its title bar, the window takes a half at the left and right edges, is maximized at the top, and takes its size back when carried away; a snapped window slid along the top edge keeps its size, as an ordinary Windows window did in the same trial. After: sandbox off with nothing marked, the real folders' rights unchanged, the trial's 5 credentials and its data removed. A free model chosen first failed at every turn and the second answered: the page does not say why, not looked into. Not tried: a terminal window of the person's, a shown browser from the terminal, Linux, macOS. |
| 2026-11-30 | 24.8 | Seen in Studio: the offer stood left of the browser panel (its right edge at 897 px, the page from 917 px), which kept showing its page. 7 parts removed one at a time each fail a test, one only after a case was added (the left side). |
| 2026-11-30 | 24.7 | Seen in Studio, in English and French: the settings speak of the panel's tabs, with no real Chrome window and no switch to show it. 3 parts removed one at a time each fail a test. |
| 2026-11-30 | 24.5 | Seen in Studio with a real model: while the approval of a write waited, no line said it wrote; refused, the line read "Write pre-commit", failed. 6 parts removed one at a time each fail a test. |
| 2026-11-30 | 24.4 | Seen in Studio: a message holding `$PATH`, `$$` and `\(x\)` was shown as typed, no formula drawn. 3 parts removed one at a time each fail a test. With 24.5, 24.7 and 24.8: types, 189 page tests and 25 shell tests pass. |
| 2026-11-30 | 24.1, 24.2, 24.3, 24.9 | Seen in Studio with real models: after a screenshot kept in the conversation, `glm-4.5-air`, which reads text only, answered the next turn; a model read the browser's page file at the path it was given; a request for access showed one card; the token card showed 722K tokens over one day, the sum the host answers. |
| 2026-11-30 | 24.17 | The test failed twice among the whole suite, once with other tests beside it and once alone with only light work: the map of two files is made in the background and the turn waits 1 s. The wait is now the host's to set; ignoring it fails the test. `cargo xtask check` whole on Windows passes. |
| 2026-11-30 | 24.10 | Worse than found: on a folder the account may only modify, marking gives the account an entry read before the refusal inherited from above, so a folder worked in inside a refused one, or refused after it was worked in, was reached by another folder's commands. The app did both by itself: it prepares a folder before the sandbox refuses the command. Two rows of the standing check failed through the product before the change and pass after (40 passed, 1 not run, the real folders' rights unchanged); 6 parts removed one at a time each fail a test; the sidecar's tests pass in the profile, 72, and 2 still fail with their folders on `D:`, as designed. `cargo xtask check` whole. Not tried: a project of the owner's already marked in a refused folder. |
| 2026-11-30 | 24.9 | A conversation kept only its last turn's figures: nothing could be shown by day for what was spent before. The days are kept in each conversation from now, and a deleted one takes its own with it. Checked: 9 parts removed one at a time each fail a test; `cargo xtask check` whole on Windows. The card itself is looked at in 24.11. |
| 2026-11-30 | 24.6 | The message came from any failed command whose output spoke of a refusal. It and the new marking are now left out when every place those lines name is outside the working folder. Checked: 13 parts removed one at a time each fail a test, three of them only after cases were added (an address read as a drive, a French apostrophe read as a quotation); `cargo xtask check` whole on Windows, 1,501 tests. |
| 2026-11-30 | 24.3 | The tool already asked with a card naming the places: the first card was the turn's policy asking about the tool itself. Allowed like the tool that leaves the sandbox; each of 2 parts removed fails the test. A first run of the whole check failed `a_session_of_code_has_its_repo_map_in_the_prompt_and_the_tool`, which waits 1 s for a map made in the background, while other tests ran beside it; it passed three times alone and in the whole check run by itself. |
| 2026-11-30 | 24.14 | Measured confined: Java and Yarn work, .NET not at all (its first run writes in the profile), Poetry not from the registry (its cache is in the profile, found as `pip`'s is), pnpm 12 not at all. .NET and Poetry fixed by folders of the sandbox; .NET's downloads and pnpm's lock are said in the answer. Checked: the standing check with the registries, 39 passed, the real folders' rights unchanged (one earlier run lost "Git over HTTPS" to a connection that timed out, `git` answering outside the sandbox a moment later); 7 parts removed one at a time each fail a test; the sidecar's format, lint and 72 tests; `cargo xtask check` whole, 1,498 tests. Not tried: Linux, Maven or Gradle, a .NET project with packages already downloaded. |
| 2026-11-30 | 24.2 | The server takes the folder to write in, how to give a path and how much to keep from its environment; it also resolves a file the agent names against the folder it starts in, so that folder is set too. Checked: `cargo xtask check` whole on Windows, 1,498 tests; 8 parts removed one at a time each fail a test; the real server (0.0.86), started as the host starts it, wrote its snapshot and two pictures there, gave whole paths, and wrote nothing in the folder it was launched from. Not seen: a real model reading such a file in Studio (24.11). |
| 2026-11-30 | 24.13 | Nine of the ten matters measured, the ninth needing a runner that does not exist ([spike](../../sidecars/seshat-sandboxd/docs/spike-windows-account-profile.md)). An account of its own does not by itself keep a command from the person's programs. The elevated window froze once on a click and was stopped: it runs minimised now, its messages kept. |
| 2026-11-30 | 24.1 | The host builds every model in one place, so one wrapper there covers the conversation's, the fallback, summaries and titles. The catalogue lists no image for 2,790 of its 7,936 models, `glm-4.5-air`, the one that refused, among them. The test sends a request through the real client to a local server and reads its body; each of 6 parts removed fails it. `cargo xtask check` whole passes on Windows, 1,497 tests. Not seen: a real provider's answer to the line sent in the picture's place. |
