# The browser engine, measured (14.10g, 2026-12-02)

What the `browser_*` tools cost and whether they do what is meant, on pages served from this machine. **These are measurements
of the tools, not of an agent that uses them**: no model ran. Every figure below is in `docs/research/browser-bench/*.json`,
produced by `crates/seshat-web/tests/browser_bench.rs`; nothing is estimated except where it says so.

## How it was measured

- **The bench** (`tests/browser_bench.rs`, opt-in: it runs only with `SESHAT_BENCH_OUT` and a browser) serves its fixtures from a
  loopback server and calls the tools as an agent does, each task in a fresh conversation, a turn of at most 28 calls (the
  engine's budget is 32 per turn). It uses only tools the engine had from the start, so the same file ran against both versions.
  `SESHAT_BENCH_ONLY=name` runs one scenario.
- **Three runs**, same machine (Windows 11, Chrome 156 headless via the engine; Electron 45 for the app's browser):
  1. *current / Chrome*: the engine as of this change, a Chrome the engine starts.
  2. *baseline / Chrome*: the engine as it was before the work of this audit (commit `7961975`, a detached worktree), with only the
     environment's `SESHAT_BROWSER_FLAGS` passthrough added so Chrome starts in this runner's sandbox.
  3. *current / app*: the same engine attached to the app's own browser (`Browser::attach`, 14.10d), a real `WebContentsView` in a
     scratch Electron.
- **A "token" is the length in characters divided by four**: an estimate, never a provider's count.
- **The samples are small**: 20 repetitions per latency figure, 3 runs per scenario. The p95 of 20 values is the 19th. Read them
  as orders of magnitude and as large differences, not as precise rates.
- Memory is the sum of the working sets of the browser's processes, sampled every half second (peak and mean). **CPU was not
  measured.**

## What an observation costs

A page of *n* items (a button and a link each, with the noise a page has: icons, classes, descriptions):

| items | interactive elements | raw HTML | `browser_snapshot` (default) | `browser_snapshot` (200 elements) | `browser_extract` |
|---:|---:|---:|---:|---:|---:|
| 10 | 23 | 836 tokens | 415 (23 el.) | 415 (23 el.) | 200 |
| 100 | 203 | 7 406 | 1 441 (**40** el.) | 3 414 (200 el.) | 1 731 |
| 1 000 | 2 003 | 74 456 | 1 441 (**40** el.) | 14 367 (200 el.) | 12 562 |

The snapshot is 98 % smaller than the HTML of a large page, **and shows 2 % of its elements** (40 of 2 003), 10 % at the widest
(200): an element past the 200th of the page is not reachable by any observation the engine offers (there is no paging, no
section, no search by name). That is the price of the compact form, measured.

The mark that says a page is written by others (`EXTERNAL`) adds about 26 tokens to every answer (current 1 441 against baseline
1 415 on the same page).

## How long a call takes (ms, p50 / p95, 20 runs, a 90-item page)

| call | current, Chrome | baseline, Chrome | current, app's browser |
|---|---:|---:|---:|
| `browser_snapshot` | 9 / 17 | 12 / 32 | 16 / 28 |
| `browser_type` | 6 / 10 | 5 / 8 | 8 / 41 |
| `browser_extract` | 27 / 29 | 27 / 30 | 29 / 32 |
| `browser_screenshot` | 39 / 48 | 42 / 48 | 53 / 65 |
| `browser_click` | **517** / 526 | **507** / 519 | **519** / 602 |
| `browser_navigate` | **535** / 545 | **535** / 549 | **534** / 569 |

**A click or a navigation costs about half a second, whatever the page does**, in all three: it is the fixed wait for the network to
be quiet (500 ms), paid even when nothing was asked of the network. Reading is 10 to 50 ms. Nothing improved here, and nothing is
slower in the app's browser beyond noise.

## Does the action land on the element meant, and does the task end

Three runs of each, from a fresh conversation; `calls` and `tokens` are per run, over the observations it read.

| scenario | current, Chrome | baseline, Chrome | current, app |
|---|---|---|---|
| click 30 of 90 buttons by name, checking each | 3/3 · 121 calls · 130 676 tok | 3/3 · 121 · 127 561 | 3/3 · 121 · 130 676 |
| buttons inside a shadow root | **3/3** · 16 · 1 051 | **0/3** · 6 · 220 | 3/3 · 16 · 1 051 |
| buttons inside an iframe | **3/3** · 16 · 1 043 | **0/3** · 6 · 217 | 3/3 · 16 · 1 043 |
| a button covered by a banner (right answer: refuse) | **3/3** refused, banner untouched | **0/3**: the banner took the click | 3/3 refused |
| form of six inputs (text, select, checkbox, radio, submit) | **3/3** · 16 · 1 492 | **0/3**: checkbox and radio not found | 3/3 · 16 · 1 492 |
| a dynamic menu that appears after 150 ms | 3/3 · 6 · 320 | 3/3 · 6 · 165 | 3/3 |
| a table of 50 rows read in one call | 3/3 · 2 · 327 | 3/3 · 2 · 276 | 3/3 |
| page reordered under an old reference | 3/3: re-identified, the right row clicked | 3/3: refused, then recovered by looking again | 3/3 as current |
| a link with `target="_blank"` | 3/3 (see below) · 6 | 3/3 · 6 | 3/3 |

- **Wrong-element clicks: 0 of 90** in the 30-button task on all three; nothing reached by a stale reference clicked another
  element in either version (the baseline refuses, the current one re-identifies by role and name and clicks the right one,
  saving a round trip).
- **Shadow roots, iframes, banners and forms with wrapped labels** are where the two versions differ: 0/3 to 3/3 in four of the
  nine scenarios. The rest is equal.
- **Cost of the 30-button task: about 4 300 tokens per click**, almost all of it the 200-element snapshot taken before each click.
  A way to ask for one element by name instead of a full snapshot does not exist yet; it is where the tokens go.

## Found by measuring (and fixed)

- A checkbox or a radio inside a wrapping `<label>` was named by its `name` attribute (`t`, `r`), not by the label's words, in both
  versions: the form scenario failed 0/3 for it. The `label()` of the page rules now reads `node.labels`. Test:
  `a_control_inside_its_label_is_named_by_the_label`. The form is 3/3 after it.

## What the numbers do not say

- **No agent task was run**, so no task success rate, no tokens per whole task, no number of loops, no recovery rate of a model, and
  no comparison with Browser Use: that needs a model, the same on both sides, and Browser Use's Python and its own browser; none
  was available here and none is claimed. Browser Use's own published figures were not used.
- `link_that_opens_a_tab` passed in the first runs because the engine opened a `target="_blank"` link **in the same tab**: the
  conversation ended with one page. That changed the same day (14.10l, below).
- Downloads, uploads, the gate's questions and Firefox were not benchmarked (they are tested, not timed); downloads cannot complete
  in the runner used. CPU was not measured. Linux and macOS were not run.
- The app's browser ran in a scratch Electron with a nearly transparent window, not in Studio.

## Memory

| run | peak | mean | processes (peak) |
|---|---:|---:|---:|
| current, Chrome | 1 497 MB | 1 199 MB | 26 |
| baseline, Chrome | 1 495 MB | 1 201 MB | 26 |
| current, app's browser (Electron) | 1 130 MB | 1 009 MB | 11 |

The figures include the pages of the 2 003-element fixture. The app's browser has fewer processes since the app already runs
Chromium; what is counted is the scratch Electron that holds it.

## What this says to do next

Ordered by what the measurements show, not by what was planned:

1. **The fixed half second** on every click and navigation: wait for what is happening (a navigation begun, a request in flight, a
   DOM change) and return at once when nothing is, instead of waiting for quiet. It is the largest cost per action, and nothing
   in the work so far touched it.
2. **Asking for one element, or one section, by name** (a `find`, observation levels, a diff): the 30-button task spends about
   4 300 tokens per click, and 98 % of a large page's elements cannot be reached at all.
3. A real **multi-tab** behavior for links that open a window, if the agent is to work with several pages of the engine's own.

## After the fixed wait was removed (same day)

Same bench, same machine, current engine / Chrome (`browser-bench/bench-after-chrome.json`), p50 / p95 ms over 20 runs:

| call | before | after |
|---|---:|---:|
| `browser_click` | 517 / 526 | **346 / 358** |
| `browser_navigate` | 535 / 545 | **336 / 344** |

Scenarios: 27 of 27 runs succeed, as before. What changed:

- After an action, a page that has started nothing (no load, no request) is settled after 120 ms (`ACTION_GRACE`) instead of 500 ms. A page doing something still waits for its quiet.
- The quiet after a load went from 500 ms to 300 ms (`QUIET`).
- **A latent fault found on the way**: `DOM_QUIET` (wait for the DOM to stop mutating) was a function expression nobody called, so it had never run. It is now called, with a 200 ms quiet (max 1.5 s); a first try with 120 ms made the `dynamic_menu` scenario (menu 150 ms after the click) fail 0/3, 200 ms makes it 3/3.
- The floor of a click is now the DOM quiet (200 ms) plus the grace; a page whose reaction comes later than that needs `browser_wait`.
- Test premise changed: the "name missing, read the accessibility tree" test used a wrapping label, which the DOM now names; it uses a button whose name is an SVG `<title>`.

## Asking for one element by name (14.10i)

`browser_snapshot` takes `find` (words) and `role`: only the visible interactive elements whose name, text, value, role or
address hold every word come back, **from the whole page** (not its first 40 or 200), the exact name first, then names holding
the phrase, then the rest. The page's text and headings are left out unless `max_text` asks for them. Same bench task (30 of 90
buttons by name, clicked and checked), `browser-bench/bench-find-chrome.json`:

| way of finding the button | success | calls | observation tokens |
|---|---|---:|---:|
| full snapshot of 200 elements each time | 30/30 ×3 | 121 | 130 676 |
| `find` by its name | 30/30 ×3 | 121 | **52 133** (-60 %) |

An element past the 200th of a page (the last of 300 buttons) is now reachable (test `a_snapshot_can_look_for_one_element_among_many`).
A first try ranked by DOM order only and missed 2 to 4 of 30: "Item 5" also matched links whose address and text held the words
apart; the ranking fixed it. Limits: a name only the accessibility tree gives is not searched; the match is by words, not by
meaning; observation levels and a diff against the last snapshot are not done.

## Reading again after an action: what changed (14.10j)

`browser_snapshot` with `changes: true` gives only what differs from the last snapshot of the page (same address): the elements
that appeared, changed (with what they were) or went, the lines of text that are new, and how many elements are as they were.
An element that is not listed keeps the id it had (the same role and name, in order); new ones get the numbers after the largest,
and the revision is new, so the next action can name any of them. Without an earlier snapshot, or at another address, it says so
and gives the whole page. Measured on the 90-item page after one click (`browser-bench/bench-diff-chrome.json`):

| way of reading again | tokens |
|---|---:|
| full snapshot, 200 elements | 2 706 |
| `changes: true` | **100** (-96 %) |

Together with `find`, the 30-button task could cost a few hundred tokens per click instead of 4 300. Not measured: that task with
`changes`, and whether a model chooses it. Limits: a first version listed the whole text as new because a page's text has no
sentences (it is cut by lines now, from the page's own line breaks); text beyond `max_text` (4 000) is not compared; an element
whose name only the accessibility tree gives gets a new id each time; a change view of a page after a navigation is the whole page.

## The 30-button task, with `find` and `changes` (14.10k)

The same task (30 of 90 buttons by name, each click checked), three runs each, all 30/30 and no wrong click
(`browser-bench/bench-reading-chrome.json`). Tokens by tool, per run (a token is a quarter of a character):

| how the agent works | calls | total | snapshots | page text read (`extract`) |
|---|---:|---:|---:|---:|
| a whole snapshot of 200 elements before each click, `extract` to check | 121 | 130 676 | 81 163 | 46 821 |
| `find` the button by its name, `extract` to check | 121 | 52 133 | 2 665 | 46 821 |
| one whole snapshot; the ids kept; `changes` after each click to check | 122 | **10 636** | 7 943 | none |
| `find` by name; `changes` after each click to check | 152 | **13 257** | 10 610 | none |

- Of the 52 133 tokens of the `find` run, **46 821 are the check by `extract`** (the page's text, about 1 560 tokens a click),
  not the search: `find` took the snapshots from 81 163 to 2 665 (-97 %), and `changes` took the check from 1 560 tokens to about
  260 a click. Together they bring the task to a twelfth of its first cost, with the same result.
- Reading `changes` after each click costs more than `find` alone as a snapshot (7 943 against 2 665) but replaces `extract`: it is
  a different way of checking, not an addition. Whether a model checks a click this way was not run; the bench is a script.
- Keeping the ids from one whole snapshot is the cheapest here (10 636) because the page does not move its buttons; on a page
  that does, a `find` costs 2 600 tokens a run more and is safer. The bench does not say which one a model would choose.
- The check by the change view reads the counter in the page's title (a line of the change view); a page that shows its result
  only in its text would show it as new text, as the `changes` tests do.

## A link or a script that opens a window (14.10l)

Until now a link with a `target` and `window.open` were made to open in the same tab (a tab the page opened would not be
attached, so its requests would not go through the egress client). The page's script now **queues the address** instead, and
after each action the engine opens it as a tab of the conversation, behind the page in use, through the same path as
`browser_open` (the same network policy): the answer to the action says `the page opened in the background: p2 <address>`, the
tab is in `browser_list_pages`, and `browser_select_page` works in it. At most three tabs per action, web addresses only (a
`javascript:` address is dropped), a link to a frame by its name is left to the browser, a form with a `target` is still sent in
this tab (its body cannot be replayed from an address), and `window.open` returns a stand-in whose `location` can be set.
Bench (`browser-bench/bench-tabs-chrome.json`): the scenario passes 3/3 with `pages=2 first_page_stays=true` (6 calls, 334 tokens),
the original page staying where it was. Tests: `a_link_with_a_target_opens_a_tab_behind_the_page`,
`a_page_that_opens_windows_gets_tabs_of_the_conversation`.
On the app's browser: with the engine attached to a scratch Electron 45, the two multi-tab tests pass (37 of 40 in the browser suite; the two
download tests as before, and `the_wheel_scrolls_the_page_through_scrollers_that_cannot_move`, a person's wheel through the
watch, which fails there each time and is not caused by the tab script: it fails the same with the script emptied; it passed
in the earlier run of this suite). Cause found: the window was covered by another one, and a covered Electron window renders no
frames, so the `scroll` event the test waits for never fires; with the three occlusion switches
(`CalculateNativeWinOcclusion` off, `disable-backgrounding-occluded-windows`, `disable-renderer-backgrounding`) the test passes,
and it fails again when a window is put over the scratch one. **In the real Studio window** (a throwaway data folder, the
agent given "Seshat's browser", Internal browser, a free Nemotron model): the agent opened `https://www.rust-lang.org/`, found the
link "File an issue!" with `browser_snapshot` and `find`, clicked it, and `browser_list_pages` showed the page it clicked on
unchanged and the GitHub sign-in page as `p3` opened in the background; the agent said so. Seen in that run: the panel shows the
new tab (the person sees what opened), the engine refused `127.0.0.1` and `data:` addresses as it should (so a local test page
cannot be used with the real host), and a refused address leaves a `chrome-error://` page in the conversation.
Not done: there is no `window.opener` (a page that talks to its popup, as many sign-in flows do, gets none); Firefox and the app's
browser were not run on it; a middle-click or Ctrl-click is not seen as a request for a tab.
