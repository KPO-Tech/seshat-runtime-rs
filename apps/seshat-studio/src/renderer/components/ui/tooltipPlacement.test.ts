import { describe, expect, it } from 'vitest'
import { tooltipPlacement } from './tooltipPlacement'

describe('where a tooltip goes', () => {
  it('sits beside the entry, vertically centred, on the side asked', () => {
    const anchor = { left: 320, top: 8, right: 356, bottom: 40 }
    const viewport = { width: 1200, height: 800 }
    expect(tooltipPlacement(anchor, 'right', viewport)).toEqual({ left: 364, top: 24, transform: 'translateY(-50%)' })
    expect(tooltipPlacement(anchor, 'left', viewport)).toEqual({ left: 312, top: 24, transform: 'translate(-100%, -50%)' })
  })

  it('flips to the other side when the window has no room', () => {
    const viewport = { width: 1000, height: 800 }
    // Near the right edge, asked right: it goes left of the entry.
    const nearRight = { left: 900, top: 8, right: 940, bottom: 40 }
    expect(tooltipPlacement(nearRight, 'right', viewport)).toEqual({ left: 892, top: 24, transform: 'translate(-100%, -50%)' })
    // Near the left edge, asked left: it goes right of the entry.
    const nearLeft = { left: 100, top: 8, right: 140, bottom: 40 }
    expect(tooltipPlacement(nearLeft, 'left', viewport)).toEqual({ left: 148, top: 24, transform: 'translateY(-50%)' })
  })

  it('keeps the side asked when neither has room', () => {
    const narrow = { left: 100, top: 8, right: 140, bottom: 40 }
    const viewport = { width: 260, height: 60 }
    expect(tooltipPlacement(narrow, 'right', viewport).transform).toBe('translateY(-50%)')
    expect(tooltipPlacement(narrow, 'left', viewport).transform).toBe('translate(-100%, -50%)')
  })

  it('goes under an entry, aligned on its left, and above it as asked', () => {
    const anchor = { left: 180, top: 300, right: 900, bottom: 322 }
    const viewport = { width: 1200, height: 800 }
    expect(tooltipPlacement(anchor, 'bottom', viewport)).toEqual({ left: 180, top: 330, transform: 'none' })
    expect(tooltipPlacement(anchor, 'top', viewport)).toEqual({ left: 180, top: 292, transform: 'translateY(-100%)' })
  })

  it('flips above when the window has no room below', () => {
    const nearBottom = { left: 180, top: 760, right: 900, bottom: 782 }
    const viewport = { width: 1200, height: 800 }
    expect(tooltipPlacement(nearBottom, 'bottom', viewport)).toEqual({ left: 180, top: 752, transform: 'translateY(-100%)' })
  })
})
