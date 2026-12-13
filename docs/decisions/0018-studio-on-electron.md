# 0018 — Seshat Studio on Electron; the Tauri app removed

- **Status:** accepted (2026-11-28, by the owner, after the prototype and the measures of roadmap 18.29 and 18.30). To be confirmed by
  use: the owner runs it himself next and says what needs adjusting.
- **Applies to:** `apps/seshat-studio` (now the Electron app), `apps/seshat-studio-tauri` (removed 2026-11-27),
  `mk/studio.mk`, `.github/workflows/ci.yml`, `crates/seshat-host` (`chrome.rs`, `playwright.rs`).
- **Changes** 0008 in one point: the rich desktop app is on Electron, not Tauri. 0008's other choices stand (one Rust host that does
  locally what the Go backend did, the page shared with SeshatOS, the host as a library with no user interface).

## Context

The owner's need grew from a chat window to a work environment: an agent that browses, a code editor, a workflow canvas, documents, the
agent's browser **inside the window** as it was in the Electron version, with video playing beside the agent's work, signing in once, and the
person able to step in. The Tauri window cannot hold a real Chromium: it uses the system's web view (WebView2, WebKit), which is not
Chrome and, outside Windows, cannot be driven from outside by DevTools. What we had in its place was a stream of pictures of a headless
Chrome (60 pictures a second, measured, but still pictures), and then (18.28) a real Chrome window beside the app.

A prototype (18.29) and a measure (18.30, 2 runs, debug builds) showed:

- the page needs one changed file to run in Electron: its `Native` contract (`native/types.ts`) already has the shape of an Electron shell;
- the agent's Playwright server can drive `WebContentsView` tabs inside the window through the app's DevTools port, provided a relay hides
  the Studio window from it (without it, Playwright navigated the Studio window itself) and new tabs open on an address (Playwright does
  not list `about:blank`);
- memory does not decide: Tauri alone uses about 100 to 190 MB less private memory than Electron at rest, but with three pages open the
  two are within noise (Electron 468 and 484 MB, Tauri with a Chrome of its own 509 and 509), Electron with 10 processes against 17;
- frames per second are the same (128 to 144 on a 144 Hz screen); a first screen is probably slower in Electron (not measured in a release);
- Electron's unpacked runtime is 358 MB against a 19.4 MiB Tauri installer.

## Decision

1. **`apps/seshat-studio` is the Electron app.** The page is the same code. The shell is `electron/` (plain ESM): the window, the calls the
   page makes of the machine, the Rust host as a sidecar (`seshat-rs serve`, loopback, token, own data folder), the browser inside the window
   (`browser.mjs`) and a DevTools relay (`cdp-relay.mjs`) in front of the app's own port.
2. **The former Tauri app was removed** on 2026-11-27 (the owner's decision, after running the Electron app): its folder, its make targets
   and the CI jobs that built it (`studio-shell`, `bundle`) are gone, and so are its Linux installers (deb, rpm, AppImage); new installers
   come with `electron-builder`. It stays in the history of the earlier versions only.
3. **The host stays a library and a program.** Nothing in `crates/` depends on the shell; the Electron shell starts the host program as
   the web mode of the page already did. A host started by a shell that holds the browser is told its DevTools address
   (`SESHAT_BROWSER_CDP`) and starts no Chrome of its own.
4. **Playwright is the agent's browser; the built-in browser stays as the fallback** (18.25): in Electron the browser view is what
   Playwright drives; the host's own headless browser remains for `web_fetch` and the HTML preview, and its tools are offered only when
   the Playwright server is not running.

## Consequences

- **Gained:** a Chromium inside the window on every platform, drawn by Chromium (smooth, video), tabs the person and the agent share,
  DevTools-based automation that works the same on Windows, Linux and macOS.
- **Paid:** disk (an installer in the order of 100 MB), a port of the Tauri shell's features (see below), two engines to keep (Electron's
  Chromium for the window, the person's Chrome for the host's headless uses), and Node in the toolchain of the app.
- **The Tauri shell's duties were ported** (roadmap 18.34): the terminal, snap layouts, notifications and window sizes in the shell; the
  credential store, the sandbox sidecar, the skill and connector lists and the MCP start in the host program, so they do not depend on the
  window. Not ported: updates and notification clicks (the Tauri app had neither), installer signing.
- **Security:** the page runs with context isolation and the sandbox on and a bridge of two functions; the browser views have no Node.
  Amended 2026-11-29 (roadmap 23.8f): the app's DevTools port, which any local program could use, the agent's commands included, is
  gone; the relay answers on Electron's own debugger of the browser view's tabs, behind a secret of each start.
  Amended 2026-11-29 (roadmap 23.8h): a host with no app's browser starts no Chrome either; the Playwright server
  starts one itself, over a pipe, and the host's own browser listens on no port.
  The browser tools no longer carry the egress policy that refuses private addresses (it belongs to the host's own browser): to be
  restored for the Playwright server before the built-in browser is removed.
- **Reversible:** no longer by renaming: the Tauri shell was deleted. The page and the host are shared, so a new shell could be written.

## Alternatives considered

- **Tauri with the system web views** (kept for the Tauri app): lighter and already built, no Chromium in the window.
- **Tauri with CEF**: two engines (the web view for the page and CEF for the browser) or CEF for everything; not tried.
- **Tauri with a Chrome window beside the app** (18.28, built and working): a real browser, not embedded; the owner prefers the browser
  inside the window.
