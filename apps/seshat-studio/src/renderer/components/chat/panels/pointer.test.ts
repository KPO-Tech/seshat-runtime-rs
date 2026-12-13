import { describe, expect, it } from 'vitest'
import { heldMask, hostButton, nextPress, safeCursor } from './pointer'

describe('safeCursor', () => {
  it('keeps the cursors the panel can draw and falls back to the arrow', () => {
    expect(safeCursor('pointer')).toBe('pointer')
    expect(safeCursor('TEXT')).toBe('text')
    expect(safeCursor('url(/hand.png) 2 2, grab')).toBe('grab')
    expect(safeCursor('url(/hand.png) 2 2')).toBe('default')
    expect(safeCursor('')).toBe('default')
    expect(safeCursor(undefined)).toBe('default')
    expect(safeCursor('javascript:alert(1)')).toBe('default')
  })
})

describe('nextPress', () => {
  it('counts presses that follow each other close by', () => {
    const first = nextPress(null, 1000, 50, 50)
    expect(first.count).toBe(1)
    const second = nextPress(first, 1200, 52, 49)
    expect(second.count).toBe(2)
    const third = nextPress(second, 1400, 50, 50)
    expect(third.count).toBe(3)
    expect(nextPress(third, 1600, 50, 50).count).toBe(3)
  })

  it('starts again when the press is late or far', () => {
    const first = nextPress(null, 1000, 50, 50)
    expect(nextPress(first, 2000, 50, 50).count).toBe(1)
    expect(nextPress(first, 1100, 200, 50).count).toBe(1)
  })
})

describe('buttons', () => {
  it('maps the mouse buttons to the host', () => {
    expect(heldMask(0)).toBe(1)
    expect(heldMask(2)).toBe(2)
    expect(heldMask(1)).toBe(4)
    expect([0, 1, 2, 3, 4].map(hostButton)).toEqual([0, 1, 2, 0, 0])
  })
})
