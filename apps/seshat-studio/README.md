# Seshat Studio

The chat and code app of Seshat: the SeshatOS React page in an **Electron** window, over the Rust host. The host (`seshat-rs serve`) runs
beside the window as a program, on a free loopback port behind a token, with the app's own data folder. (It replaced a Tauri generation, removed on 2026-11-27: ADR 0018.)

Why Electron (roadmap 18.29, ADR 0018): the agent's browser is a real Chromium **inside the window** (a `WebContentsView` per tab, drawn by
Chromium, not pictures), driven by the agent's Playwright server through the app's relay. The Tauri window cannot hold one.

**Status: in progress.** No packaged release yet: build it from this repository (see [Run](#run)).

## What you can do in it

- Talk with an agent, and let it work on the files of a project folder, with your approval for what changes them.
- Use a hosted model with your own key, or a local one.
- Watch the agent browse in a real browser inside the window.
- Extend it with skills, plugins and MCP servers.
- Set up teams of agents, workflows and automations (still moving).

## What it is

- `electron/main.mjs`: the window (frameless), the calls the page makes of the machine, the host, the browser view.
- `electron/host.mjs`: starts and stops `seshat-rs serve`. The program is `SESHAT_HOST_BIN`, else the build of the repository
  (`CARGO_TARGET_DIR` or `target/`).
- `electron/browser.mjs`: the browser inside the window (tabs, bounds, state) on the app's default session.
- `electron/cdp-relay.mjs`: the agent's way into the browser view, a DevTools endpoint on Electron's debugger of its tabs alone, behind
  a secret of each start. Studio opens no DevTools port, which any program of the machine could use.
- `npm run test:shell`: the tests of the shell's own modules.
- `electron/files.mjs`: the project's files, counted and searched with the rules of `.gitignore`.
- `electron/preload.cjs`: the only bridge to the page (context isolation, sandbox on).
- `src/renderer/native/electron.ts`: the page's side of each call. `types.ts` is the list of what a shell may give; a member that is not
  there is a feature the page does not show.

## Run

From the repository root:

```sh
make studio-install   # npm ci here (Electron's program comes with it)
make studio-dev       # builds the host, starts Vite on :5188 and Electron on it (STUDIO_FRESH=1: a brand new install)
make dev-web          # the host over HTTP and the page in a browser, no window
```

Or by hand: `cargo build -p seshat-cli`, then `npm install && npm run dev` here. `npm run start` runs the built page.
`SESHAT_STUDIO_DATA` points the window at another data folder (default: the app's `userData`).

## What the shell does, and what is not here yet

Everything the Tauri shell did is here (roadmap 18.34): the terminal (`electron/terminal.mjs`, node-pty), the keys in the system's credential
store and the sandbox sidecar (both done by the host program, `seshat-rs serve`, so any window gets them), the skill repositories and
connectors the Plugins and Skills pages offer, the MCP servers started at the start, the desktop `PATH` fix, Windows snap layouts (the
system's own window buttons over the page's title bar), the
notifications, the window's sizes, a content security policy on the built page, and an installer (`make studio-bundle`, electron-builder) with
the host program, the sidecar and pdfium inside. The host stops when the window goes, however it goes.

Not here: updates (the Tauri app had none either), a click on a notification, signing of the installers, the private-network part of the
browser's egress policy (see ADR 0018), and the installer builds on Linux and macOS, which no machine here has run.
