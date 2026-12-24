// Analytics (phase 32): a stored query result as a rich-block program. Pure: no React, no API, so the analytics folder can
// leave Studio whole. The cells come from the host's analytics route, never from the model.

export type StoredResult = {
  id: string
  title?: string
  sql?: string
  columns: string[]
  types: string[]
  rows: unknown[][]
  truncated?: boolean
  /** How the engine's `chart` tool asked for the rows to be drawn (the result is a copy of another with this added). */
  chart?: { kind: 'bar' | 'line' | 'histogram' | 'box'; x?: string; y: string[] }
}

/** The most rows the table of one result draws; the person is told how many there are. */
export const MAX_TABLE_ROWS = 50
/** A result longer than that is a list of observations, not a table to read: only its first rows are drawn. */
export const PREVIEW_ROWS = 20

/** How many rows of a result of `count` rows its table draws. */
export const shownRows = (count: number): number => (count > MAX_TABLE_ROWS ? PREVIEW_ROWS : count)
/** A bar chart past this many categories is unreadable: only the table is drawn. */
export const MAX_BARS = 30

const NUMERIC = /^U?(TINY|SMALL|BIG|HUGE)?INT|DOUBLE|FLOAT|DECIMAL|REAL|NUMERIC/i

const quote = (value: unknown): string => {
  if (typeof value === 'number') return Number.isFinite(value) ? String(value) : '""'
  return JSON.stringify(String(value ?? ''))
}

/** A column's name as written on an axis: one that reads as an identifier is spelled out. */
export const axisName = (name: string): string => {
  if (!name.includes('_')) return name
  const words = name.replace(/_(pct|percent)$/i, ' (%)').replace(/_+/g, ' ').trim()
  return words.charAt(0).toUpperCase() + words.slice(1)
}

export const isNumericType = (type: string): boolean => NUMERIC.test(type)

/** A column that already compares its rows: a rate or a share, by its name. */
const RATE = /%|taux|rate|pct|percent|pourcent|proportion/i

/** The index of the column a bar chart plots, after a text column: a rate when there is one, else the first of numbers that differ
    from a row to another (the same count everywhere draws nothing), else the first; -1 when no chart makes sense. */
export function chartColumn(result: StoredResult): number {
  if (result.columns.length < 2 || result.rows.length < 2 || result.rows.length > MAX_BARS) return -1
  if (isNumericType(result.types[0] ?? '')) return -1
  const numeric = result.types.map((_, index) => index).filter((index) => index > 0 && isNumericType(result.types[index] ?? ''))
  const varies = (index: number) => result.rows.some((row) => row[index] !== result.rows[0]?.[index])
  return numeric.find((index) => RATE.test(result.columns[index] ?? '')) ?? numeric.find(varies) ?? numeric[0] ?? -1
}

/** The index of the only column of a result of numbers a histogram can show (enough values, one numeric column, no labels): else -1. */
export function distributionColumn(result: StoredResult): number {
  const numeric = result.types.map((type, index) => (isNumericType(type) ? index : -1)).filter((index) => index >= 0)
  if (numeric.length !== 1 || result.columns.length > 2 || result.rows.length < 8) return -1
  // A second column is only allowed when it is a count of a kind (text): a table of labels and numbers is a bar chart's.
  return result.columns.length === 1 ? numeric[0] : -1
}

/** The chart a `chart` call asked for, or null when its columns are not in the result (then the usual choice is made). Rows are all drawn: it was asked for. */
export function requestedChart(result: StoredResult): string | null {
  const spec = result.chart
  if (!spec) return null
  const at = (name: string | undefined) => (name ? result.columns.indexOf(name) : -1)
  const ys = spec.y.map(at).filter((index) => index >= 0)
  if (ys.length === 0) return null
  const number = (value: unknown) => (typeof value === 'number' && Number.isFinite(value) ? value : 0)
  const title = quote(result.title ?? '')
  if (spec.kind === 'histogram') {
    const values = result.rows.map((row) => row[ys[0]]).filter((cell): cell is number => typeof cell === 'number' && Number.isFinite(cell))
    if (values.length === 0) return null
    return `Histogram([${values.join(', ')}], ${Math.max(5, Math.min(30, Math.ceil(Math.log2(values.length)) + 1))}, ${title}, ${quote(axisName(result.columns[ys[0]]))}, null, true, true)`
  }
  const x = at(spec.x)
  if (x < 0) return null
  if (spec.kind === 'box') {
    const groups = [...new Set(result.rows.map((row) => String(row[x] ?? '')))]
    const values = groups.map((group) => result.rows.filter((row) => String(row[x] ?? '') === group).map((row) => number(row[ys[0]])))
    return `BoxPlot([${groups.map(quote).join(', ')}], [${values.map((list) => `[${list.join(', ')}]`).join(', ')}], ${title}, ${quote(axisName(result.columns[x]))}, ${quote(axisName(result.columns[ys[0]]))})`
  }
  const labels = result.rows.map((row) => quote(row[x])).join(', ')
  const series = ys.map((index) => `Series(${quote(axisName(result.columns[index]))}, [${result.rows.map((row) => number(row[index])).join(', ')}])`).join(', ')
  if (spec.kind === 'line') return `LineChart([${labels}], [${series}], "", ${title}, ${quote(axisName(result.columns[x]))}, ${quote(axisName(result.columns[ys[0]]))})`
  return `BarChart([${labels}], [${series}], "grouped", "", true, ${title})`
}

/** The chart of a result as a program of the rich-block language: the one asked for with `chart`, else the usual choice (bars, histogram); null when none fits. */
export function chartProgram(result: StoredResult): string | null {
  const asked = requestedChart(result)
  if (asked) return asked
  const plotted = chartColumn(result)
  if (plotted > 0) {
    const labels = result.rows.map((row) => quote(row[0])).join(', ')
    const values = result.rows.map((row) => (typeof row[plotted] === 'number' && Number.isFinite(row[plotted]) ? row[plotted] : 0)).join(', ')
    return `BarChart([${labels}], [Series(${quote(axisName(result.columns[plotted]))}, [${values}])], "grouped", "", true, ${quote(result.title ?? '')})`
  }
  const at = distributionColumn(result)
  if (at >= 0) {
    const values = result.rows.map((row) => row[at]).filter((cell): cell is number => typeof cell === 'number' && Number.isFinite(cell))
    return `Histogram([${values.join(', ')}], ${Math.max(5, Math.min(30, Math.ceil(Math.log2(values.length)) + 1))}, ${quote(result.title ?? '')}, ${quote(axisName(result.columns[at]))}, null, true, true)`
  }
  return null
}

export function resultToDsl(result: StoredResult): string {
  const numeric = (index: number) => isNumericType(result.types[index] ?? '')
  const columns = result.columns.map((name, index) => `Col(${quote(name)}, ${numeric(index) ? '"number"' : '"text"'})`).join(', ')
  const shown = result.rows.slice(0, shownRows(result.rows.length))
  const rows = shown.map((row) => `[${row.map(quote).join(', ')}]`).join(', ')
  const title = quote(result.title || result.id)
  const program = `table = Table([${columns}], [${rows}], ${title}, true)\n`
  const chart = chartProgram(result)
  return chart ? `${program}chart = ${chart}\nroot = Stack([chart, table])` : `${program}root = Stack([table])`
}
