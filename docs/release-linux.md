# First public release of Seshat Studio on Linux: what is done, what is left

> **2026-11-27:** the Tauri app (`apps/seshat-studio-tauri`) this page describes was removed (ADR 0018); the page is kept as history, and its paths and `make` targets no longer exist.

Written 2026-11-25. Linux is the first public target (the owner's direction, [ADR 0014](decisions/0014-linux-first-and-windows-supported.md)):
Windows blocks an unsigned installer (Smart App Control has no per-app override), and signing costs money or needs the
project to be public first; Linux needs neither. This page is the checklist from "works on the developer's machine" to
"a stranger installs it and it works". The engineering detail of each area is in [linux-support.md](linux-support.md);
how a tester installs is in [install-linux.md](install-linux.md).

## What is already in place (14.23a to 14.23f)

| Area | State |
|---|---|
| Sandbox | Landlock for files, seccomp for the network, applied to each command; refuses instead of running unconfined; probed at start (`seshat-sandboxd probe`) |
| Keys | Secret Service (GNOME Keyring, KWallet) with a `secrets.json` (0600) fallback that says so |
| Notifications | `notify-rust` over D-Bus |
| Packages | `.deb`, `.rpm`, AppImage from `make studio-bundle`; the sidecar sits beside the program; built on Ubuntu 22.04 (glibc 2.35 baseline) |
| Process cleanup | nothing a host starts outlives it (about a second after a killed host) |
| Browser, PATH, GPU | Chromium, Chrome, Edge, Brave, Firefox found (`PATH`, `/snap/bin`, `SESHAT_BROWSER`); login-shell `PATH`; NVIDIA, AMD, Intel |
| Tried for real | a `.deb` built on 22.04 installed on a clean 22.04, AppImage with `libfuse2`; packages started on 24.04 (both WSL2 with WSLg) |

## Checked today, on Ubuntu 22.04 (WSL2), with the code of this session

See the journal row below for the numbers. The code added since the Linux work (Word, Excel and PDF reading, `write_xlsx`,
`write_docx`, `calculate`, `present_artifact`, the browser panel's pointer, the Cdp timeout) builds, passes Clippy
`-D warnings` and its tests on Linux.

## What is left before a public beta

Ordered by what blocks a stranger. "Needs the owner" means a machine, an account or a decision that is not mine.

1. **Rebuild the packages with the current code and install them again** (a clean 22.04 for the `.deb`, 24.04 for the
   AppImage). Today's features add libraries (zip, XML) but no system dependency, so this should be a repeat, not a
   discovery. About 20 minutes of build. *Mine; next.*
2. **A real desktop session, X11 and Wayland, on real hardware or a virtual machine with a screen.** Everything so far ran
   under WSLg. Open the window, type a chat, open the browser panel, the terminal, a dialog, a notification with the window
   unfocused. WebKitGTK is the weak point of Tauri on Linux (blank window on some NVIDIA or virtual drivers: the
   `WEBKIT_DISABLE_DMABUF_RENDERER=1` workaround is in the install notes). *Needs the owner: a Linux desktop or VM image.*
3. **Fedora** (the `.rpm`, the AppImage) **and a native 22.04 kernel** (5.15, Landlock ABI 1: the sandbox should work, its
   checks ran on WSL's 6.6). *Needs the owner: a Fedora VM; I can script the install check.*
4. **Where the packages are built.** The GitHub account's billing blocks every job, so the CI `bundle` job has never run.
   Until that changes, releases are built by hand with `make studio-bundle` on Ubuntu 22.04 (WSL2 here, 14 to 17 minutes).
   Decision for the owner: build by hand for the first releases (fine, with a script that also writes the checksums), or
   fix the billing. Windows runners cost ten times a Linux minute; a Linux-only release job is cheap.
5. **The release itself.** A tag on the public repository (public from one fresh commit, per the licensing plan), the three
   packages, a `SHA256SUMS` file, an optional detached GPG signature (a key of the owner's), release notes, the
   `NOTICE` and the third-party licences shipped with the package (Apache-2.0 asks for the notice; `cargo about` or
   `cargo deny` can list the dependencies' licences). *Mine to script; the key and the push are the owner's.*
6. **First run for a stranger.** Open Studio on a clean machine with no key and no local model: the onboarding, the
   provider key screen, "no browser found", "no keyring" lines must each say what to do. Test with a clean user account.
   *Mine to check on a clean 22.04 under WSLg; real desktop for the owner.*
7. **No update mechanism.** A beta is updated by downloading again. An apt repository or a Flatpak can come later; both
   need a signing key.

## What can wait

macOS (99 USD a year for notarization), Windows signing (SignPath Foundation is free for open source and needs the public
repository and an automated build, so it comes after the first public tag), Flatpak and Snap, auto-update, and the
Electron or Chromium-embedded shell: an experiment to run before Linux is called stable, since WebKitGTK is the shell's weak
point there (the page talks to the host over HTTP and to the shell through a 300-line interface, so the shell can be
changed without touching the host).

## Order

1 (repackage and reinstall) → 6 (first run on a clean 22.04) → the release script (5) → the owner's desktop and Fedora
checks (2, 3) in parallel with writing the release notes → a private beta to a few testers → the public tag.

## Journal

| Date | What |
|---|---|
| 2026-11-25 | Checklist written. Ubuntu 22.04 (WSL2): the workspace crates touched this session pass `cargo clippy --all-targets --all-features -D warnings` (4 min 42 s, 12 cores); tests: see the next row. |
| 2026-11-25 | Tests on Ubuntu 22.04 (WSL2) for seshat-tools, seshat-agent, seshat-web, seshat-host, seshat-serve and seshat-cli with all features: 726 passed, 1 failed. The failure is `real_servers_find_their_errors` (seshat-tools, `tests/lsp.rs`): WSL puts Windows' `PATH` into Linux, so `installed("rust-analyzer")` finds a Windows program (the Windows `.cargoin`) that a Linux process cannot start; an artefact of WSL, to be checked on a real Linux machine, not a fault of this session's code. `cargo test -p seshat-cli` also needs the GPUI development libraries on a fresh Ubuntu (`libxkbcommon-x11-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libxcb-xkb-dev`, `libx11-xcb-dev`, `libfontconfig-dev`): the CI's `check` job avoids them with `--no-window`, the Studio packages do not need them. |
| 2026-11-26 | Packages rebuilt on Ubuntu 22.04 with the current code (`make studio-bundle`: deb 22.3 MiB, rpm 22.3 MiB, AppImage 95.7 MiB; the first attempt failed because the Linux copy lacked the page's new dependency `@xyflow/react`, fixed by `npm ci`). Installed on the 22.04 cleaned of the earlier test (`apt purge` and `autoremove --purge` took WebKitGTK out again, `apt install` pulled it back through the package's `Depends`): no library missing, the sandbox probe answers `degraded` (the `project` profile, as designed), the program starts and creates its data in about 8 s with the sidecar and the WebKit processes, and the sidecar ends within seconds of a killed host. **Found: on Ubuntu 24.04 the AppImage showed no window and started no sandbox, ever.** The process lived, its data folder existed, and it sat in a D-Bus thread: the session bus was reachable and GNOME Keyring was installed, so the Secret Service probe (`seshat-probe` written and read back) waited for an unlock or a creation prompt that had no screen to appear on, and the window is only opened after the host is built. Without a reachable bus (`DBUS_SESSION_BUS_ADDRESS` pointed nowhere) the same AppImage started in 4 s. A real desktop with a locked or never-created keyring, or one that dismisses the prompt, would have shown the same blank start. Fix (`src-tauri/src/backend.rs`): opening and probing the credential store runs in its own thread and is waited for at most 10 s (`KEYRING_WAIT`); late means the keys stay in `secrets.json` for that run, with a line on stderr that says so. The same code serves Windows' Credential Manager. Tests: a unit test of the bounded wait; the Windows shell passes Clippy `-D warnings` and 19 tests. Rebuilt and rerun: the 24.04 AppImage now opens (28 s in all, the keyring line on stderr) with the sidecar and WebKit, the clean 22.04 `.deb` opens in 8 s. Not done: the keyring's unlock prompt still blocks the window for up to 10 s on a first start, and a person who answers after that finds their keys in the file for that run (a later improvement: open the window first and move the keys when the keyring answers); the AppImage's 28 s start is mostly that wait and WSLg. |

## The PDF renderer (pdfium)

`render_document_page` draws a PDF page as an image with pdfium, the PDF library of Chromium (BSD-3-Clause and Apache-2.0).
The library is **not** in the repository and not linked into the program: it is loaded at run time, so a package that
does not ship it only loses this tool (the tool then says so, and `read_file` still gives the text of the PDF).

- Where the program looks, in order: the folder named by `SESHAT_PDFIUM_DIR`, a `pdfium/` folder beside the program, the
  program's own folder, then the system's libraries.
- How it ships: `make pdfium` (script `scripts/fetch-pdfium.sh`) fetches the prebuilt library of `bblanchon/pdfium-binaries` at the
  pinned release `chromium/8179` for the build machine's platform into `apps/seshat-studio-tauri/src-tauri/pdfium/` (not committed),
  with its `LICENSE` and `licenses/`; `make studio-bundle` runs it first, and `tauri.bundle.conf.json` ships the folder as the
  resource `pdfium/`. The shell tells the host where the installer put it (`add_pdfium_folder`, from Tauri's resource folder),
  and a development window finds the same folder. About 4 MB compressed, 8 MB unpacked, per platform.
- Version checked: pdfium 160.0.8179 with `pdfium-render` 0.9.6; the Windows NSIS installer was built with it (19.4 MiB, 15 MB before). The Linux x64 library was fetched, packaged, loaded on a clean 22.04 and drew a page in the tests (18.14); macOS has not been tried.
- To run its tests: `SESHAT_TEST_PDFIUM=<folder holding the library> cargo test -p seshat-tools --features render --test render`.
| 2026-11-26 | Packages rebuilt on Ubuntu 22.04 with pdfium (`make studio-bundle`, which now fetches `libpdfium.so` first): deb 26.4 MiB, rpm 26.4 MiB, AppImage 99.4 MiB (22.3, 22.3 and 95.7 before). The deb puts the library in `/usr/lib/Seshat Studio/pdfium/` with its licences, where Tauri's resource folder is. On the clean 22.04: `ldd` finds nothing missing, the library needs at most glibc 2.16 and loads, and the program starts (data folder, sidecar and WebKit in 44 s as root; no keyring bus there, so its line on stderr). The render tests (3) pass on 22.04 with `libpdfium.so`, a real page drawn. Not done: a window on a real desktop calling the tool from the installed app, the rpm and AppImage installed, Fedora. |
