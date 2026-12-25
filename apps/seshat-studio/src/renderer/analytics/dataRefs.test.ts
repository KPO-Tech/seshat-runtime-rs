import { describe, expect, it } from 'vitest'
import { hasRefs, resultsNamed, substitute } from './dataRefs'
import type { StoredResult } from './resultToDsl'

const result: StoredResult = {
  id: 'r_3',
  columns: ['departement', 'cout'],
  types: ['VARCHAR', 'DOUBLE'],
  rows: [['Plateau', 10], ['Zou', 4.5], ['Plateau', 12], ['Zou', null], ['Mono', 7]]
}

describe('data references', () => {
  it('finds them and the results they name', () => {
    const code = 'x = BoxPlot(distinct("r_3", "departement"), groups("r_3", "departement", "cout"))\ny = Histogram(data("r_4", "cout"))'
    expect(hasRefs(code)).toBe(true)
    expect(hasRefs('x = Histogram([1, 2])')).toBe(false)
    expect(resultsNamed(code)).toEqual(['r_3', 'r_4'])
  })
  it('puts the numbers in, in the order the labels first appear, skipping missing cells', () => {
    const code = 'BoxPlot(distinct("r_3", "departement"), groups("r_3", "departement", "cout"))\nH(data("r_3", "cout"))'
    expect(substitute(code, { r_3: result })).toBe('BoxPlot(["Plateau","Zou","Mono"], [[10,12], [4.5], [7]])\nH([10,4.5,12,7])')
  })
  it('says which column is missing instead of drawing nothing', () => {
    expect(() => substitute('H(data("r_3", "prix"))', { r_3: result })).toThrow(/no column "prix"/)
    expect(() => substitute('H(data("r_9", "cout"))', { r_3: result })).toThrow(/not loaded/)
  })
})
