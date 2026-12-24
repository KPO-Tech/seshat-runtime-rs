import { describe, expect, it } from 'vitest'
import { boxStats, ecdf, kde, normalQuantile, qqPoints, quantile } from './statistics'

describe('quantile and box', () => {
  it('interpolates like numpy', () => {
    expect(quantile([1, 2, 3, 4], 0.5)).toBe(2.5)
    expect(quantile([1, 2, 3, 4, 5], 0.25)).toBe(2)
    expect(quantile([], 0.5)).toBeNaN()
  })
  it('puts the far values out of the whiskers', () => {
    const box = boxStats([1, 2, 3, 4, 5, 6, 7, 8, 9, 100])!
    expect(box.median).toBe(5.5)
    expect(box.outliers).toEqual([100])
    expect(box.high).toBe(9)
    expect(box.max).toBe(100)
    expect(box.n).toBe(10)
  })
  it('ignores what is not a number, and says nothing of nothing', () => {
    expect(boxStats([NaN, 4, 6])!.n).toBe(2)
    expect(boxStats([])).toBeNull()
  })
})

describe('ecdf', () => {
  it('steps once per distinct value and ends at 1', () => {
    expect(ecdf([3, 1, 1, 2])).toEqual([[1, 0.5], [2, 0.75], [3, 1]])
  })
})

describe('normal quantile and Q-Q', () => {
  it('knows the usual values', () => {
    expect(normalQuantile(0.5)).toBeCloseTo(0, 9)
    expect(normalQuantile(0.975)).toBeCloseTo(1.959964, 5)
    expect(normalQuantile(0.025)).toBeCloseTo(-1.959964, 5)
    expect(normalQuantile(0)).toBe(-Infinity)
  })
  it('lines up values that are normal, with the line through the quartiles', () => {
    const values = Array.from({ length: 99 }, (_, i) => 10 + 2 * normalQuantile((i + 1) / 100))
    const { points, line } = qqPoints(values)
    expect(points).toHaveLength(99)
    const [[x0, y0], [x1, y1]] = line!
    expect((y1 - y0) / (x1 - x0)).toBeCloseTo(2, 1)
  })
})

describe('density', () => {
  it('integrates to about 1', () => {
    const curve = kde([1, 2, 2, 3, 3, 3, 4, 4, 5], -5, 11, 200)
    const step = 16 / 199
    expect(curve.reduce((sum, [, d]) => sum + d * step, 0)).toBeCloseTo(1, 1)
    expect(kde([1], 0, 1)).toEqual([])
  })
})
