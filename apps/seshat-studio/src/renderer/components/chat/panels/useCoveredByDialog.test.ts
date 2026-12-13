import { describe, expect, it } from 'vitest'
import { covers } from './useCoveredByDialog'

const rect = (left: number, top: number, width: number, height: number) => ({ left, top, right: left + width, bottom: top + height, width, height })
const panel = rect(900, 40, 600, 800)

describe('what takes the browser\'s view off', () => {
  it('is a modal dialog, wherever its box is: its shade covers the window', () => {
    expect(covers([{ modal: true, rect: rect(0, 0, 200, 100) }], panel)).toBe(true)
  })

  it('is a notice or a menu drawn over the view, and not one drawn beside it', () => {
    expect(covers([{ modal: false, rect: rect(1100, 600, 360, 200) }], panel)).toBe(true)
    expect(covers([{ modal: false, rect: rect(1499, 839, 10, 10) }], panel), 'one pixel over a corner').toBe(true)
    expect(covers([{ modal: false, rect: rect(500, 600, 360, 200) }], panel)).toBe(false)
    expect(covers([{ modal: false, rect: rect(540, 600, 360, 200) }], panel), 'touching its edge').toBe(false)
    expect(covers([{ modal: false, rect: rect(1000, 840, 360, 100) }], panel), 'below it').toBe(false)
    expect(covers([{ modal: false, rect: rect(1500, 600, 360, 100) }], panel), 'past its right edge').toBe(false)
    expect(covers([{ modal: false, rect: rect(500, 0, 10, 10) }, { modal: false, rect: rect(1000, 100, 10, 10) }], panel)).toBe(true)
  })

  it('is nothing without a dialog, and anything while the view\'s place is not known', () => {
    expect(covers([], panel)).toBe(false)
    expect(covers([{ modal: false, rect: rect(0, 0, 10, 10) }], undefined)).toBe(true)
    // A dialog that takes no room (not drawn yet, or hidden) covers nothing.
    expect(covers([{ modal: false, rect: rect(1000, 100, 0, 0) }], panel)).toBe(false)
  })
})
