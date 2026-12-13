import { describe, expect, it } from 'vitest'
import { GAP_Y, layoutTeam, NODE_H, NODE_W } from './teamGraph'

const at = (placed: ReturnType<typeof layoutTeam>['placed'], id: string) => placed.find((node) => node.id === id)!

describe('layoutTeam', () => {
  it('puts the head on the first row and its reports below, centred under it', () => {
    const { placed, height } = layoutTeam([
      { id: 'ceo', reports_to: null },
      { id: 'cto', reports_to: 'ceo' },
      { id: 'pm', reports_to: 'ceo' },
    ])
    expect(at(placed, 'ceo').y).toBe(0)
    expect(at(placed, 'cto').y).toBe(NODE_H + GAP_Y)
    expect(at(placed, 'cto').x).toBeLessThan(at(placed, 'pm').x)
    expect(at(placed, 'ceo').x + NODE_W / 2).toBeCloseTo((at(placed, 'cto').x + at(placed, 'pm').x + NODE_W) / 2)
    expect(height).toBe(NODE_H + GAP_Y + NODE_H)
  })

  it('keeps several heads side by side and never overlaps two nodes of a row', () => {
    const { placed } = layoutTeam([
      { id: 'a', reports_to: null },
      { id: 'b', reports_to: null },
      { id: 'a1', reports_to: 'a' },
      { id: 'a2', reports_to: 'a' },
      { id: 'b1', reports_to: 'b' },
    ])
    const row = placed.filter((node) => node.depth === 1).sort((p, q) => p.x - q.x)
    for (let i = 1; i < row.length; i += 1) expect(row[i].x - row[i - 1].x).toBeGreaterThanOrEqual(NODE_W)
    expect(placed).toHaveLength(5)
  })

  it('treats a member whose chief is missing as a head, and survives a circle', () => {
    expect(layoutTeam([{ id: 'x', reports_to: 'ghost' }]).placed).toHaveLength(1)
    const circle = layoutTeam([
      { id: 'p', reports_to: 'q' },
      { id: 'q', reports_to: 'p' },
    ])
    expect(circle.placed.length).toBeLessThanOrEqual(2)
  })

  it('is empty for no member', () => {
    expect(layoutTeam([])).toEqual({ placed: [], width: 0, height: 0 })
  })
})
