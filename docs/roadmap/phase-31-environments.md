# Phase 31 — Environments: a place of its own for a session

Status: **E0 to E8 done, E9 mostly done 2026-12-05** (E5 tried against a real Docker Desktop daemon from Windows, not yet on a Linux host) (the decision, [ADR 0022](../decisions/0022-an-environment-is-an-execution-place-behind-executor.md)).
Asked by the owner for [phase 29](phase-29-teams.md): a role may work in a place of its own, and full access exists only in
an isolated one. One step at a time (`AGENTS.md`).

## 1. What this is

An environment is an execution place behind `Executor`: the host's folder, the confined place of phase 23, then a
container, later a micro-VM or a remote machine. The shells, git, background jobs and checks already run through that
one trait, so a place hands out an executor and no tool changes. What is missing is a place **per session** instead of
one for the whole host, and the places beyond the first two.

## 2. Decisions (2026-12-04, by the owner)

1. A container (Docker) is enough for the bypass of a trusted team; a micro-VM stays for code that is not trusted.
2. Linux first. Windows stays confined; Docker inside WSL 2 is documented as an option, not shipped.
3. The workspace is mounted by default. The risk that a role with full access changes the real project is accepted for a
   trusted team and bounded by the guard of 23.6 and 27.1.

## 3. Steps

Each step ships tests that run offline and a mock place; the behaviour of the app does not change until a person opts in;
nothing joins the default features.

- [x] **E0 The decision** (2026-12-04). ADR 0022; this file; the crates and names (a family `env`).
- [x] **E1 The types** (2026-12-04). `crates/env-api`: `EnvBackend` (a kind of place: its capabilities, `create`) and
  `Environment` (one environment: state, `start`, `stop`, `delete`, `executor`, what it enforces; `pause` and `snapshot`
  optional and refused with a typed error), `EnvSpec` with its `check` against the capabilities, `Capabilities` (what a
  place can do here) and `Enforcement` (what it really applies, level by level), `IsolationClass` ordered from most
  shared to least, `NetworkPolicy`, `Mount`, `ProtectedPlaces` (keys, credentials, container sockets, system folders and
  the folders the host adds, above and below), the state machine, and `mock` (a place that records its commands).
  *Exit*: an illegal change of state is refused; a mount of a protected place (`.ssh`, the data folder, the container
  socket, a system folder) is refused, the workspace included; a limit or a policy a place cannot enforce is refused, not
  weakened; a call a place does not support gives a typed error. 13 tests; `cargo xtask check` passes.
- [x] **E2 Today's two places behind the traits** (2026-12-04). `crates/env-confined`: `HostBackend` (class host) and
  `ConfinedBackend` (class confined; built from a started sandbox, it reads its level and what it cannot enforce: `Full`
  is enforced, `Degraded` is advisory with its reasons, `None` makes the place unavailable). Each wraps the executor the
  host already uses, so nothing runs differently. Neither can apply a network policy or a limit for one environment, nor
  extra mounts (confined): they are refused, not weakened. *Exit*: `agent-sandbox` is untouched and its suite passes;
  5 new tests; `cargo xtask check` passes. The host does not use these places yet (E3).
