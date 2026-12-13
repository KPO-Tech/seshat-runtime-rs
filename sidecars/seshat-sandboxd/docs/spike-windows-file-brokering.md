# Spike — Windows folder rules that write nothing on the files (step 23.10)

Done on 2026-11-30, asked by the owner: preparing a large project takes minutes because the sandbox writes a mark on
each file. Can Windows apply a rule to a folder instead? Windows 11 Home 25H2, build 26200.9974, not elevated, on
throwaway folders of a hard disk, removed after. Nothing of the product changed.

## The Brokering File System (`bfs.sys`, `bfscfg.exe`)

| Tried | Result |
|---|---|
| Add a rule (`--addpolicy --policybroker`) on a folder, not elevated | accepted in 0.010 to 0.014 s; the folder's rights unchanged; the rule listed, with an enumeration rule on the folder above |
| Clear it (`--clearpolicy`) | gone |
| A command in an AppContainer of the sidecar, no right written | starts; the folder is refused to it, as wanted |
| The same, with a rule naming the profile | **still refused** |
| A rule naming the profile's SID | `Unable to create App Silo Token`, with exit code 0; still refused |

So the rules serve another kind of process (an "app silo") than an AppContainer made as the sidecar makes one. How to
make one is not documented by Microsoft in what was read.

## Microsoft Execution Containers (MXC)

Read, not run. `github.com/microsoft/mxc` (MIT):

- Its current code does not use `bfscfg`: its probe reports it as never present.
- Its Windows process container is made by `processmodel.dll`: a *process security environment* built from a binary
  policy (folders to write, to read, to refuse), given to `CreateProcessW` as a thread attribute. Its code says it
  writes no right on the files. This machine's `processmodel.dll` exports `CreateProcessSecurityEnvironment`. No
  documentation of it by Microsoft was found.
- Its minimum on 25H2 is build 26200.9278.
- [Issue 1867](https://github.com/microsoft/mxc/issues/1867), open, no answer: on **build 26200.9974, this machine's**,
  support is reported and every process fails to start (error 668). Cause unknown, no fix.
- Reported by third parties from its documentation, not verified here: its profiles are not yet to be taken as a
  security boundary; eligible Windows builds send required diagnostic data to Microsoft.

## Not done

Running MXC. It means building Microsoft's SDK, new code from outside, and running it on the owner's machine, which may
send diagnostic data: it waits for the owner's agreement. Also not tried: whether Git Bash, Git, Node or Cargo run in
such a container (an AppContainer ran no project: [the project profile's spike](spike-windows-project-profile.md)).

## What follows

Neither way can replace the marks today. The marks stay the default; what they cost is cut by marking fewer files
(23.10's design). Taken up again when MXC's failure on this build is fixed and its policy documented, or on the owner's
word.
