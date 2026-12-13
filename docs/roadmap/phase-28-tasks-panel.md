# Phase 28 — The tasks panel when it is wanted

Status: **done 2026-12-01**, asked and agreed by the owner. One step at a time (`AGENTS.md`).

## 1. What the owner asks (2026-12-01)

The panel of conversations beside the rail takes room on pages that have no use for it. On the projects and the other
pages it stays hidden; passing the mouse over the "+" shows it, and leaving hides it again, so that an earlier
conversation is opened without keeping the panel there. Clicking the "+" shows it.

## 2. Agreed (the owner chose between two)

- **Home and a conversation** keep the panel as before. **Every other page hides it**, a project's own page included
  (14.20's review had kept it there).
- While it is hidden, the mouse resting on the "+" shows it **over the page**, which does not move; it goes when the
  mouse has left both, or on Escape, or when the page changes. A short wait before each, so that passing by shows
  nothing and crossing to the panel does not lose it. A button on it keeps it open.
- Clicking the "+" starts a new task and shows the panel.

Left aside: the panel hidden on the home and in conversations too (proposed, not taken).

## 3. Steps

- [x] **28.1 Hidden but for home and conversations, shown by the "+"**. *Exit*: tried in the owner's window.
  Done 2026-12-01, accepted by the owner.

## Journal

- 2026-12-01: asked by the owner after the board's tab (26.2).
- 2026-12-01 (28.1, built and tried, waiting for the owner's word): `components/layout/sidebar/peek.ts` (150 ms before
  it shows, 300 ms before it goes) and the sidebar's floating panel, its fold button a pin there. Type check, the page's
  250 tests and its build pass. In the owner's window with real mouse moves: hidden on the list of projects and on a
  project's page; nothing when the mouse only passes the "+"; shown over the page, which does not move, when it rests
  there; kept on the panel; gone after leaving both and on Escape; an earlier conversation opened from it; the pin and
  the fold button; the "+" shows it again. A panel the person folded with its button stays folded on the home, as
  before, until the "+" is clicked. Not tried: the session menu from the floating panel, a touch screen, the French
  words.
- 2026-12-01 (28.1, done): the owner accepted it.
