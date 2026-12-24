// The draft of a dashboard in edit mode (phase 33, 33.10b): nothing is written before "Save", and every change can be undone. A draft
// is kept here, so that closing the panel or leaving the page does not lose it.
import type { Board, Paper, Tile } from './dashboardLayout'

export const UNDO_LIMIT = 50

export interface Layout {
  title: string
  pages: string[]
  paper: Paper
  tiles: Tile[]
}
export interface Draft {
  /** The date of the dashboard the draft was taken from: the engine refuses to write over a later one. */
  base?: number
  origin: Layout
  past: Layout[]
  now: Layout
  future: Layout[]
}

const same = (a: Layout, b: Layout): boolean => JSON.stringify(a) === JSON.stringify(b)
const inOrder = (tiles: Tile[]): Tile[] => [...tiles].sort((a, b) => (a.page ?? 1) - (b.page ?? 1) || a.y - b.y || a.x - b.x)

export const beginDraft = (board: Board): Draft => {
  const layout = { title: board.title, pages: board.pages?.length ? board.pages : [''], paper: board.paper ?? ('white' as const), tiles: inOrder(board.tiles) }
  return { base: board.updated, origin: layout, past: [], now: layout, future: [] }
}

/** A change of the draft: one step to undo, unless it changes nothing. */
export function recordStep(draft: Draft, next: Layout): Draft {
  const layout = { title: next.title, pages: next.pages, paper: next.paper, tiles: inOrder(next.tiles) }
  if (same(draft.now, layout)) return draft
  return { ...draft, past: [...draft.past, draft.now].slice(-UNDO_LIMIT), now: layout, future: [] }
}

export function undo(draft: Draft): Draft {
  const previous = draft.past.at(-1)
  return previous ? { ...draft, past: draft.past.slice(0, -1), now: previous, future: [draft.now, ...draft.future] } : draft
}

export function redo(draft: Draft): Draft {
  const [next, ...rest] = draft.future
  return next ? { ...draft, past: [...draft.past, draft.now], now: next, future: rest } : draft
}

export const isChanged = (draft: Draft): boolean => !same(draft.origin, draft.now)

export const keptDrafts = new Map<string, Draft>()
