import { describe, expect, it } from 'vitest'
import { beginDraft, isChanged, recordStep, redo, undo, UNDO_LIMIT } from './draft'
import type { Board, Tile } from './dashboardLayout'

const tile = (id: string, x: number, y: number): Tile => ({ id, x, y, w: 6, h: 4, kind: 'table', result: 'r_1', data: 'd_1', title: id })
const board: Board = { project_id: 'p', board: 'b1', title: 'Suivi', updated: 7, tiles: [tile('b', 6, 0), tile('a', 0, 0)] }

describe('dashboard draft', () => {
  it('records a change, undoes and redoes it', () => {
    const begun = beginDraft(board)
    const renamed = recordStep(begun, { ...begun.now, title: 'Suivi 2026' })
    expect([renamed.base, renamed.now.title, isChanged(renamed)]).toEqual([7, 'Suivi 2026', true])
    expect(isChanged(undo(renamed))).toBe(false)
    expect(redo(undo(renamed)).now.title).toBe('Suivi 2026')
  })
  it('takes the same tiles in another order as no change', () => {
    const begun = beginDraft(board)
    expect(recordStep(begun, { title: 'Suivi', pages: [''], paper: 'white', tiles: [...begun.now.tiles].reverse() })).toBe(begun)
  })
  it('forgets what was undone once something else is done, and keeps a limited past', () => {
    let draft = beginDraft(board)
    draft = undo(recordStep(draft, { ...draft.now, title: 'x' }))
    draft = recordStep(draft, { ...draft.now, title: 'y' })
    expect(draft.future).toEqual([])
    for (let i = 0; i < UNDO_LIMIT + 5; i++) draft = recordStep(draft, { ...draft.now, title: `${i}` })
    expect(draft.past).toHaveLength(UNDO_LIMIT)
  })
})
