import { describe, expect, it } from 'vitest'
import { addTile, AREA, duplicateTile, freeSpot, nudge, pageHeight, pinKind, restack, toPx, type Tile } from './dashboardLayout'
import { pull, snap } from './freeSnap'
import { isNumber } from './tableChunks'

describe('dashboard layout', () => {
  const at = (tiles: Tile[]) => tiles.map((t) => [t.id, t.x, t.y])
  const one = addTile([], { kind: 'table', title: 't', w: 24, h: 8 }, 'a')

  it('adds a tile under the others, or where it is dropped, over what is there and in front', () => {
    expect(at(addTile(one, { kind: 'divider', title: '', w: 24, h: 2 }, 'b'))).toEqual([['a', 0, 0], ['b', 0, 8]])
    const dropped = addTile(one, { kind: 'figure', title: 'f', w: 8, h: 4 }, 'c', 20, 0)
    expect(at(dropped)).toEqual([['a', 0, 0], ['c', 16, 0]])
    expect(dropped[1].z).toBe(1)
  })

  it('moves and resizes a tile by pixels without moving the others, inside the page', () => {
    const two = addTile(addTile([], { kind: 'figure', title: 'f', w: 8, h: 4 }, 'a', 0, 0), { kind: 'figure', title: 'g', w: 8, h: 4 }, 'b', 8, 0)
    expect(at(nudge(two, 'a', { dx: -8 }))).toEqual(at(two))
    const over = nudge(two, 'a', { dx: 100, dy: 9000 })
    expect([toPx(over[0]).x, toPx(over[0]).y + toPx(over[0]).h].map(Math.round)).toEqual([100, AREA.h])
    expect(over[1]).toEqual(two[1])
    expect(Math.round(toPx(nudge(two, 'b', { dw: 9000 })[1]).w)).toBe(AREA.w)
  })

  it('duplicates a tile a step away and in front, without its copy of the result, and restacks', () => {
    const small = addTile([], { kind: 'figure', title: 'f', w: 8, h: 4, result: 'r_1', data: 'd_1' }, 'a')
    const made = duplicateTile(small, 'a', 'b')
    expect([toPx(made[1]).x, toPx(made[1]).y].map(Math.round)).toEqual([16, 16])
    expect([made[1].data, made[1].z]).toEqual([undefined, 1])
    expect(restack(made, 'b', 'back').map((t) => t.z)).toEqual([1, 0])
  })

  it('takes the guides of the page and of the other tiles', () => {
    const other = { x: 0, y: 0, w: 400, h: 200 }
    expect(snap({ x: 3, y: 211, w: 100, h: 100 }, [other], 'move')).toEqual({ box: { x: 0, y: 208, w: 100, h: 100 }, guides: { x: 0, y: 208 } })
    expect(snap({ x: 100, y: 300, w: 297, h: 100 }, [other], 'e').box.w).toBe(300)
    expect(pull(other, 'nw', 10, 20)).toEqual({ x: 10, y: 20, w: 390, h: 180 })
  })

  it('keeps a page at its height until it holds more, and finds room on it', () => {
    expect([pageHeight(0), pageHeight(22), pageHeight(23)]).toEqual([720, 720, 752])
    expect(freeSpot(one, 8, 4)).toEqual({ x: 0, y: 8 })
    expect(freeSpot(one, 8, 16)).toBeUndefined()
  })

  it('chooses the kind of a pinned result', () => {
    expect(pinKind({ rows: [[1]], types: ['BIGINT'] }, false, isNumber)).toBe('figure')
    expect(pinKind({ rows: [[1]], types: ['BIGINT'], chart: {} }, true, isNumber)).toBe('chart')
    expect(pinKind({ rows: [['a'], ['b']], types: ['VARCHAR'] }, false, isNumber)).toBe('table')
  })
})
