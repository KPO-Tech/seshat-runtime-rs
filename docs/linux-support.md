# Linux support for Seshat Studio: audit and ordered plan

> **2026-11-27:** the Tauri app (`apps/seshat-studio-tauri`) this page describes was removed (ADR 0018); the page is kept as history, and its paths and `make` targets no longer exist.

- **Status:** audit 2026-11-24; **14.23a implemented** the same day (platform gate and CI jobs). No Linux build was run
  on this machine; the Linux compile and runtime checks are left to CI (listed at the end).
- **Owner's direction:** Linux first for the public; Windows stays supported; macOS later.
- **Roadmap:** [14.23](roadmap/phase-14-host.md#-1423-linux-support-for-seshat-studio-audited-2026-11-24-1423a-done).
- **Decision record:** [ADR 0014](decisions/0014-linux-first-and-windows-supported.md) (proposed).
- **Related:** [ADR 0008](decisions/0008-host-and-rich-apps-on-tauri.md) (Tauri and the per-OS webview),
  [ADR 0010](decisions/0010-sandbox-sidecar-here-and-on.md) (the sandbox sidecar, on by default),
  14.9f5 (no embedded webview), 14.9f2 (Windows notifications), 14.9f3 (Windows credential store).

## Why this document exists

The owner's plan is to make Seshat Studio known on Linux first, keep Windows usable for anyone who can install it, and
consider macOS later. The browser panel, the host and the model layer are already cross-platform; the desktop shell and
its native features are not. This page records what is missing, **why each gap matters**, which ones block a release,
and the order to close them, so a later session does not rediscover the same faults or mistake a green Linux workspace
check for a working Linux app.

It is deliberately written before any Linux packaging work. The first release must not be the build that ships
`seshat-sandboxd` beside the binary: before 14.23a, that build refused every turn on Linux (see the P0 below).

## Summary

| Area | State on Linux | Severity | Why it matters |
|---|---|---|---|
| Sandbox default | Landlock + seccomp backend (14.23c, ADR 0015), probed by the app before it is turned on | **P0 fixed** | Before 14.23a, a shipped Linux build refused every turn |
| Keychain | Secret Service with a `secrets.json` (0600) fallback (14.23b) | done | API keys and ChatGPT tokens stay in a file |
| Notifications | `notify-rust` over D-Bus (14.23b) | done | The person is never told a task finished while away |
| Packaging | `make studio-bundle` builds deb, rpm and AppImage with the sidecar (14.23d); 22.04 baseline, Fedora and Windows installers not yet tried | P1 partly done | There is nothing to install or hand over |
| CI | 14.23a adds jobs that build `src-tauri` and `seshat-sandboxd` on Linux and Windows | P1 fixed | Windows-only and Linux-only compile failures went unseen |
| Linux sandbox backend | Done (14.23c): filesystem by Landlock, network by seccomp; `degraded`, said so | P1 done | An agent runs commands unconfined, or the app refuses to run |
| Process lifecycle | Done (14.23e): `guarded` ends `llama-server` and browsers about a second after a killed host | P2 done | An abruptly killed host leaves `llama-server` and shells behind |
| Browser detection | `PATH` and `/snap/bin`; Flatpak by `SESHAT_BROWSER` (14.23f) | P2 done | The internal browser may be unavailable without a clear reason |
| GPU detection | NVIDIA, and AMD and Intel from `/sys/class/drm` (14.23f) | P3 done | AMD/Intel Linux gets the CPU llama.cpp build recommended |
| Window/rendering | WebKitGTK, custom titlebar, Wayland untested | P2/P3 | Visual and interaction differences from Windows |

**Minimum for a usable Linux build (internal or beta):** 14.23a (done: gate the sandbox, compile in CI) + 14.23b
(keychain and notifications) + 14.23d (packages). **Minimum before calling Linux stable:** 14.23c (a real sandbox
backend) and 14.23e (no orphan processes).

## Decisions already made

These come from the owner's direction and the existing records; ADR 0014 puts them together.

1. **Linux is the first public target.** It needs no paid developer programme and no notarization (Windows also has no
   distribution fee, but its installers face SmartScreen unless signed; macOS needs the paid Apple programme), and the
   browser panel already drives Chromium/Chrome/Firefox there.
2. **Windows is not abandoned.** It remains a supported development and distribution target. The Windows-only
   implementations stay; Linux gets modules beside them. No Windows feature is removed to simplify Linux.
3. **macOS comes after Linux.** A polished macOS distribution needs the Apple Developer Program (99 USD/year) for
   Developer ID signing and notarization; without it Gatekeeper makes the first launch awkward. Not in 14.23.
4. **No native WebView2 pane in the panel.** 14.9f5 already decided this: the cross-platform screencast panel is the
   one browser shown in Studio. The native pane would be Windows-only, would need Tauri's `unstable` multi-webview, a
   second WebView2 environment and a proxy for the egress policy, and would not help Linux at all.
5. **No paid licence is needed to distribute on Windows.** Tauri is MIT/Apache-2.0; the WebView2 Runtime is a free
   redistributable (preinstalled on Windows 11, bootstrapper on Windows 10). What costs money is optional code signing
   for SmartScreen trust, not a distribution licence. Details in [Costs and licences](#costs-and-licences).
6. **A sandbox that is asked for must never silently run unconfined.** The host's existing rule is right; the Linux
   problem is that the platform has no backend yet. Until 14.23c, Linux must either leave the sandbox off with a clear
   message, or refuse with a clear message — never pretend it is confining.

## The P0: a Linux build that ships the sidecar refuses every turn

The exact chain **before 14.23a**, with the files to read:

1. `make studio-release` builds `seshat-sandboxd` and copies it next to the Studio binary (or the bundle will, once
   `externalBin` exists). `apps/seshat-studio-tauri/src-tauri/src/backend.rs::start_sandbox` finds it with
   `current_exe().with_file_name("seshat-sandboxd")`.
2. Before 14.23a, `Host::sandbox_prepare` (`crates/seshat-host/src/sandbox.rs`) set `settings.enabled = true` when the
   person had not decided yet — **on every platform**. The comment said "on, unless the person turned it off"; nothing
   checked whether this host had a backend.
3. `start_sandbox` calls `host.sandbox_start(...)`, which calls `sandbox_apply`, which calls `Sandbox::start`
   (`crates/seshat-sandbox/src/lib.rs`).
4. On Linux, `sidecars/seshat-sandboxd/src/confinement.rs` returns `LEVEL_NONE` from `level()`, with the reasons
   "filesystem confinement is not implemented on this platform" and "network confinement is not implemented on this
   platform". `Sandbox::start` refuses a level below `Degraded`; the error is logged to `stderr`.
5. The settings remain `enabled = true`. `Host::refuse_unconfined` (`crates/seshat-host/src/turn.rs`) sees
   `sandbox_missing()` and refuses every turn: "the sandbox is on but not running: apply the sandbox settings first".
   In a GUI there is no console, so the person sees only the refusal.

A Linux build **without** the sidecar still runs, but unconfined: `start_sandbox` returns before `sandbox_prepare` when
the program is missing, so the default settings stay off. That is not a solution; it is the other half of the same
problem (silent absence of the protection instead of silent refusal).

Before 14.23a, `crates/seshat-serve/src/sandbox.rs` made the UI worse: `project_available` was true when the sidecar
**file exists**, not when the platform could enforce anything, so Settings could offer "Project" on Linux and fail on
apply. 14.23a makes it require `sandbox_supported()` as well.

**The gate (14.23a, implemented 2026-11-24):** `sandbox_supported()` is used in `sandbox_prepare`, in `start_sandbox`
and in the `/settings/sandbox` answer. On Linux without a backend: the sandbox is off, the sidecar is not started, and
Settings says why. Turns run on the host, which is the existing "sandbox off" behavior, not a silent fallback from
"sandbox on".

## Audit by area

### 1. Sandbox

**What exists.** `sidecars/seshat-sandboxd` is a separate workspace with its own toolchain pin and its own `unsafe`
rules. Its Unix process layer is already there: `process_unix.rs` creates a process group and kills the tree with
`kill(-pid, SIGKILL)`, tested. `exec.rs` enforces the deadline, the output cap and a cleared environment on every OS.

**What is missing.**

- A Linux confinement backend. `confinement.rs` compiles on Linux only to report `none`; `protect`/`unprotect` are
  Windows-only commands. The protocol already reserves `CAP_LANDLOCK` and `CAP_SECCOMP`, and the comments say Linux/macOS
  are expected to get isolation from the runtime's microVM backend (ADR-0003 in the Go repository), not from this sidecar.
- `default_deny_read` (`crates/seshat-host/src/sandbox.rs`) names Windows browser profiles (`LOCALAPPDATA`, `APPDATA`).
  On Linux it covers the home dotfiles (`.ssh`, `.gnupg`, `.aws`, `.kube`, `.docker`, `.config/gh`, `.npmrc`) and the
  app's own files (`sessions.db`, `secrets.json`, ...), but misses Chrome/Chromium/Brave/Edge/Firefox profiles, Snap and
  Flatpak browser data, and `~/.local/share/keyrings`.
- `Run.allow_network` is carried in the protocol but not acted on by `exec.rs` or `confinement.rs`. On Windows the
  strict profile has no network and the project profile has it; the field is not what decides. On Linux there is no
  enforcement at all yet.

**Why Landlock, and what it cannot do.** Landlock is unprivileged, inherited across `exec`, available on the kernels
Ubuntu 22.04+ ships, and lets the sidecar confine filesystem access without a VM. It is additive: rules grant access,
they do not deny a path under an already-allowed parent. So `deny_read` cannot be implemented as "allow `/`, deny
`~/.ssh`"; the backend must build an allowlist (system directories, toolchains, the working directory) and leave the
denied paths out, or use a mount namespace (bubblewrap) to mask them. For network, Landlock ABI 4 (Linux 6.7) covers TCP
bind/connect; Ubuntu 22.04's 5.15 has only ABI 1, and UDP and raw sockets need seccomp or a network namespace there. That
is why 14.23c starts with filesystem confinement and
reports a degraded level until network is covered; `require_full` then refuses instead of pretending.

**Why not simply report `degraded` with only the limits.** It would let turns run, but it would also let Studio say
"sandbox: degraded" while commands are completely unconfined. The host's product rule is that confinement asked for is
confinement applied; a limits-only mode is a different feature and needs its own decision. Until Landlock exists, the
honest state is "sandbox unavailable on Linux" (off) and a clear Settings message.

### 2. Keychain

`apps/seshat-studio-tauri/src-tauri/src/keychain.rs` has only `WindowsVault` (`keyring-core` +
`windows-native-keyring-store`). `backend.rs::with_keychain` is `#[cfg(windows)]`; elsewhere the host keeps
`FileSecrets` (`crates/seshat-host/src/secrets.rs`), a JSON file with mode 0600 on Unix. That works, but:

- API keys, MCP server environment values, web-search keys and the ChatGPT tokens live in clear text;
- `native.secureStore` is declared in the page and has no window side (it is unused today, so not a functional bug);
- the error text in `keychain.rs` says "Windows' credential store", which would be wrong on another store.

The reusable part is `CredentialSecrets<V>`: chunking, read-back, deletion, migration of an older `secrets.json`. A Linux
`Vault` can sit beside `WindowsVault`:

- **Secret Service** via `zbus-secret-service-keyring-store` (the Linux default of the `keyring` v4 `v1` feature): GNOME
  Keyring/KWallet, a session D-Bus, the right desktop behavior. It may prompt to unlock the keyring on first use.
- **Headless fallback:** `linux-keyutils-keyring-store` uses the kernel keyring and needs no D-Bus, but its persistence
  is not the same promise as a desktop keyring. Prefer an explicit fallback to `secrets.json` with a warning in Settings,
  or keyutils only when the person accepts the difference.
- **Migration:** call `move_file_into` on Linux too, read each key back, then remove the file; on failure keep the file
  for the run and say so.
- **Messages:** make the store name a parameter, never "Windows" in a generic path.

Flatpak/Snap are not in the first release, but Secret Service through the desktop portal is the reason to keep the
implementation behind the existing `Secrets` trait rather than binding it to a file path.

### 3. Notifications

`apps/seshat-studio-tauri/src-tauri/src/notify.rs`: the `#[cfg(not(windows))]` implementation returns `Ok(())` without showing
anything. The page (`stores/notifications.ts`) decides when the window is not in front and calls
`native.notify.show`; on Linux it believes the person was told. That is a silent feature loss, not a crash.

Use `tauri-plugin-notification` (it supports Linux and macOS; since 2.7 it keeps the D-Bus connection open, which fixes
GNOME notifications closing immediately) for the non-Windows path, and keep the existing WinRT toast on Windows. A
desktop entry and icon come with packaging (14.23d); without them the notification has no proper app identity. Clicks on
notifications are not implemented on any platform yet (`native.notify.onOpen` is absent); that is not a Linux-specific
gap.

### 4. Processes

The cross-platform base is good:

- `crates/seshat-tools/src/process/mod.rs`: `ProcessGroup::leader()` + `KillOnDrop` on Unix, job object on Windows.
- `crates/seshat-host/src/server_process.rs`: the same for `llama-server`.
- `sidecars/seshat-sandboxd/src/process_unix.rs`: process group, tree kill, test.
- `apps/seshat-studio-tauri/src-tauri/src/terminal.rs`: `portable-pty`, `$SHELL` else `/bin/sh`, `TERM=xterm-256color`.

The gap is an **abrupt** host death. On Unix, dropping the process kills its group, but a `SIGKILL`/crash of the host runs
no destructor; `llama-server`, a terminal shell or a browser can survive. `server_process.rs` documents this and its
"host killed" test is `#[cfg(windows)]` only. Options: `prctl(PR_SET_PDEATHSIG)` in a narrowly reviewed `pre_exec`
(the workspace forbids `unsafe`; put it in the sidecar/dedicated crate or extend `process-wrap`), a tiny supervisor, or
cleanup by PID/port at the next start. This is robustness, not a first-launch blocker, but it must be fixed before
calling Linux stable.

### 5. Packaging and CI

`apps/seshat-studio-tauri/src-tauri/tauri.conf.json` has `"bundle": { "active": false }`. Consequences:

- `make studio-release` produces the binary and copies `seshat-sandboxd` beside it, but no `.deb`, `.rpm` or AppImage,
  no desktop entry, no icons installed, no dependency metadata.
- There is no `bundle.externalBin`, so a Tauri bundle would not carry the sidecar. Tauri expects
  `binaries/seshat-sandboxd-$TARGET_TRIPLE` at build time and renames it beside the app on install; a staging step is
  needed.
- `.github/workflows/ci.yml` compiles the workspace and the page, but **not** `apps/seshat-studio-tauri/src-tauri` and **not**
  `sidecars/seshat-sandboxd`. The Linux Tauri build has never been exercised in CI; Windows `src-tauri` can regress
  unseen as well.

**Linux packaging choices:**

- Build on **Ubuntu 22.04 or Debian 12** for the oldest glibc/WebKitGTK 4.1 baseline. Building on Ubuntu 24.04 can
  raise the minimum glibc and break 22.04.
- Build dependencies: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `librsvg2-dev`, `patchelf`; add
  `libayatana-appindicator3-dev` (or `libappindicator3-dev`) only if a tray is added later (there is none today).
- Targets for the first release: `deb` and `appimage`; `rpm` is useful for Fedora and cheap to add after the first two
  pass.
- `.deb` dependencies are generated by Tauri (`libwebkit2gtk-4.1-0`, `libgtk-3-0`); verify on a clean VM.
- AppImage is large (tens of MB) with WebKitGTK/GTK; test on Ubuntu 22.04, Ubuntu 24.04 and Fedora, X11 and Wayland. On some NVIDIA
  systems `WEBKIT_DISABLE_DMABUF_RENDERER=1` or `WEBKIT_DISABLE_COMPOSITING_MODE=1` is needed; document the fallback,
  do not make it the default.
- Windows: enabling the bundle adds NSIS/MSI. WebView2 is free; unsigned installers show SmartScreen but install. Keep
  the Windows build in CI.

### 6. Browser and local models

The browser layer is already cross-platform:

- `crates/seshat-web/src/browser/mod.rs` knows Chrome, Edge, Brave, Vivaldi, Opera, Chromium and Firefox. On Linux it
  looks on `PATH` (`google-chrome`, `chromium`, `firefox`, ...); `SESHAT_BROWSER` overrides it.
- The internal browser is headless Chromium or Firefox; the installed-browser mode opens a window on a lasting profile.
- Snap/Flatpak browsers are often not on the GUI `PATH` (`/snap/bin`, Flatpak exports). Add those places or document
  `SESHAT_BROWSER`. If no drivable browser is found, `web_fetch` pages that need JavaScript fail; the app should say so.
- On Ubuntu 24.04 the AppArmor restriction on unprivileged user namespaces can make Chrome's own sandbox refuse to
  start. Test it; do not add `--no-sandbox` by default.

Local models are mostly ready: `crates/seshat-local/src/install.rs` already maps Linux `ubuntu-x64`, `ubuntu-vulkan-x64`
and `ubuntu-arm64` assets, and tar extraction keeps executable bits. `crates/seshat-host/src/gpu.rs` detects NVIDIA
through `nvidia-smi`; AMD/Intel are not detected on Linux, so the CPU build is recommended even when a Vulkan build
exists. That is a recommendation gap, not a blocker (the user can choose Vulkan).

### 7. Window, PATH and rendering

- **WebKitGTK** is not Chromium (ADR 0008): fonts, blur and some animations can differ. Test the page, not just the
  binary.
- **Custom titlebar** (`decorations(false)`): drag regions, resize borders, maximize/restore and the window controls need
  a real X11 and Wayland test.
- **GUI `PATH`:** a desktop-launched app does not inherit `.bashrc`/`.zshrc`. This affects `code`, `git`, `nvidia-smi`,
  browser detection and `llama-server`. Tauri recommends `fix-path-env`; otherwise resolve the login shell's PATH.
- **Terminal:** `$SHELL` may be unset in a GUI launch; the fallback `/bin/sh` works but is not the person's shell.
- **Editor:** `open_in_editor` hardcodes `code` on both platforms; `codium` or `$EDITOR` are not tried. Improvement, not
  a blocker.

## Why the order is what it is

- **14.23a before anything else** because a Linux build that ships the sidecar is unusable, and because CI cannot see
  Linux `src-tauri`/`sandboxd` breakage today.
- **14.23b and 14.23d can run in parallel after 14.23a.** Keychain and notifications are user-facing parity; packaging
  makes test builds installable. Neither changes the sandbox.
- **14.23c before a public stable release.** A coding agent runs commands; shipping it unconfined on the platform that
  is first for public users is not acceptable. A beta may run with the sandbox explicitly off and a clear banner, but
  the stable release needs Landlock.
- **14.23e after the sandbox**, because both touch process trees; the sandbox must not be built on a lifecycle that
  leaks processes.
- **14.23f last**, because Wayland/GPU/browser/PATH polish should be tested against packages that exist.

## Roadmap 14.23

The step is in [phase 14](roadmap/phase-14-host.md#-1423-linux-support-for-seshat-studio-audited-2026-11-24-1423a-done).
Its sub-steps and exit criteria:

### 14.23a — Build and the sandbox gate (P0, done 2026-11-24)

- `sandbox_supported()` is public in `seshat-host` and returns true only on Windows until 14.23c adds the Linux backend.
  `sandbox_settings()` reports the sandbox off where unsupported, `set_sandbox_settings()` refuses to enable it, and
  `sandbox_prepare()` no longer turns it on.
- Studio returns before looking for the sidecar on an unsupported platform; `/settings/sandbox` requires support for
  `project_available`, explains the platform reason, and a `PUT mode: project` is refused by the host gate.
- CI has `studio-shell` (Linux and Windows, with the page built first because `tauri::generate_context!` embeds `dist`)
  and `sandboxd` (Linux and Windows) jobs. The old `studio` page job is unchanged.
- **Checked locally on Windows:** `cargo xtask check --no-window` (all workspace checks), host `extras` (16 tests),
  serve `mcp` (5 tests), Clippy on both crates, and the Tauri shell build. The Linux-specific branches are not run here;
  the new CI jobs do that.
- **Exit:** a Linux build starts and answers a chat; no "sandbox is on but not running"; Settings does not offer an
  unavailable sandbox; Windows `cargo xtask check` and `src-tauri` still pass.

### 14.23b — Keychain and notifications (P1, ~3–4 days)

- Linux `Vault` over Secret Service (`zbus-secret-service-keyring-store`), file fallback with a Settings warning,
  migration of `secrets.json`.
- Linux notifications through `tauri-plugin-notification` (keep the Windows toast); desktop identity comes with 14.23d.
- Tests: key round trip, migration, missing keyring fallback; notification command returns success only when the plugin
  accepted it.
- **Exit:** a key survives a restart without `secrets.json` when a keyring is available; a notification appears when the
  window is not focused; Windows unchanged.

### 14.23c — Linux sandbox backend (P1 security, ~8–12 days)

- Write an ADR choosing Landlock + seccomp for local Linux (or a microVM, if the owner prefers the stronger boundary;
  the cost is much higher).
- Landlock filesystem: allowlist system/toolchain/project paths, writes confined to the project, `deny_read` respected
  by construction or by a mount namespace.
- Network: `allow_network = false` blocks TCP (Landlock ABI 4 where the kernel has it; Ubuntu 22.04's 5.15 has ABI 1, so
  seccomp or a network namespace there) and the remaining socket families; `allow_network = true` leaves it open.
- Report `CAP_LANDLOCK`, `CAP_NETWORK_DENY` and the level actually applied; `degraded` until both filesystem and network
  are covered, `full` only then.
- Linux `default_deny_read`: Chrome/Chromium/Brave/Edge/Firefox, Snap/Flatpak profiles, keyrings, cloud/SSH/GPG files.
- Tests: write outside the project refused, `.ssh`/browser profile refused, network blocked, `git`/`npm`/dev server
  work in the project, no silent fallback.
- **Exit:** sandbox on by default on Linux, commands confined, `require_full` refuses a partial backend, tests green.

### 14.23d — Packaging and release (P1 distribution, ~4–6 days, parallel with 14.23b/c)

- `bundle.active = true`, targets `deb`, `rpm`, `appimage` on Linux and `nsis`, `msi` on Windows; metadata, icons,
  category, descriptions.
- Stage `seshat-sandboxd-$TARGET_TRIPLE` for `bundle.externalBin`; verify `current_exe().with_file_name` finds it in
  both the `.deb` and the AppImage.
- CI builds and uploads artifacts on Ubuntu 22.04 (baseline) and tests on Ubuntu 24.04; Windows installer artifact.
- Docs: dependencies, `chmod +x` for AppImage, keyring, browser, known limitations.
- **Exit:** a clean Ubuntu 22.04 installs the `.deb`; the AppImage runs on Ubuntu 24.04 and Fedora; the sidecar is found;
  the Windows installer still installs and runs.

### 14.23e — Process lifecycle (P2, ~2–3 days)

- Parent-death signal or supervisor for `llama-server`, terminal shells and browsers, or stale-process cleanup at
  startup.
- Unix test that kills the host abruptly and checks no `llama-server`/shell survives; keep the Windows test.
- **Exit:** no orphan after `SIGKILL` of the host.

### 14.23f — Platform polish and validation (P3, ~4–6 days)

- `fix-path-env`/login-shell PATH; Snap/Flatpak browser discovery; `SESHAT_BROWSER` documentation.
- WebKitGTK/Wayland/NVIDIA tests; custom titlebar; dialogs; terminal.
- AMD/Intel GPU detection or a clear manual Vulkan choice.
- Matrix: Ubuntu 22.04/24.04, Fedora, X11/Wayland; Windows smoke test.
- **Exit:** release checklist green on the two main distributions; limitations documented.

**Not in 14.23:** macOS (needs a Mac and 99 USD/year for notarization), Flatpak/Snap publication, code signing on Linux
(optional GPG), auto-update, a native embedded webview, any change to the Windows sandbox profiles or credential store.

## Windows guardrails

The Linux work must not turn Windows into a second-class build:

- Keep the `#[cfg(windows)]` modules and tests; add Linux modules beside them, do not replace shared code with Unix-only
  assumptions.
- `sandbox_supported()` returns true on Windows; `sandbox_prepare` keeps enabling the project profile there.
- Keep `cargo xtask check` on Windows and add a Windows `src-tauri` build plus `seshat-sandboxd` tests to CI.
- Keep the Windows toast, Credential Manager and AppContainer/SID code untouched.
- Enable the Windows bundle (NSIS/MSI) in 14.23d and test the installer; unsigned is acceptable, SmartScreen warns.
- `make studio-release` must still produce a usable Windows binary while the Linux path is being built.

## Costs and licences

This is the part that caused confusion; recorded here so it is not reopened from memory. Prices are approximate and
were checked on 2026-11-24; verify them before a purchase.

| Item | Cost | Notes |
|---|---|---|
| Tauri | Free (MIT/Apache-2.0) | No distribution licence |
| WebView2 Runtime | Free | Windows 11 has it; Windows 10 uses the Evergreen bootstrapper; redistribution allowed |
| Windows app distribution | Free | No per-app licence; unsigned builds install after a SmartScreen warning |
| Windows code signing (optional) | OV certificate ~150–300 USD/year; Azure Artifact Signing ~10 USD/month if eligible | For SmartScreen trust, not the right to distribute; a new certificate can still be warned about |
| macOS outside the App Store | 99 USD/year (Apple Developer Program) | Developer ID + notarization for a clean Gatekeeper launch; without it, "Open Anyway" |
| Linux | Free | AppImage, deb, rpm; Flathub/Snap free but reviewed |
| Linux code signing | Optional | GPG for a repository or AppImage; not required to run |

The Windows development machine still needs a Windows licence for the OS; that is not a licence to distribute the app.

## Open questions for the owner

1. **Linux sandbox:** Landlock + seccomp (pragmatic, no VM, weaker than a VM boundary) or the microVM backend ADR-0003
   anticipated (stronger, much more work: KVM, image, networking, no GPU passthrough)? Recommendation: Landlock first,
   documented, microVM later if the threat model needs it.
2. **Linux beta:** is a build with the sandbox explicitly off and a visible warning acceptable for early testers, or
   should the first public Linux build wait for 14.23c? Recommendation: internal testers only before 14.23c; public
   beta after it.
3. **Keychain fallback:** Secret Service only (and a clear error when no keyring) or `secrets.json` fallback (0600) with
   a warning? Recommendation: fallback, because minimal WMs and SSH sessions are common; never silent.
4. **Packaging:** `.deb` + AppImage first, rpm after; Flatpak/Snap later. Confirm.
5. **macOS:** after Linux stable, with the 99 USD/year programme; no date yet.

## Verification to run on a Linux machine

The audit was a static read; these are the checks that need the actual platform (the CI jobs added by 14.23a run the
builds and sidecar tests):

```sh
# Workspace (same as CI)
cargo xtask check

# The sidecar (own workspace, own toolchain pin)
cd sidecars/seshat-sandboxd
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# The Tauri shell (system libraries required)
cd apps/seshat-studio-tauri/src-tauri
cargo check

# Packages
cd apps/seshat-studio-tauri
npm ci
npx tauri build --bundles deb,appimage
```

Manual matrix: install the `.deb` on a clean Ubuntu 22.04; run the AppImage on Ubuntu 24.04 and Fedora; launch under
X11 and Wayland; type a chat; open the terminal; open the browser panel with Chromium and with Firefox; restart and
check a keychain key; trigger a notification with the window unfocused; run a command that writes outside the project
and one that reads `~/.ssh`; kill the host with `SIGKILL` and check for `llama-server`/shells. Windows: `cargo xtask
check`, `src-tauri` build, NSIS install, one chat, one sandboxed command, one notification.

## Limits of this audit

- It is a static read on 2026-11-24; no Linux build, package or window was run here. A green `cargo xtask check
  --no-window` on Linux would not prove `src-tauri` compiles, the sidecar bundles, or the window renders.
- The sandbox design (Landlock vs microVM) is not decided; 14.23c starts with that ADR.
- The effort estimates are for one developer familiar with the code, excluding the time to set up a Linux VM/CI and to
  test on real distributions.
