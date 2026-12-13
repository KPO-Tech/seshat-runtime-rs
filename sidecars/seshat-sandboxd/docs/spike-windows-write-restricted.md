# Spike — can Windows keep two conversations' writes apart?

Step 23.3 of [phase 23](../../../docs/roadmap/phase-23-sandbox.md), measured 2026-11-29. This note records the
measurement and the choice made from it.

## The question

The `project` profile opens a folder for writing by labelling it "low". The label belongs to the folder, so while it is
there every confined command of every conversation may write it. Another identity could bound writes to each
conversation's own folders. It is adopted only if all five hold:

1. a Vite project is made, installed, built and served;
2. Git Bash runs beside another;
3. a write outside the list fails;
4. a refused folder cannot be read;
5. two conversations cannot write each other's places.

## Method

A copy of the sidecar with one added test, outside the repository; the commands start through the sidecar's own launch
(job, private desktop). Throwaway folders on a data volume (the person writes there through *Authenticated Users*) and in
the profile; two conversations, each with one place; a scratch folder of the test's own. Windows 11 Home 26200, a
normal account, not elevated; Git for Windows 2.54, Node 24.16, `create-vite` 6.5.0. The Git Bash of the session that
ran the test was running throughout. All folders were removed afterwards.

| Identity | Token | Restricting identifiers | A place is opened by |
|---|---|---|---|
| **Present** (the product's) | `DISABLE_MAX_PRIVILEGE`, `LUA_TOKEN`, low integrity | refusals, logon, person, Everyone, Users, Authenticated Users, Interactive | the low label |
| **Write-restricted** (as Codex without an administrator) | the same flags and `WRITE_RESTRICTED`, medium integrity, a default DACL (logon, person), a private desktop | places, refusals, scratch, logon, Everyone | an entry for the place's identifier |
| **Narrowed** (ours: reads stay checked) | present's flags, low integrity, the same default DACL | places, refusals, logon, person, Everyone, Users, Interactive | the entry and the low label |

## Results

| | Present | Write-restricted | Narrowed |
|---|---|---|---|
| 1. Vite made, installed, built, served | pass | **fail**: `npm install` stops on `spawn EPERM` when it starts a package's script | pass |
| 2. Git Bash beside another (pipe, `git init`, commit) | pass | **fail**: stops at startup | pass |
| 3. A write outside the list fails (both volumes) | pass | pass | pass |
| 4. A refused folder cannot be read (both volumes) | pass | **fail**: the file is read | pass |
| 5. Two conversations apart (both volumes, both ways) | **fail** | pass | **fail** |
| `git`, `node`, `python`, `cargo` start; PowerShell and Node write in the place; Git reads the person's settings | pass | pass | pass |

Every identity ran at least twice, with the same results; Vite ran once under the present and narrowed identities, twice
under the write-restricted one.

- The write-restricted token **starts** now: the `0xC0000142` of the
  [2026-11-02 spike](spike-windows-project-profile.md) (finding 6) did not return with a default DACL, medium integrity
  and a desktop of its own. Which of the three made the difference was not isolated.
- Its failure of condition 4 follows from what it is: Windows checks the restricting identifiers for writes only, and
  our refusal is a deny entry for one of them.
- Its Git Bash fails to create its own shared objects (the installed one: `CreateFileMapping …, Win32 error 5`; the
  private copy stops at startup too). The likely cause is that their rights name the person's account, which is not among
  the restricting identifiers; adding it would let a command write wherever the person can. Not verified. The cause of
  `spawn EPERM` was not looked into.
- The narrowed identity does not separate: opening a place on the data volume gave the person's account full control of
  it (`icacls` shows the entry: setting a label needs a right that account did not have there, and `mark` then grants
  it), and in the profile that entry is inherited. The account is among the restricting identifiers, which is what lets a
  command read the toolchains in the profile, so both conversations pass. Taking the entry off after marking was not
  tried: it could not help in the profile, nor in a repaired folder, where the repair is that entry.
- Outside the sidecar's private copy, the installed Git Bash still stops under the present and narrowed identities
  (`0xC0000142`), as finding 7 of the earlier spike says.

## Choice

**Windows keeps the present identity.** The one identity that separates conversations gives up the refusal of the secret
folders, Git Bash and `npm install`. As section 4 of the phase decided for this case: a mark is removed when the grants
on its place end, and the card says that a place opened for writing is open to every conversation's commands while it
lasts (step 23.4). Linux is not concerned: Landlock rules are made for each run.

## What this does not prove

- One machine, one account, two volumes; no managed machine, no network share.
- That no other identity can do all five. These three were tried.
- Speed. The first `npm install` of the Vite project (14 packages, empty cache) took 2 minutes under the present
  identity; the next, under the narrowed one and with the cache filled, took 5 s. Neither was compared with the machine.
  Left to step 23.7.
