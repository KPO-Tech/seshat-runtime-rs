import { describe, expect, it } from 'vitest'
import type { Tile } from './dashboardLayout'
import { readingOrder, stepTo, slidesOf, fitBoard, MIN_ROW_PX } from './presentation'

const tile = (id: string, x: number, y: number) => ({ id, x, y, w: 1, h: 1 }) as Tile

describe('a presentation', () => {
  it('walks the tiles row by row, left to right', () => {
    expect(readingOrder([tile('c', 0, 2), tile('b', 3, 0), tile('a', 0, 0)]).map((t) => t.id)).toEqual(['a', 'b', 'c'])
  })

  it('shows each page whole, then its tiles', () => {
    const slides = slidesOf([tile('a', 0, 0), { ...tile('b', 0, 0), page: 2 }], 2)
    expect(slides.map((slide) => [slide.page, slide.tile?.id])).toEqual([[1, undefined], [1, 'a'], [2, undefined], [2, 'b']])
  })

  it('stops at both ends', () => {
    expect(stepTo(0, 'ArrowRight', 2)).toBe(1)
    expect(stepTo(1, ' ', 2)).toBe(1)
    expect(stepTo(0, 'ArrowLeft', 2)).toBe(0)
    expect(stepTo(1, 'Home', 2)).toBe(0)
    expect(stepTo(0, 'End', 4)).toBe(3)
    expect(stepTo(1, 'a', 4)).toBe(1)
  })
})

describe('the size of a presented board', () => {
  it('magnifies a short board fully and a tall one only as far as it fits', () => {
    const short = fitBoard(864, 4, 8, 72, 1.3)
    expect(short.zoom).toBe(1.3)
    const tall = fitBoard(864, 26, 8, 72, 1.3)
    expect(tall.zoom).toBeLessThan(1)
    expect(tall.row).toBeCloseTo(MIN_ROW_PX)
    expect((26 * tall.row + 25 * 8 + 72) * tall.zoom).toBeCloseTo(864)
  })
})
