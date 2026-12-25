// The table viewer draws a long result by chunks as the person scrolls, so a result of thousands of rows stays light (33.3b).

/** Rows drawn at first, and added each time the end of the table is reached. */
export const CHUNK = 200

/** How many rows to draw after the end was reached: one more chunk, never past the total. */
export const nextShown = (shown: number, total: number): number => Math.min(total, shown + CHUNK)

/** A cell as text: nothing for a missing value, numbers as they are, anything else as a string. */
/** A key figure as it is read: its thousands apart, in the language's way. A year or an identifier stays as it is. */
export function figureText(value: unknown, column: string, language: string): string {
  if (typeof value !== 'number' || !Number.isFinite(value) || /^(ann[ée]e|year|id)$|_id$/i.test(column)) return cellText(value)
  return new Intl.NumberFormat(language, { maximumFractionDigits: 2 }).format(value)
}

export function cellText(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'object') return JSON.stringify(value)
  return String(value)
}

const MIDNIGHT = /[T ]00:00:00(\.0+)?(Z|[+-]00(:?00)?)?$/

/** Whether every value of a date column is at midnight: then the hour says nothing and is left out. */
export const allMidnight = (values: unknown[]): boolean => {
  const filled = values.filter((value) => value !== null && value !== undefined)
  return filled.length > 0 && filled.every((value) => typeof value === 'string' && MIDNIGHT.test(value))
}

/** The date of a timestamp without its hour (when `allMidnight` said so). */
export const dayOnly = (value: unknown): string => (typeof value === 'string' ? value.replace(MIDNIGHT, '') : cellText(value))

/** Whether a column of this type is numbers (right-aligned). */
export const isNumber = (type: string): boolean => /^U?(TINY|SMALL|BIG|HUGE)?INT|DOUBLE|FLOAT|DECIMAL|REAL|NUMERIC/i.test(type)

export type ColumnKind = 'number' | 'date' | 'text' | 'boolean'

/** What a column holds, from its DuckDB type: drawn as a small icon in the header. */
export function columnKind(type: string): ColumnKind {
  if (isNumber(type)) return 'number'
  if (/^(DATE|TIMESTAMP|TIME)/i.test(type)) return 'date'
  if (/^BOOL/i.test(type)) return 'boolean'
  return 'text'
}

/** Rows a table shows in the conversation before the person opens it whole: a glance, not a page. */
export const CELL_ROWS = 10
