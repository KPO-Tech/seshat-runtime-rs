# 0021 — One browser for the agent: the two stacks, and the choice to make

- **Status:** **both browsers stay, one at a time, by a setting** (owner, 2026-12-02; roadmap 14.10f). Option 3 was built
  (14.10d): Seshat's own browser now runs on the app's tabs; Playwright is not removed (14.10d5 dropped).
- **Applies to:** `crates/seshat-host` (`playwright.rs`, 835 lines; `mcp.rs`; `turn.rs`; `browser_code.rs`),
  `apps/seshat-studio/electron` (`browser.mjs`, 383 lines; `cdp-relay.mjs`, 280 lines), `crates/seshat-web` (the 22
  `browser_*` tools).
- **Would change** nothing as written. It records what each stack is, what already keeps the model from seeing both at
  once, and the three ways to end with one — with what each would take and cost.

## Context

Two stacks drive a browser for the agent (audit §4, P2 item 11):

1. **Playwright MCP** (`mcp__playwright__browser_*`). The host installs, in `<data>/engines/playwright/`, what is missing
   of a Node.js (the person's own, else the current LTS checked against its SHA-256), `@playwright/mcp` at a pinned
   version, and a browser; then registers it as the MCP server `playwright`. The server drives **Studio's own tabs** —
   the `WebContentsView` the person sees in the window — through `cdp-relay.mjs`, a DevTools endpoint of Studio's own
   behind a secret made at each start, which knows those tabs and nothing else of the app (23.8f to 23.8i). The person
   watches the agent work, steps in, plays a video in another tab.
2. **The engine** (`browser_*`, 22 tools). `seshat-web` starts its own Chrome, Edge, Brave or Firefox — headless, on a
   temporary profile or a lasting one — and every request of a page is answered through the host's `EgressClient`, so
   the egress policy holds: no name resolves, no address the model chose if it is local, no WebSocket, no proxy.

**The model never sees both at once.** `turn.rs` offers `browser_*` only while no Playwright server runs (not installed,
switched off, or its server did not start), "two sets of tools for the same job make a model pick either". The cost of the
duplication is therefore not in the prompt but in the code and in the guarantees:

- two tab models (the app's lasting session and its visible tabs; the engine's pages, private by default), two capture
  paths, two sets of waits and of download accounting;
- two security surfaces. The relay refuses a tab's calls to any domain it does not name, `Target.*` beyond the tab
  itself, any address but a web one, and `DOM.setFileInputFiles` or a drag carrying a file; the engine refuses by policy,
  over the egress client. So the same act — handing a page a file of the machine — is allowed by the engine's own tools
  and refused by the relay: a difference a person watching a turn has no way to predict;
- an external dependency (Node + an npm package + a browser download) that the plan's words excluded;
- `browser_run_code_unsafe` exists only on the Playwright side: code run outside the sandbox, as the person, behind a card
  at each call (23.8g).

The plan says "Electron natif, pas de Playwright"; the audit says the Rust host is the stack the plan describes. Both have
been worked on since (23.8f–23.8n are the Playwright path; 14.10a1–a6 are the engine's). Nothing here is measured: no
benchmark, no token or latency comparison exists (§8 of the audit).

## The choice

1. **The engine only** (the plan's words taken literally). The Playwright server, its install and `browser_run_code_unsafe`
   go; Node and the npm package leave the product; one tab model, one policy. The person keeps a browser in the window but
   the agent no longer works in it — it works in its own, hidden one, and the panel shows it as today.
2. **Studio's tabs only.** The 22 `browser_*` tools go; the agent works where the person is, one browser, one sign-in, no
   Node. What the engine guarantees would have to be rebuilt on the relay's side first: a real tab's own network does not
   go through `EgressClient`, so the egress policy would hold only for what the agent asks for explicitly, not for what a
   page loads by itself.
3. **One surface over both bodies** — the merger proper: the engine keeps its tools, its policy and its snapshot, and gains
   a body that is the app's browser (the relay as the CDP link of those tabs); Playwright and Node go. This is the only
   option that ends with one tab model *and* one set of guarantees. What it needs, to be verified before promising it: the
   relay lets a tab's `Fetch` domain through (it is in its list) but its refusals were written for Playwright's calls, and
   the engine's snapshot, upload and download paths would have to be exercised over the app's tabs.

## Not decided

Which body the agent should work in — its own, policed and invisible, or the person's, watchable and shared — and
therefore which implementation is deleted. The decision is the owner's; this record exists so that it is taken once, in
writing, rather than by whichever stack happens to be maintained last.

Until then: both stacks stay, `turn.rs` keeps offering one at a time, and `SESHAT_BROWSER_FLAGS` (14.10a6) belongs to the
engine only.

## Spike of option 3 (2026-12-01)

Asked by the owner before anything is deleted. The engine's own commands (the list `seshat-web` sends to its browser) were
replayed against the **real relay** (`cdp-relay.mjs`) over **real Electron 45 tabs** (Chromium 156), in a scratch profile that
touches nothing of the app. The script is kept in `tmp/browser-research/spike-electron-relay/` (it needs `--no-sandbox` in
the runner's isolation, and it must not `await` readiness at the top level of an ESM main).

**Passes through the relay as it is:** `Runtime.evaluate` (the snapshot script), `DOM.getDocument` with `pierce`,
`Accessibility.getFullAXTree`, `Input.dispatchMouseEvent` (the click really reached the page), `Input.insertText` and
`dispatchKeyEvent`, `Page.captureScreenshot`, screencast start and stop, `Page.navigate` to a web address, and — the point
that decides the most — **`Fetch.enable` with a paused request per call, answered by `Fetch.fulfillRequest`**: the engine's way
of putting every request through `EgressClient` works on an app tab.

**Refused or ignored by the relay today (each a piece of work, none a wall):**

| What the engine does | At the relay | What option 3 needs |
|---|---|---|
| `Target.createBrowserContext` / `disposeBrowserContext` (one private context per conversation) | refused | map a context to an Electron session partition; the relay opens tabs in it |
| `Target.attachToTarget` (the engine asks for its session) | refused; sessions come **by event** after `setAutoAttach` | the engine takes a session from `Target.attachedToTarget` when attached to an app |
| `DOM.setFileInputFiles` (upload) | refused (written for Playwright) | allowed for the engine's profile only: its gate asks and confines the path (14.10a7, 14.10a8) |
| `Browser.setDownloadBehavior` (a folder per conversation) | accepted and ignored | the downloads of the app's session routed to the conversation's folder (`will-download`) |
| `Emulation.setDeviceMetricsOverride`, `setUserAgentOverride` | pass, and **change the person's tab** | not sent when attached to an app tab |

**Found by the spike, not in the plan:** `Fetch.enable` on a tab the person also browses makes *all of its requests* go
through the engine (it fetches each body itself, cookies and redirects by hand). That is right for a tab the agent alone
drives and wrong for a shared one (speed, fidelity, WebSockets, large downloads). The same guarantee should then be held in
Electron's session (`webRequest` or resolver rules) rather than per tab, and the engine's interception kept for hidden tabs.

**Not tried:** dialogs, downloads, cookies shared between the person's tabs and the agent's, `WebContentsView` (the spike
used hidden windows), a second client while the person has DevTools open, Linux and macOS.

**Verdict.** Feasible at the protocol level: most of what the engine sends works unchanged on an app tab, and what does not is
a list of five known changes (a Rust attach transport and by-event sessions, a second relay profile, partitions for contexts,
download routing, and a decision on where egress is enforced). It is **not small**: the relay's policy, the engine's
`page.rs` open path (2 300 lines) and the host's wiring all change, and the browser suite needs Electron in CI. The ADR stays
*proposed*: this is the evidence to choose with, and nothing was removed.
