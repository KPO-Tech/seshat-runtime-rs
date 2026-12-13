# Spike — a profile with a Windows account of its own

Step 23.9 of [phase 23](../../../docs/roadmap/phase-23-sandbox.md). This note holds what is measured before the profile
is designed, both parts of 2026-11-30: what can be known **without an administrator**, then **with a throwaway
account**.

## The question

The reinforced profile must run commands under an account of its own so that, as the step's exit says, the suite of 23.8
passes, reads are limited to the allowed places, the network can be closed, the person can change and delete what
commands create, and nothing is left once it is switched off.

## How Codex does it (read in its code, commit `641b4ca`, `codex-rs/windows-sandbox-rs`)

| Matter | What it does |
|---|---|
| Accounts | Two local accounts in a local group (one with the network, one without), members of *Users*, hidden from the sign-in screen; random passwords kept encrypted (DPAPI, machine scope) in a folder the group is denied |
| Starting a command | `CreateProcessWithLogonW` starts a runner as the account, which talks over named pipes and starts the command with a write-restricted token, on a desktop of its own |
| Reads | The group is given read entries on the system folders and on the profile's folders, but a list (`.ssh`, `.aws`, `.gnupg`…) |
| Writes | The group and one identifier per writable folder are given entries on that folder |
| Network | Firewall rules and filtering-platform filters on the offline account's identifier |
| Git | `safe.directory` is given in the command's environment |
| Removal | Accounts disabled, their processes stopped, then filters, rules, accounts and group removed |

Its accounts being members of *Users*, what a folder lets *Users* read, they read: its read entries add to that and
take nothing away.

## Measured without an administrator

Windows 11 Home 26200, a person who is an administrator, not elevated; NTFS. Git for Windows 2.54, Node 24, Go 1.26,
Python 3.12 and Rust 1.97 (the last two installed in the profile). Throwaway folders, removed afterwards.

### What a new account would reach, read in the rights

| Place | Rights found | A new account |
|---|---|---|
| The person's profile | the person, SYSTEM, administrators | neither reads nor writes: the tools installed there (Rust, Python, `uv`) are not there for it |
| A data volume (`D:\`) and its folders | *Authenticated Users* modify, *Users* read, inherited | **reads and writes all of it** |
| A folder made at the root of `C:` | the same, inherited from the root | reads and writes it |
| `C:\Windows`, `C:\Program Files` | *Users* read | reads, as it must |

So an account of its own limits reads and writes **in the profile only**.

### Can a restricted token bound the reads?

A copy of the sidecar, outside the repository, with the list of restricting identifiers taken from the trial. Each
command ran in a folder given to the token's capability identifier.

| | Present | Without *Users* and *Authenticated Users* | The same, without the account's own identifier |
|---|---|---|---|
| Restricting identifiers | capability, logon, person, Everyone, Users, Authenticated Users, Interactive | capability, logon, person, Everyone, RESTRICTED | capability, logon, Everyone, RESTRICTED |
| `cmd` starts, reads and writes the folder given | yes | yes | **does not start** (`0xC0000142`) |
| Reads elsewhere on the data volume | yes | **refused** | — |
| Reads elsewhere in the profile | yes | yes (the person's identifier) | — |
| PowerShell, Git, Node, npm, Go, Python, Cargo, curl, Git Bash | all work | **none starts**; nor does a system file open | — |

`ALL APPLICATION PACKAGES`, which the system's folders do grant, was refused as a restricting identifier (the token was
not made, error 87). The identifier that lets programs be read from the system's folders, *Users*, is the one that lets
the data volume be read. **No list of identifiers tried bounds reads and keeps programs working**: bounding them takes a
change of rights on what must not be read.

### What changing rights costs

One entry written on a folder of 50,000 files in 500 folders, inherited by all of them, twice each:

| Entry | Added | Removed |
|---|---|---|
| Deny | 7.2 s, 9.4 s | 3.2 s, 9.4 s |
| Allow | 3.7 s, 8.3 s | 8.8 s, 2.9 s |

On this machine the data volume holds 390,721 files in 42,229 folders: at those rates (extrapolated), **about half a
minute to a minute and a half** to deny it, as much to give it back. The tools of the profile that the account would
need to read hold 223,000 files (`.cargo` 98,495, `.rustup` 69,539, Python 55,336).

## Measured with a throwaway account

2026-11-30, the same machine, the owner's agreement. One administrator confirmation per series made the local account
`seshat-trial-239` (a member of *Users*, hidden from the sign-in screen), added one firewall rule on it when asked, and
removed both. The commands were started from an unelevated PowerShell with `CreateProcessWithLogonW`
(`Start-Process -Credential`). Every file and entry was in throwaway folders, removed afterwards.

| Matter | Result |
|---|---|
| 1. Starting as the account | works unelevated; the *Secondary Logon* service, stopped and manual, started by itself and stayed running. With its profile loaded the command gets the account's own `TEMP`, `USERPROFILE` and `APPDATA`, and a profile folder is made |
| 2. Reads and writes by default | the person's profile: neither read, listed nor written. A data volume and a folder at the root of `C:`: **read and written**. `C:\Windows` read, not written; `Program Files` not written |
| 3. A folder denied to it, one allowed inside | the denied folder is not read nor listed; the one allowed inside is read and written |
| 4. Git on the person's repository | refused as of another owner; with `-c safe.directory=<path>`, `log` and `commit` work and the person reads the history after |
| 5. Programs | PowerShell, Git, Node, npm, Go, Java 17, the .NET 10 SDK and `curl` run; Python and Cargo installed in the profile are refused |
| 6. What it creates | owned by the account; the person changes and deletes it, on a data volume with or without an entry of their own on the folder, and at the root of `C:` |
| 7. The network, open | HTTPS (Windows' own TLS: `curl.exe`, PowerShell), names, the loopback and `ping` work |
| 7. The network, with the rule (outbound blocked for its identifier) | TCP connections out are refused; a server of the person's on the loopback is **still reached**; a name server asked directly times out, but **the system's resolver still answers** and **`ping` gets replies**: data can still leave by names and by pings |
| 8. The person's credentials | none is listed for the account |
| 8. The person's processes | the command **carries the person's logon identifier** (`whoami /logonid` answers the same in both): it reads a process's command line, opens it, **reads its memory and ends it**. In a token of its own with that identifier set to deny only, each of those is refused |
| 9. Two conversations apart inside the account | not measured: it takes the sidecar's runner started as the account, which does not exist |
| 10. Removal | account, rule, profile folder, its registry key and the hidden-list entry are gone; the removal took about two minutes in the first series. Entries written on folders stay after an account goes: a profile has to take back its own |

## What this settles for the design

- An account of its own bounds reads in the profile alone; elsewhere it takes denying entries, which work, an allowed
  folder inside a denied one included.
- **Commands must not be started as the account and left as they are**: a runner started as the account has to give
  each command a token in which the person's logon identifier is deny only. Without it, an account of its own protects
  no program of the person's, Studio and its keys in memory included.
- A firewall rule on the identifier closes TCP, not names, `ping`, nor the person's own servers on the loopback.
- Tools installed in the profile need entries to be read; Git needs `safe.directory` in the command's environment.

## What this does not prove

- One machine, two volumes; no network share, no removable drive.
- That no other token bounds reads. An AppContainer does, and stops `git init` and `npm install`
  ([2026-11-02 spike](spike-windows-project-profile.md)).
- The times on a whole volume: extrapolated from 50,000 files, not run on it.
