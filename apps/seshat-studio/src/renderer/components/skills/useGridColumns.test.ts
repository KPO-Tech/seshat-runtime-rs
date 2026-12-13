import { describe, expect, it } from 'vitest'
import { columnsFor } from './useGridColumns'

describe('the columns of the skills grid', () => {
  it('fits as many 250 px cards with 12 px gaps as the width allows', () => {
    expect(columnsFor(250)).toBe(1)
    expect(columnsFor(511)).toBe(1)
    expect(columnsFor(512)).toBe(2)
    expect(columnsFor(1286)).toBe(4)
    expect(columnsFor(1298)).toBe(5)
    expect(columnsFor(1310)).toBe(5)
    expect(columnsFor(1348)).toBe(5)
    expect(columnsFor(1572)).toBe(6)
  })

  it('is one column when the width is unknown or too small', () => {
    expect(columnsFor(0)).toBe(1)
    expect(columnsFor(-5)).toBe(1)
    expect(columnsFor(Number.NaN)).toBe(1)
    expect(columnsFor(100)).toBe(1)
  })
})