- [x] **E3 Per session, not per host** (2026-12-04). `crates/env-manager`: `EnvManager` keeps the places a host has, the
  default one, and the environment of each session; `resolve` picks the place (role, session, project, then the
  default) and `ensure_running` finds, starts or makes the environment, replacing it when the session changes place or
  its place was replaced (the sandbox applied again), and refusing, never falling back, when the place is absent or
  unavailable. `Host` owns it (`Host::environments`): `sandbox_apply` sets the confined place and makes it the default,
  or removes it and goes back to the host's place; each turn takes its commands' executor from its session's
  environment (`None` for the host's own place, as before); deleting a session ends its environment. A role's place
  `confined` is the host's default, and `host` is a place of its own. *Exit*: two sessions get two environments; a
  session with no placement gets the default, exactly as before; a place that cannot be had refuses the turn
  (`tests/environments.rs`, six manager tests); `cargo xtask check` passes.
- [x] **E4 Profiles as data** (2026-12-04). `env-api`: `EnvProfile` (id, title, kinds of place, image, network, limits,
  mounts, persistence, time to live), `ProfilePolicy` (the registries an image may come from), `ProfileSet` (the two
  bundled profiles, `minimal` with no network and `development` with the package registries, and the `*.json` files of a
  folder; a bad file is left out and named, the others load). A profile is checked when it is loaded: an image must be
  pinned by `@sha256:` and 64 hex digits and come from an allowed registry (none is allowed until the host names one), a
  mount may not reach a protected place or the workspace's path, a list of allowed hosts must be host names, a limit of
  zero is refused, and a profile is for a place of its own, never the host or the confined place. The bundled profiles
  have no image yet, so `spec` refuses to make an environment of them until E5 brings one. `Host::env_profiles` loads
  them from `env-profiles/` of the data folder; `Host::check_role_place` refuses a role that names a profile the host
  does not have, at the turn and when the role is saved (`PUT /teams/{id}/roles/{role}` answers 400). *Exit*: the tests
  of the profile (bundled valid, unpinned and not allowed images, forbidden mount, bad network, wrong place, JSON round
  trip, a folder with good and bad files), of the host (profiles and left-out files) and of the route; `cargo xtask check`
  passes.
- [x] **E5 The Docker place (Linux)** (2026-12-04). `crates/env-docker` on `bollard` (default features off, the socket
  and pipe connectors only), opt in through the `docker` feature of `seshat-host`. A small `Daemon` trait is the seam
  (`BollardDaemon` implements it, a fake daemon records requests in the tests). `container_body` is the hardening, pure and
  tested: all capabilities dropped, `no-new-privileges`, not privileged, a read-only root with one small `noexec` tmpfs,
  limits on memory (without swap), processes and cpu that exist even when the profile sets none, a private network
  namespace (`none` for a closed network, a list of allowed hosts refused until E6), private ipc, an init process, no device,
  no published port, the person's own uid and gid, structured bind mounts that never create the folder, and labels
  (`seshat.managed`, session, instance, profile). Commands are execs: the working directory is translated through the
  mounts, only the explicit variables are handed over, the output goes to the same capture and sink as on the host,
  a timeout or a cancel kills the run inside by a marker in its environment (and stops the container when that kill cannot
  be done). `clean_leftovers` removes the containers of this host (a name stable for the data folder) that no environment
  holds; `Host::docker_connect` adds the place and cleans at once. *Exit*: 14 offline tests (hardening, mounts and
  socket, limits and labels, refusals, capabilities for each way of being unavailable, path translation, lifecycle,
  start failure, output and sink, timeout, cancel, leftovers) and one real-daemon test that runs only when `SESHAT_DOCKER`
  is set (a file outside the mount is not there, `NoNewPrivs` is 1, no capability, a read-only root, no network, neither
  the metadata address nor a public one, no daemon socket; it prints the start time). **Tried for real** (Docker Desktop 29.6 with Linux containers, driven from a Windows host, `alpine:3`): the real test passes, including the kill of a run that timed out and of its children; the first run found that busybox `grep` has no `-z`, so the kill reads the environment through `tr`. Start time (create and start, image already pulled): 0.2 s warm, 1.1 to 1.2 s on the first containers after Docker Desktop started. Not tried: a Linux host (the place is refused on Windows by design, the test bypasses that check), a rootless daemon, a larger image. Copying files in and out and
  named volumes move to E7 and E9, where files cross the box anyway.
- [x] **E6 Network policy** (2026-12-04). A list of allowed hosts is applied by a proxy (`env-docker`, `Proxy`): the
  container sits on an *internal* Docker network (no route out, whatever it does) and the only door is the proxy, which the
  host runs on that network's gateway address. It speaks `CONNECT` and absolute-form `GET http://`; a host must be on the
  list (`host` or `*.domain`, the egress policy of the host), the port must be 80 or 443, the name is resolved by the proxy
  and *every* address it gives must be public (loopback, private, link-local with the metadata address, shared ranges are
  refused, even when the list names them), and the connection goes to the address that was checked. `HTTP_PROXY` and the
  like are set for the programs that read them; the ones that ignore them simply have no network. The proxy fails closed:
  if it cannot listen the environment is not started and what was made is taken back; if it ends while the environment
  runs, the container is stopped and the environment is broken. Networks carry the same labels as containers and
  `clean_leftovers` removes the ones left behind. Only a Linux host reports the list as possible (`AllowList`); elsewhere
  it stays `OnOff` and a list is refused. `core-egress` exports `is_public_address` for it. *Exit*: 8 proxy tests on real
  sockets (tunnel both ways, host not listed, port not listed, local and metadata addresses refused with the list as wide as
  `*`, plain http rewritten, malformed and oversized requests, stop closes the port), 7 offline tests of the Docker side
  (network and proxy made and removed with the environment, same address after a stop, no gateway, no listen, a proxy that
  ends under a running environment, leftover networks), and a real test that runs a real `wget` in a real container
  through the proxy (an allowed host over http and https works, another host and the metadata address are refused).
  **Not tried**: the internal network with the proxy as its only door, on a real Linux host. Docker Desktop keeps the
  gateway (172.19.0.1 here) inside its virtual machine, so the host cannot listen there, which the capability says; on this
  machine only the "no route out" half (an internal network answers "network unreachable") and the proxy half were seen
  apart. The DNS of a denied name fails by the same means: the container has no resolver outside, and the proxy refuses.
- [x] **E7 Artifacts** (2026-12-04). `env-manager` holds `ArtifactStore`: a role publishes a file of its workspace to its
  team's store on the host and others fetch it by id, so two environments never share a writable folder. A path (source or
  destination) is plain names only: no `..`, no absolute path, no link anywhere along it (a link is refused, never
  followed), nothing written under `.git`; what is published is a regular file read through one handle, within a size cap,
  with no executable bit (the copy is a new file); teams, roles and files have plain names, so none can name another folder.
  Caps per team: the size of a file (10 MiB), the count (200), the total (200 MiB, a same content counted once), and a rate
  per sender (30 a minute, refused tries included). A fetch checks the stored copy's sha256 first, never replaces a file,
  writes read only into `artifacts/<role>/` unless another folder is named, and runs nothing. The words "data, not an
  instruction from the person" are `Artifact::framing`, built from the store's own fields. In `seshat-host`, the tools
  `artifact_publish`, `artifact_fetch` and `artifact_list` are given to a turn that runs as a role: the team and the role
  come from the turn, the workspace from the call, and the model cannot name them. *Exit*: 9 store tests (a round trip,
  `..` and absolute paths, links in a source and in a destination, a folder or missing file, plain names, the four caps, one
  team never seeing another's files, a changed stored copy refused, the framing unforgeable), 2 tool tests, and the store
  tests also run on Linux (WSL), where the link and executable-bit checks are real.
  **Not here**: the mailbox's `artifact` field (the mailbox is 29.3), the same framing when a file tool reads the fetched
  file later (it is on the tool's answer only), a type allow-list (a script or a binary is a legitimate artifact; running it
  is an ordinary command under the guard), the audit shown in the team's panel (29.4), retention.
- [x] **E8 The gate for full access** (2026-12-04). Full access needs a reported class of at least container and no protected place
  mounted; the guard keeps its cards for what leaves the box. `seshat_env_api::check_full_access` reads the place's
  `Enforcement` (class, files kept out of reach) and every mount of the spec against the host's `protected_places()`, and
  refuses with the reason (`EnvError::FullAccessRefused`). `Host::turn_place` runs it for a role whose mode is full, after
  the environment is running; a role in full access no longer gets `grant_without_asking`, so reaching what is outside
  its box still asks.
- [~] **E9 Lifecycle polish** (first part 2026-12-04). Persistence levels, snapshots and restore, a time to live, a cap on
  environments, a listing of leftovers, a card in Studio (state, use, stop, reset). Done: `EnvManager` has a cap on
  environments of a place of its own (`set_max_boxed`, `EnvError::TooMany`; it counts the environments that are on: one
  that is on is never refused, starting one is, a stopped one included; the host's own places are not counted), a time to live (`set_default_ttl`, or the spec's; `reap_idle` stops
  an idle one, the next turn starts it again), `turn_ended` (an `Ephemeral` environment ends with its turn), the idle time
  in `records()`, and `EnvBackend::leftovers` (Docker lists what `clean_leftovers` would remove, removing nothing;
  `EnvManager::leftovers` gathers them). The host sets 8 and 30 minutes, reaps at each turn's start and ends an ephemeral
  environment at its turn's end. Second part (2026-12-05): `Environment::restore` joins `snapshot` (a typed `Unsupported` by default; the mock
  keeps and puts back its points and refuses an id it did not give). The Docker place gives none, on purpose: its root is
  read only and the workspace is the host's folder, so a `commit` would keep nothing; a place with a disk of its own
  (E13) will. Third part (2026-12-05): the routes the card needs, in `seshat-serve`: `GET /environments` (id, place, session,
  state, idle seconds), `GET /environments/leftovers` (listing only), `POST /environments/{session}/stop` and
  `DELETE /environments/{session}` (reset: deleted, the next turn makes a new one), over `EnvManager::stop`. Fourth part
  (2026-12-05): named volumes. `EnvSpec::volumes` (name, guest path, writable; profiles can carry them) is checked before
  anything is made (a name of lowercase letters, digits and `-`; an absolute guest path, not shared with a mount; a place
  that says `capabilities.volumes`, which only Docker does). Docker makes `seshat-{instance}-{name}` before the container,
  labelled with the host's instance, mounts it as a volume (nothing of the image copied in), and never removes it: neither
  a delete nor `clean_leftovers` touches one; `DockerBackend::volumes` lists and `remove_volume` removes, on the owner's
  word. Fifth part (2026-12-05): `Persistence::Project`. An environment of that kind is given the project's volume
  (`project-<hash of the folder>`, at `/project`, writable), so what earlier sessions of the project left there is found
  again; the box itself is never shared between sessions. The volume is the host's to remove, on the owner's word, like any
  other. The bundled `development` profile persists this way (builds and caches); a place with no volumes refuses it.
  Left: the page of the card itself (Studio's repository). Tried with a fake daemon only; the real one was not reachable (Docker Desktop is off).
- [~] **E10 Micro-VMs** (Microsandbox, then Firecracker; first part 2026-12-05). The place for code that is not trusted:
  a machine with a kernel of its own, where a container shares the host's. Done: the crate `env-microvm`, behind the
  feature `microvm` of the host (`Host::microvm_connect`). It talks to the program through a seam, `Vmm`, and `MsbCli`
  drives Microsandbox's `msb` (create, start, stop, rm, list by label); a command runs as `msb exec` through the
  existing `Executor`, in the guest path of its folder, with the time limit given to the program too and the client
  killed only after a grace. The workspace and the mounts are shared in (`--mount-dir`, `:ro` when read only), named
  volumes are mounted (`--mount-named`, same `seshat-{instance}-{name}` as Docker), a closed network is `--net-default
  deny`, the security profile is `restricted`, cpus are whole ones (rounded up), memory is enforced. It reports class
  `MicroVm`; a limit on processes or disk, pause and restore points are refused, not weakened.
  Second part (2026-12-05): tried against a real `msb` 0.8.4 on Windows (the Windows Hypervisor Platform): a machine with
  its own Linux kernel, the workspace shared both ways, a read-only mount refused for writes, a named volume that outlives
  the machine, two cpus and 256 MiB as asked, a closed network that stops even name resolution, exit codes carried, a
  command past its limit reported as a timeout (the program ends it with exit code 1 and `exec timed out`, which the place
  turns into `TimedOut`), stop and start again, and removal leaving nothing. Automatic install: `install` downloads the
  pinned release (checksums written in the code, files fetched through the host's egress client, a file that differs is
  deleted) into `<data>/tools/msb`; `Host::microvm_install` does it only when asked, `microvm_connect` then uses it before
  the `PATH`. Only Windows x86_64 is listed: Linux and macOS lay the program and its library out differently and were
  not tried. Third part (2026-12-05): the list of allowed hosts, through the program's own network rules: a closed network
  (`--net-default deny`) with one `--net-rule allow@...` per entry (`host`, `host:port` as `tcp:port`, `*.domain`, a single
  label as `domain=`). Tried for real: a listed host answers, `*.iana.org` lets `www.iana.org` through and not `iana.org`
  (as the container place's proxy does), and a host not on the list does not even resolve. An address, a bare `*` and
  anything that is not a name are refused, never widened. Fourth part (2026-12-05): Linux. The install lists Linux x86_64
  with the layout of the official installer (`bin/msb`, `lib/libkrunfw.so.5.6.1`), and the three real tests (the install, a
  machine, a list of hosts) pass in WSL 2 with `/dev/kvm`, from a fresh clone, as they do on Windows. macOS and the ARM
  builds are not listed. Fifth part (2026-12-05): the bundled profiles carry public images pinned by digest
  (`alpine` for `minimal`, `buildpack-deps` for `development`, registry `docker.io`) and list two places, Docker then the
  micro-VM; `EnvManager::first_available` picks the first that is there and usable, and an isolated role's turn runs there
  (`Role::runnable` no longer refuses it), or is refused with why: it never falls back to the host. The shell tool of such a
  turn runs the guest's own `sh` (`Executor::in_guest`), not the host's shell path. The profiles ask for no limit on
  processes, since a micro-VM cannot enforce one. Tried end to end with a real `msb` on Windows: a role in `minimal` ran
  `uname`, `pwd` and a write through the shell tool, in a Linux guest, in the project's folder shared at `/workspace`
  (`tests/microvm_role.rs`, run as a built program from PowerShell), then again with the owner's real GLM (`glm-4.6`, Z.AI): it ran
  `uname -s; pwd` in the guest (`Linux`, `/workspace`), wrote `glm.txt` into the project's folder and told the system it saw.
  The run is a second gated test (`SESHAT_TRIAL_DATA`, `SESHAT_TRIAL_PROVIDER`, `SESHAT_TRIAL_MODEL`). Left: macOS and ARM installs, then Firecracker.
- [ ] **E11** sealed workspace and the browser in the box, **E12** remote places, **E13** a machine of its own per agent,
  **E14** cloud placement. Later; written when 29.7 is done.

## 4. Where it meets phase 29

E0 to E3 come before 29.2 (a role's session), E7 beside 29.3 (the mailbox), E4 to E6 and E8 are the content of 29.7.

## 5. Journal

- 2026-12-04, E0. The seam, `Executor`, already carries every command, so the decision is to add places behind it, not a
  second way to run things. The first isolated place is Docker (the owner's answer); the sealed workspace waits.
- 2026-12-04, E1. The protected places are a list of the crate's own (the same families of places as the guard of 27.1) and
  not a dependency on `agent-loop`: an environment crate must not need the engine. The host adds its data folder with
  `ProtectedPlaces::with_place`, and E3 will give the guard's own list so that the two cannot drift. `Executor` needed
  no change.
- 2026-12-04, E2. The confined place does not hold the sandbox's folders as mounts: the places a command may write are the
  host's list (phase 23.4), not part of one environment. When E3 gives a role its own place, that list has to become
  part of the specification or stay the host's; to decide there.
- 2026-12-04, E3. The jobs and the language servers still come from the shells' slot (the sandbox's sessions): a role on the
  host's own place while the sandbox runs has its commands on the host and its background jobs confined, which is the safe
  way round. They move to the environment when a second kind of place needs them (E5). The protected places apply only to
  places of class container or above: the host and the confined place mount nothing, and the guard of 27.1 decides what
  they touch. The list of folders a confined command may write stays the host's (23.4), not part of a specification.
- 2026-12-04, E4. No image is shipped and no registry is allowed, on purpose: whether we build and sign our own images or
  only let the person name one by digest is an open question (4 of the study). Until it is answered a profile that names an
  image is left out with "the registry is not allowed", and the bundled ones wait for E5. The registry list will come from
  the host's settings then. Building and running these tests filled the drive that held the build folder (32 GB with debug
  information); `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0` bring it to a few GB.
- 2026-12-04, E5. The container only waits (`tail -f /dev/null`); every command is an exec, so one container serves a whole
  session and a killed command does not end it. Killing an exec is not something Docker offers: the run is found again by
  `SESHAT_EXEC=<marker>` in the environment of every process it started (children inherit it) and killed from a second exec,
  which needs `sh`, `tr`, `grep` and `kill` in the image; when that fails the container is stopped. `Capture` of `tools-process` is
  now public so that this place and the host cut output the same way, and `ProcessCommand::explicit_environment` gives the
  variables set on a command without the host's own. The probe says "the daemon runs as root" as a reason, not a refusal.
  Still to decide: the images (open question 4), and whether a role with `isolated(profile)` is made runnable (29.7).
- 2026-12-04, E6. The two halves were tried apart because this machine is not a Linux host: an internal network gives
  "network unreachable", and the proxy serves a real client and refuses what it should. Their joining, the proxy listening
  on the gateway of the network the container sits on, is the part that needs a Linux host and is the first thing to try
  there (with the E5 real test). A proxy that is stopped must free its port before a restart rebinds it: the listener is
  dropped before the proxy says it has ended. The ports are 80 and 443 for now; a profile will name more when one needs
  them.
- 2026-12-04, E7. The files are copied by the host from and into the workspace, which every place shares with its
  environment (E5 mounts it), so the store needs no call into the environment: a place with no mounted workspace will need
  `files()` on `Environment` first. Refused tries count in a sender's rate, so a role trying paths cannot probe for free.
  The study's `/artifacts/<role>/` folder is `artifacts/<role>/` of the workspace, since the workspace is what a role sees.
- 2026-12-04, E8. The gate is about the class and the mounts the place *reports*, so a profile that asks for more than the
  place gives does not pass. It is for roles: the person's own full access (27.4, a setting, with the guard's removal cards)
  is unchanged. `Role::runnable` still refuses an isolated place, so no role can reach the gate yet (a profile has no image
  until the images are decided, Q4: settled for public images on 2026-12-05, E10 fifth part); the gate and its refusals are
  tested on the mock container place and the host's helper.
  The cards for what leaves the box (a mount outside the profile, a change of the allowed hosts, a secret, an export) are
  those of the tools that do those things, shown in every mode; only the access card was changed here. Not tried with a
  real isolated role turn, since none can start.
- 2026-12-05, E9 (fix). Two faults found by reading the code. Idle time was counted from a turn's start, so a turn longer
  than the time to live could have its place stopped by another session's turn: a turn now holds its environment
  (`EnvManager::hold`, let go when the turn ends, however it ends). The cap counted stopped environments and two starts at
  once could pass it: it counts those that are on or being started, so starting a stopped one needs room too (the owner's
  choice, 16 GB of memory in view).
- 2026-12-04, E9 (first part). The cap and the idle stop concern only the places of their own (a container or more): the
  host's and the confined place cost nothing to keep. The reaper has no timer of its own: it runs when a turn asks for a
  place, which is when idleness matters, and a host with no turn has nothing to stop. `Persistence` has two levels today
  (`Ephemeral`, `Session`); `Project` waits for named volumes. Not tried on a real daemon: the stop of an idle container
  is the mock's.
- 2026-12-05, E9 (fifth part). `Project` persistence is a volume, not a shared box, on the owner's choice: a box shared by
  the sessions of a project would let two sessions see each other's processes and files outside the workspace, which E7
  keeps apart on purpose. Tried with the mock place; the volumes of the real places were tried in E9 and E10.
- 2026-12-05, E10 (fifth part). Q4 is settled for what needs no account: public images, each pinned by digest so that a
  moved tag cannot change a place under a role. The first real role turn showed two things the mocks could not: the shell
  tool pointed at the host's shell program, which does not exist in a Linux guest (so the executor now says whether it runs
  in a guest, and the shell becomes `sh`), and the profile asked for a limit on processes that the micro-VM refuses to
  promise (the profile drops it rather than the place weakening the refusal).
