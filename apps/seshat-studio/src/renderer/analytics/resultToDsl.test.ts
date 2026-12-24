import { describe, expect, it } from 'vitest'
import { parseUi } from '@renderer/components/chat/richblocks/lang/parseUi'
import { MAX_BARS, MAX_TABLE_ROWS, PREVIEW_ROWS, axisName, chartColumn, distributionColumn, resultToDsl, type StoredResult } from './resultToDsl'

const base: StoredResult = {
  id: 'r_1',
  title: 'Consultations par département',
  columns: ['departement', 'consultations'],
  types: ['VARCHAR', 'BIGINT'],
  rows: [
    ['Atlantique', 1200],
    ['Ouémé', 800],
  ],
}

describe('resultToDsl', () => {
  it('draws a table and a bar chart of a text column and a number column', () => {
    const dsl = resultToDsl(base)
    expect(dsl).toContain('Col("departement", "text"), Col("consultations", "number")')
    expect(dsl).toContain('["Atlantique", 1200], ["Ouémé", 800]')
    expect(dsl).toContain('BarChart(["Atlantique", "Ouémé"], [Series("consultations", [1200, 800])]')
    expect(dsl.endsWith('root = Stack([chart, table])')).toBe(true)
  })

  it('escapes quotes, backslashes and line breaks of a text cell', () => {
    const dsl = resultToDsl({ ...base, rows: [['a "b" \\ c\nd', 1], ['x', 2]] })
    expect(dsl).toContain('"a \\"b\\" \\\\ c\\nd"')
  })

  it('keeps a missing cell as an empty text and never writes NaN', () => {
    const dsl = resultToDsl({ ...base, rows: [['a', null], ['b', Number.NaN]] })
    expect(dsl).toContain('["a", ""], ["b", ""]')
    expect(dsl).not.toContain('NaN')
  })

  it('draws only the table when the first column is a number, when there is one row or one column, or too many categories', () => {
    expect(chartColumn({ ...base, types: ['BIGINT', 'BIGINT'] })).toBe(-1)
    expect(chartColumn({ ...base, rows: [['a', 1]] })).toBe(-1)
    expect(chartColumn({ ...base, columns: ['a'], types: ['VARCHAR'], rows: [['a'], ['b']] })).toBe(-1)
    const many = Array.from({ length: MAX_BARS + 1 }, (_, i) => [`c${i}`, i])
    expect(chartColumn({ ...base, rows: many })).toBe(-1)
    expect(resultToDsl({ ...base, types: ['VARCHAR', 'VARCHAR'] })).toContain('root = Stack([table])')
  })

  it('draws a limited number of rows', () => {
    const rows = Array.from({ length: MAX_TABLE_ROWS + 50 }, (_, i) => [`c${i}`, i])
    const dsl = resultToDsl({ ...base, rows })
    expect(dsl).toContain(`"c${PREVIEW_ROWS - 1}"`)
    expect(dsl).not.toContain(`"c${PREVIEW_ROWS}"`)
  })

  it('recognises the numeric types of DuckDB', () => {
    for (const type of ['INTEGER', 'BIGINT', 'DOUBLE', 'DECIMAL(18,3)', 'HUGEINT', 'FLOAT', 'UBIGINT']) {
      expect(chartColumn({ ...base, types: ['VARCHAR', type] })).toBe(1)
    }
    expect(chartColumn({ ...base, types: ['VARCHAR', 'DATE'] })).toBe(-1)
  })

  it('draws a histogram with its mean and density for a lone column of numbers',()=>{
    const cost: StoredResult = { id: 'r_7', columns: ['cout'], types: ['DOUBLE'], rows: Array.from({ length: 20 }, (_, i) => [i + 0.5]) }
    expect(distributionColumn(cost)).toBe(0)
    const dsl = resultToDsl(cost)
    expect(dsl).toMatch(/Histogram\(\[0.5, 1.5, .*\], 6, "r_7"|Histogram\(\[0.5, 1.5/)
    expect(dsl).toContain(', null, true, true)')
    expect(parseUi(dsl, { streaming: false }).errors).toEqual([])
    expect(dsl.endsWith('root = Stack([chart, table])')).toBe(true)
    expect(distributionColumn({ ...cost, rows: cost.rows.slice(0, 5) })).toBe(-1)
    expect(distributionColumn(base)).toBe(-1)
  })
})

describe('a chart asked for with the chart tool', () => {
  const base = { id: 'r_2', title: 'Visites', columns: ['district', 'mois', 'v'], types: ['VARCHAR', 'BIGINT', 'BIGINT'], rows: [['Littoral', 1, 120], ['Couffo', 1, 80], ['Littoral', 2, 130]] }
  it('draws the kind and the columns that were asked for, over all the rows', () => {
    expect(resultToDsl({ ...base, chart: { kind: 'bar', x: 'district', y: ['v'] } })).toContain('BarChart(["Littoral", "Couffo", "Littoral"], [Series("v", [120, 80, 130])]')
    expect(resultToDsl({ ...base, chart: { kind: 'line', x: 'mois', y: ['v'] } })).toContain('LineChart([1, 1, 2]')
    expect(resultToDsl({ ...base, chart: { kind: 'box', x: 'district', y: ['v'] } })).toContain('BoxPlot(["Littoral", "Couffo"], [[120, 130], [80]]')
    expect(resultToDsl({ ...base, chart: { kind: 'histogram', y: ['v'] } })).toContain('Histogram([120, 80, 130]')
  })
  it('writes programs the rich-block language accepts, for each kind', () => {
    const charts: NonNullable<StoredResult['chart']>[] = [{ kind: 'bar', x: 'district', y: ['v'] }, { kind: 'line', x: 'mois', y: ['v'] }, { kind: 'box', x: 'district', y: ['v'] }, { kind: 'histogram', y: ['v'] }]
    for (const chart of charts) {
      expect(parseUi(resultToDsl({ ...base, chart }), { streaming: false }).errors, chart.kind).toEqual([])
    }
  })
  it('falls back to the usual drawing when a column is not in the result', () => {
    const program = resultToDsl({ ...base, chart: { kind: 'bar', x: 'nope', y: ['v'] } })
    expect(program).toContain('Table(')
    expect(program).not.toContain('Series("v", [120, 80, 130])]')
  })
})

it('draws the rate of a result, else a column that varies', () => {
  const result = (columns: string[], rows: unknown[][]) => ({ id: 'r_1', columns, types: ['VARCHAR', 'BIGINT', 'BIGINT', 'DOUBLE'].slice(0, columns.length), rows })
  expect(chartColumn(result(['critère', 'contrôles', 'conformes', 'Taux conformité (%)'], [['a', 120, 75, 62.5], ['b', 120, 84, 70]]))).toBe(3)
  expect(chartColumn(result(['critère', 'contrôles', 'conformes'], [['a', 120, 75], ['b', 120, 84]]))).toBe(2)
  expect(chartColumn(result(['critère', 'contrôles'], [['a', 120], ['b', 120]]))).toBe(1)
})

it('spells out a column that reads as an identifier', () => {
  expect(['nb_consultations', 'taux_conformite_pct', 'Taux (%)', 'mois'].map(axisName)).toEqual(['Nb consultations', 'Taux conformite (%)', 'Taux (%)', 'mois'])
})
