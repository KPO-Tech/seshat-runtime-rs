# 0014 — Linux is the first public target; Windows stays supported

- **Status:** proposed (2026-11-24), from the owner's direction. 14.23a implements the platform gate of decision 5; the
  rest becomes accepted when the owner confirms the plan in
  [14.23](../roadmap/phase-14-host.md#-1423-linux-support-for-seshat-studio-audited-2026-11-24-1423a-done).
- **Applies to:** `apps/seshat-studio` (the Tauri shell and its bundle), `sidecars/seshat-sandboxd`, the CI workflow, and
  the release documentation. It changes no existing public API; 14.23a adds one predicate, `sandbox_supported()`.
- **Follows:** [ADR 0008](0008-host-and-rich-apps-on-tauri.md) (Tauri and the per-OS webview), [ADR 0010](0010-sandbox-sidecar-here-and-on.md)
  (the sandbox sidecar, on by default), 14.9f5 (no embedded webview).
- **Detailed audit and plan:** [docs/linux-support.md](../linux-support.md). The Linux sandbox choice is
  [ADR 0015](0015-linux-sandbox-landlock-and-seccomp.md).

## Context

Seshat Studio is developed on Windows, where its native features were built: the Credential Manager keychain
(14.9f3), WinRT notifications (14.9f2), AppContainer/project sandbox profiles (ADR 0010) and the NSIS/MSI installers.
The owner now wants the app known on **Linux first**, because it needs no paid developer programme or notarization, and
because the browser panel already drives Chromium/Chrome/Firefox there. Windows must not
be abandoned: anyone who can install it there should be able to use it. macOS is considered later, if the app earns it.

There was also a licensing confusion to settle. Distributing a Tauri app on Windows needs **no paid licence**: Tauri is
MIT/Apache-2.0, the WebView2 Runtime is a free redistributable, and Windows does not charge per app. What costs money is
optional code signing (for SmartScreen trust), not the right to distribute. macOS is different: a clean distribution
outside the App Store uses the Apple Developer Program (99 USD/year) for Developer ID signing and notarization. Linux is
free.

Before 14.23a, the audit found one blocking fault, detailed in [docs/linux-support.md](../linux-support.md): on Linux,
`seshat-sandboxd` reported `level = none` while Studio enabled the sandbox by default when the sidecar was shipped, so
every turn was refused; without the sidecar the app runs unconfined. Neither is acceptable as the first public Linux
release.

## Decision

1. **Linux is the first public distribution target.** The first artifacts are a `.deb` and an AppImage built on Ubuntu
   22.04/Debian 12 for the WebKitGTK 4.1/glibc baseline; rpm, Flatpak and Snap come later.
2. **Windows remains supported and shipped.** The Windows-only implementations stay, the Windows CI stays, and the
   Windows bundle (NSIS/MSI) is kept working. Linux work adds modules and CI jobs beside them; it does not remove
   Windows features. No paid licence is required to distribute on Windows; code signing remains optional.
3. **macOS comes after Linux.** It needs a Mac to build and test and the 99 USD/year Apple Developer Program for a clean
   Gatekeeper launch. It is not part of 14.23.
4. **The browser panel stays the cross-platform screencast.** 14.9f5's decision stands: no native WebView2 pane. The
   WebView2 pane would be Windows-only, would need Tauri's `unstable` multi-webview, a second WebView2 environment and a
   proxy for the egress policy, and would not help Linux. The installed-browser mode (a real Chrome/Chromium/Firefox
   window on a lasting profile) remains the native-feeling option on every OS.
5. **Linux must not ship a silently absent or silently failing sandbox.** Until a Linux backend exists (14.23c), a
   Linux build keeps the sandbox **off** by default with an explicit Settings message and does not start the sidecar.
   A sandbox that is asked for and cannot run still refuses the turn; it never falls back to the host. The platform gate
   is 14.23a.
6. **A public stable Linux release waits for 14.23c.** A beta for internal testers may run with the sandbox off and a
   visible warning; the stable release needs a real Linux confinement backend (Landlock + seccomp, or the microVM
   boundary ADR-0003 anticipated, chosen in its own ADR).
7. **The release gates are the ones in 14.23:** build and CI (a), keychain and notifications (b), sandbox (c), packages
   (d), process lifecycle (e), platform polish (f). A green workspace check is not a release check.

## Consequences

- The host gains `sandbox_supported()`; `sandbox_prepare`, `start_sandbox` and the settings route use it so Linux without
  a backend does not enable or start the sandbox. Windows keeps its current behavior.
- `docs/linux-support.md` is the working audit; `docs/roadmap/phase-14-host.md` gains 14.23 with its sub-steps and exit
  criteria.
- CI gains Linux and Windows `src-tauri` builds and `seshat-sandboxd` tests; the page job alone no longer represents the
  app.
- Packaging grows `bundle.active`, Linux targets, metadata and `externalBin` for the sidecar; Windows gains a tested
  NSIS/MSI path.
- Keychain and notifications get Linux implementations behind the existing seams (`Secrets`, the `notify_show`
  command); the Windows implementations do not change.
- No stable-date promise is made before the 14.23c ADR and estimate.

## Not decided here

- Landlock + seccomp versus the microVM backend (its own ADR in 14.23c).
- Secret Service only versus a `secrets.json` fallback (recommendation: fallback with a warning).
- rpm/Flatpak/Snap, Linux code signing, auto-update, and a macOS timeline.
- Any change to the Windows sandbox profiles, Credential Manager store or WinRT notifications.
