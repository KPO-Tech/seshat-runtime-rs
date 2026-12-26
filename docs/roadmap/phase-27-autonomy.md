# Phase 27 — Autonomy

Status: **design agreed by the owner 2026-12-01; 27.1 and 27.2 done (2026-12-03).** To be built after [phase 26](phase-26-board.md). One
step at a time (`AGENTS.md`).

## 1. What the owner asks (2026-12-01)

A mode in which the agent works without asking all the time, for people who would rather not confirm: asked all the
time, one ends up approving without reading, which is the opposite of what the questions are for. First asked as every
right, only in an isolated environment; then to exist **without a sandbox too**, kept from the protected files and
folders only (what Windows, Linux and macOS need to run stays protected; applications and the rest may be cleaned with
the person's permission). Outside the working folder it reads freely, and to work in another folder it asks, with
"always for this folder". They agreed **three modes** after reading what others do.

## 2. What there is today (read 2026-12-01)

- Studio offers **Smart** (the default: rules, a question for what they cannot place) and **Autonomous** (the host's
  `PermissionMode::Auto`: tools run without asking). Nothing requires the sandbox for it.
- Whatever the mode but read-only, the host asks with its own cards: places outside the working directory (the file
  tools ask even to read there), a command outside the sandbox, code in the browser's server (23.12). A place is granted
  for a turn or a conversation. The board's *Done* will ask too (26.3).
- `seshat-agent`'s policy cuts a command into its parts and tells one that substitutes or redirects; Smart lets through
  a list of commands and asks for the rest.
- The sandbox of [phase 23](phase-23-sandbox.md) confines what the agent's shells write; on Windows they read
  everything but the refused folders and the network is open. MCP servers are not started in it.

## What others do (read 2026-12-01)

- **Claude Code** ([permission modes](https://code.claude.com/docs/en/permission-modes)): *auto* is not everything
  allowed. Reads and edits in the working directory pass; the rest goes to a classifier that blocks what it judges risky
  (code downloaded and run, data sent out, force push, `git reset --hard`, mass deletion), and removing a critical path
  asks. "Does not guarantee safety." *bypassPermissions* is everything, "isolated containers and VMs only".
- **Codex** ([sandboxing](https://learn.chatgpt.com/codex/sandboxing)): its default is an operating system sandbox where
  the workspace is free, and outside it or the network asks; *full access* is a separate choice, marked as an elevated
  risk.

## 3. Design (agreed 2026-12-01)

**Three modes**, beside read-only (plan):

| Mode | Asks | In the host |
|---|---|---|
| **Smart** (the default) | what its rules cannot place | `Smart`, as today |
| **Autonomous** | only what is listed below | new, in place of what "Autonomous" does today |
| **Full access** | nothing but the removal of a critical folder | today's `Auto`, renamed `Full` |

**Autonomous**, with or without a sandbox:

- Free: everything in the working folder, deletion included; reading outside it, but the protected folders; an ordinary
  `git push`; the tools of the connected MCP servers; commands and tools that none of the lines below names.
- Asked, with **"always for this folder"** beside "this turn" and "this conversation": writing, moving or deleting
  outside the working folder.
- Asked each time, never "always": a protected place; a removal of the working folder itself, a home or a drive; a
  command that takes rights (`sudo`, `runas`) or changes the system (services, registry, scheduled tasks, rights of
  files); what cannot be taken back (a forced push or a deleted branch, a merge, a publication, `reset --hard`,
  `clean -f`, a dropped stash, infrastructure destroyed); code downloaded and run at once; a command let out of the
  sandbox; code in the browser's server; the board's *Done*.

**Protected places**, refused or asked in every mode but Full access: the system's own (Windows: `Windows`, `Program
Files`, `ProgramData`; Linux: `/etc`, `/usr`, `/bin`, `/sbin`, `/lib`, `/boot`; macOS: `/System`, `/Library` and the
same), the person's keys and shell profiles (`.ssh`, `.gnupg`, shell and PowerShell profiles, start-up folders),
Seshat's own data, what runs later in a repository (23.6), and what the person lists. Keys and Seshat's secrets are not
read either.

**What is guaranteed, and said where the mode is chosen**:

- With the sandbox: the operating system holds what shells write.
- Without it: the file tools are held, their path being known. A shell command is only **read**: the common dangers
  above are recognized in its text; what a script or a program does is not seen. Chosen with that sentence in sight.
- An MCP server's tools run outside any sandbox and are not asked: a server is trusted when it is connected, and that
  is said there.
- Autonomous and Full access are refused while Seshat runs as administrator or root, which would lift what the system
  protects itself.

**Full access** is turned on in the settings first, with its warning, before it can be chosen. It answers the host's
cards itself, but for a removal of a home, a drive or a system folder.

**Elsewhere**: a sub-agent has its parent's mode. A scheduled job set to run on its own runs as Autonomous; with nobody
to ask, what would be asked is refused and said; never Full access. A conversation kept as "Autonomous" before this
becomes the new Autonomous, the safer one; the command line's `auto` too, `full` being new.

**Left aside**: a second model that judges each action (as Claude Code's): rules first, free and the same every time;
the account profile of 23.9, containers and virtual machines.

## 4. Steps

- [x] **27.1 The dangers recognized** (2026-12-03, `agent-loop::danger`: `assess` for a command, `protected` and `Protection` for a path): the rules that read a command or a path and say why it is asked, and the
  protected places of each system. *Exit*: tested on commands of Bash and PowerShell, those that must ask and those
  that must not, on Windows and Linux.
- [x] **27.2 The three modes** (2026-12-03: `PermissionMode::{Autonomous, Full}` in the host, `Decision::AskEach` and `Policy::guarded` in `agent-loop`): `Full` apart, Autonomous held by 27.1, the cards, the scheduled jobs, no elevated run.
  *Exit*: tested with a scripted model, with and without the sandbox.
- [x] **27.3 "Always for this folder"** (2026-12-03, tried in the owner's window): kept, listed in the settings and taken back there. *Exit*: tried in the
  owner's window.
- [x] **27.4 Studio** (2026-12-04, tried in the owner's window): the three modes, Full access turned on in the settings, what is guaranteed said. *Exit*: tried in
  the owner's window.
- [ ] **27.5 The Playwright tools ask as the engine's browser does** (asked 2026-12-25, after an inventory of what
  Autonomous lets through, read in the code and not tried tool by tool). A click or a key that pays, sends, publishes or
  deletes is asked about by the engine's browser tools only; the Playwright server's tools, which drive the tabs of the
  app, have no such gate. *Exit*: the same card, on the real element and site, tried in the owner's window.
- [ ] **27.6 A connector's tool that writes is asked about** (asked 2026-12-25), with "always" for the tool. It revisits
  choice 2 below: confirm it with the owner before the design, so that it does not bring back the cards nobody reads.
- [ ] **27.7 A plain `git push` is asked about** (asked 2026-12-25), with "always for this repository". It revisits choice 1
  below: confirm it with the owner before the design.
- [ ] **27.8 Scheduling a task is asked about** (asked 2026-12-25): a scheduled job runs without the person. No question
  was found on the way; check it first.
- [ ] **27.9 Reading outside the folder** (asked 2026-12-25). Today the file tools ask (turn, conversation, always for the
  folder, deny); a command of the terminal reads without asking on Windows, where the sandbox does not limit reads (23.9),
  but for the keys and the protected places. Not every read becomes free: with the network open, a page that traps the
  agent could have it read a document and send it. The rules:
  1. a path or a file the person names in their message is granted for reading, with no card;
  2. a folder the agent goes to by itself is asked once per folder, "for this conversation" put forward;
  3. writing outside the folder is asked as today.
  *Exit*: tried in the owner's window; the card for rule 1 does not come, the one for rule 2 comes once.

## 5. What the owner chose (2026-12-01)

1. **An ordinary `git push`** is free in Autonomous: most often the person asks for it, or the agent goes through a pull
   request. A forced push and a deleted branch are still asked, and a merge.
2. **MCP tools** are free: asked, they would bring back the confirmations nobody reads.
3. **When**: after the board.

## Journal

- 2026-12-01: asked by the owner while agreeing the board's next steps.
- 2026-12-01: the owner's first wish (outside the working folder, reading only, "always for this folder"), then the
  second (without a sandbox too); what Claude Code and Codex document read; three modes proposed and agreed.
- 2026-12-01: the design above proposed.
- 2026-12-01: the owner agreed the design, an ordinary push and the MCP tools free.
- 2026-12-03 (27.1): pure text rules in `agent-loop::danger`, tested on Bash, PowerShell and `cmd` commands and on Windows,
  Linux, macOS and WSL paths. Left to 27.2: the repository's `runs_later` files (they live in `tools-files`, the host adds
  them to `Protection`) and Seshat's own data folders. Not seen by design: what a script or a program does.
- 2026-12-03 (27.2): `Decision::AskEach` is a decision that "always" does not turn into an allow (the run does not keep it);
  `Policy::guarded(Guard)` asks it for a danger of 27.1, after the deny rules and before the allow rules, so it holds in
  Smart and Ask too, not only Autonomous. Full access is the same guard reduced to the removal of a home, a drive or a
  system folder. Seshat's data folder is protected, but for the folder the turn works in (a session's own folder lies
  inside it). Tools with a card of their own are left alone. A scheduled job `auto` is Autonomous, never Full, and what
  would be asked is refused as before. Run as administrator or root, a turn in either mode is refused (`Denied`); the
  command line gives an ordinary ask-for-changes policy there. A conversation kept as `auto` reads as Autonomous (serde
  alias); the wire word `bypass` now means Autonomous and `full` is new, **with no gate yet** (27.4 turns it on in the
  settings first). Tested with a scripted model in `crates/seshat-host/tests/autonomy.rs`; the guard sits on the policy,
  so it is the same with and without the sandbox, but the sandbox variant was not run apart. Left for 27.4: the card
  must not offer "always" for an `AskEach` (the run ignores it, the page still draws the button).
- 2026-12-03 (27.3, built): the card of a place outside the working folder gains a fourth choice, "Always for this folder",
  between the conversation and Deny; not offered when a place is protected (27.1) or runs later in a repository (those
  are asked each time). The choice writes the place to `places-always.json` in the data folder (`always_places.rs`;
  the file is kept apart from the agent in every mode but full access); every conversation, and every restart, grants it
  again without a question for as long as the conversation lasts; a write-allowed place covers a read, never the other
  way round, and a place allowed again is widened, never narrowed. Settings > Environment lists them with "Take back"
  (`GET`/`DELETE /settings/allowed-places`); a conversation that already holds one keeps it until it ends. Tested:
  `always_places.rs` (store), `tests/places.rs` (card, other conversation, reopened host, taken back),
  `seshat-serve/tests/mcp.rs` (routes), `authorization.test.ts`. Not yet tried in the real window.
- 2026-12-03 (27.4, built): the title bar's menu offers Smart, Autonomous and, once turned on, Full access, each with what it
  guarantees under its name (the sandbox holds what commands write; without it the file tools are held and a command is
  only read). Full access is turned on in Settings > Environment with its warning (`full_access_enabled` of the
  preferences); the host refuses a turn in that mode while it is off, and the Studio sends a conversation back to
  Autonomous when it is turned off. The approval of a danger carries `each` (`core-human` `ApprovalAsk::each`, the
  run's `ApprovalRequest::each`, the host's `TurnEvent::ApprovalRequested::each`, the wire's `each_time`): the page draws no
  "Always allow" for it and a remembered approval no longer answers it (the Studio kept those on its own side, which
  would have let a danger through). Tested: `tests/autonomy.rs`, `turn::tests`, `tests/wire.rs`, the Studio's types and
  tests. Not yet tried in the real window.
- 2026-12-03 (27.3 tried, 27.4 partly): in the owner's Studio, with DeepSeek V4 Flash. A write outside the working folder
  shows a card with Deny / For this conversation / Always for this folder / For this turn; "Always" wrote
  `places-always.json` (`write: true`), the second write of the turn did not ask, a new conversation wrote there with no
  card, Settings > Environment listed the place ("Read and change") and "Take back" emptied the file. A write to
  `.git/hooks` in that allowed folder asked again, with no "Always" and the "runs later" warning; Deny kept the file
  from being written. The mode menu shows Smart and Autonomous only while Full access is off. **Not tried**: turning
  Full access on (the click was refused by the session's auto-mode classifier; the owner turns it on themselves), the
  Full card itself, and the Smart/Autonomous cards with the guard. Seen: the mode menu's descriptions are cut with an
  ellipsis ("Asks about ...", "Works witho..."), so what is guaranteed is not readable there.
- 2026-12-04 (27.4, Full access tried): in the owner's Studio the switch was turned on by the owner (Settings >
  Environment, now at the top) and the menu showed three lines with Full access selected. A write outside the working
  folder **still showed the place card** in Full: 27.2 had left the cards of the tools alone, which contradicts "Full
  answers the host's cards itself". Fixed: in Full the places a card would offer "Always" for are granted for the
  conversation without a question (`AskPerson::grant_without_asking`); what runs later in a repository and the protected
  places are still asked about. Tested in `access.rs`; to try again in the window after a restart.
- 2026-12-04 (27.4 tried, phase 27 done): after a restart with the fix, in Full a write to an ordinary place outside the
  working folder went through with no card; a write to `.git/hooks` asked again (no "Always", the "runs later" warning);
  in Autonomous the place card came back and a `git push --force` asked with its reason and only Deny / Allow once. The
  menu shows Smart, Autonomous and Full access (the last opens its setting while it is off). **Not tried live**: Full's
  card for removing a home (the session's classifier refused to type a real removal of the owner's Documents; it is
  covered by `agent-loop` `guard.rs` and `danger.rs` tests) and the Smart mode with the guard (`smart_keeps_its_rules_and_gains_the_guard`).
  A plain download (`Invoke-WebRequest ... -OutFile`) is not a danger of 27.1 (only download-and-run is) and ran in the
  sandbox, where it failed for lack of network.