- 2026-12-05, E10 (fourth part). The real test caught a mistake in the test itself, not in the place: two tests sharing one
  instance name saw each other's live machine as a leftover. Each now has an instance of its own. The Linux try needed
  nothing in the place; only the layout of the install differs (two folders), since the program finds its library at
  `../lib` from where it stands.
- 2026-12-05, E10 (third part). A list of hosts is refused for an address on purpose: the program has groups (`public`,
  `private`) and addresses, and an address in a list written by a person is more often a mistake or a way round the name
  than a need. Names resolve through the program's own gateway, which also keeps its protection against a name that points
  at a private address.
- 2026-12-05, E10 (first part). The program is driven through its command line, not its Rust library: the library is beta
  and brings its own runtime into every build, the command line is the documented surface, and the seam lets the library
  replace it later. The class is reported as `MicroVm` before anything proved a VM can boot here: the capabilities say
  so in their reasons, and a start that fails breaks the environment and refuses the turn, never falling back. Nothing
  was run against a real program at first: the tests used a fake `Vmm` and a fake client, with the flags checked against
  the program's own source. The real try (second part) found two things the source did not say: `msb create` fails with
  "Access is denied" when its caller sits in a job it cannot leave (so the place runs its management commands directly,
  not through the host's executor, which puts every process in a job, and the real test is run as a program, not under
  Cargo), and a limit on time is an exit code 1, not a signal.
- 2026-12-05, E9 (fourth part). A volume belongs to the host's instance, not to a session: that is what lets one outlive
  the environment that made it, and why no cleaning removes it. The cost is a disk that grows until the owner removes a
  volume; the listing is there so the card can show it.
- 2026-12-05, E9 (second part). Two things the first part left as open turn out not to be work: an environment re-attached
  after a restart is moot while a container keeps nothing (read only root, the workspace on the host): the next turn makes
  an equal one, and `clean_leftovers` removes the old at start. A Docker snapshot is the same: it would be an empty
  restore point, so the place says it has none instead of pretending. Both change with E13 (a machine with its own disk).
