// Analytics (phase 32, A5): references to the cells of a stored result inside a rich block. The model writes
//   BoxPlot(distinct("r_3", "departement"), groups("r_3", "departement", "cout"))
// and never sees a cell; the page reads the result from the host and puts the numbers in before it draws.
//   data(result, column)               the column, in row order
//   distinct(result, column)           its distinct values, in order of first appearance
//   groups(result, labelColumn, value) the numbers of `value` for each distinct label, in the same order
import type { StoredResult } from './resultToDsl'

export const REF = /\b(data|distinct|groups)\(\s*"(r_\d+)"\s*,\s*"([^"]+)"(?:\s*,\s*"([^"]+)")?\s*\)/g
/** A column longer than this is thinned (every k-th value) so the program stays drawable. */
export const MAX_VALUES = 20000

export const hasRefs = (code: string): boolean => new RegExp(REF.source).test(code)

export function resultsNamed(code: string): string[] {
  return [...new Set([...code.matchAll(REF)].map((match) => match[2]))]
}

function column(result: StoredResult, name: string): number {
  const index = result.columns.indexOf(name)
  if (index < 0) throw new Error(`${result.id}: no column "${name}" (columns: ${result.columns.join(', ')})`)
  return index
}

const thin = <T,>(values: T[]): T[] => (values.length <= MAX_VALUES ? values : values.filter((_, i) => i % Math.ceil(values.length / MAX_VALUES) === 0))
const asNumber = (cell: unknown): number | null => (typeof cell === 'number' && Number.isFinite(cell) ? cell : null)

function render(values: unknown[]): string {
  return JSON.stringify(values.map((cell) => (typeof cell === 'number' || typeof cell === 'string' ? cell : cell === null || cell === undefined ? '' : String(cell))))
}

/** The program with each reference replaced by its numbers (or labels), from the results in `loaded`. */
export function substitute(code: string, loaded: Record<string, StoredResult>): string {
  return code.replace(REF, (_all, kind: string, id: string, first: string, second?: string) => {
    const result = loaded[id]
    if (!result) throw new Error(`${id}: not loaded`)
    const at = column(result, first)
    if (kind === 'data') {
      const cells = result.rows.map((row) => row[at])
      const numeric = cells.every((cell) => cell === null || cell === undefined || typeof cell === 'number')
      return render(thin(numeric ? cells.map(asNumber).filter((cell): cell is number => cell !== null) : cells))
    }
    const labels = [...new Set(result.rows.map((row) => String(row[at] ?? '')))]
    if (kind === 'distinct') return render(labels)
    if (!second) throw new Error('groups needs a result, a label column and a value column')
    const value = column(result, second)
    return `[${labels.map((label) => render(thin(result.rows.filter((row) => String(row[at] ?? '') === label).map((row) => asNumber(row[value])).filter((cell): cell is number => cell !== null)))).join(', ')}]`
  })
}
