import { describe, expect, it } from 'vitest'
import { buildTableModel } from './tableModel'

const col = (label: string) => ({ kind: 'element', name: 'Col', props: { label } })
const columns = [col('Pair'), col('Gap'), col('p')]

describe('a row with more values than columns', () => {
  it('marks the table as shifted: a decimal comma written as a number splits into two cells', () => {
    expect(buildTableModel(columns, [['40 vs 50', 2, 60, 'p < 0.001']]).overflow).toBe(true)
  })

  it('leaves alone rows that fit, short rows, and rows under a cell that spans them', () => {
    expect(buildTableModel(columns, [['40 vs 50', 2.6, 'p < 0.001'], ['50 vs 60']]).overflow).toBe(false)
    const tall = { kind: 'element', name: 'Cell', props: { content: 'all', rowspan: 2 } }
    expect(buildTableModel(columns, [[tall, 1, 2], [3, 4]]).overflow).toBe(false)
  })
})
