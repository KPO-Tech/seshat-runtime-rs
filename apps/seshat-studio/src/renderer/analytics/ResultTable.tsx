import { Calendar, CheckCorrect } from '@icon-park/react'
import type { StoredResult } from './resultToDsl'
import { allMidnight, cellText, dayOnly, columnKind, type ColumnKind } from './tableChunks'

/** The small icon of a column's kind in its header, like Data Formulator's: a date, text, numbers, true / false. */
export function KindIcon({ kind }: { kind: ColumnKind }) {
  if (kind === 'date') return <Calendar theme="outline" size={12} className="shrink-0 text-app-text-muted" />
  if (kind === 'boolean') return <CheckCorrect theme="outline" size={12} className="shrink-0 text-app-text-muted" />
  return <span className="shrink-0 font-mono text-[9px] leading-none text-app-text-muted">{kind === 'number' ? '123' : 'Abc'}</span>
}

/**
 * The rows of a result as a table. It is as wide as its columns need: a wide table scrolls sideways in its box, and the box has no frame or
 * rounding, so the edges of the table are the edges of the page it sits in. `rows` is how many to draw (all by default).
 */
export function ResultTable({ data, rows }: { data: StoredResult; rows?: number }) {
  const shown = data.rows.slice(0, rows ?? data.rows.length)
  // A date column whose every value is at midnight is shown as days.
  const days = data.columns.map((_, index) => columnKind(data.types[index] ?? '') === 'date' && allMidnight(data.rows.map((row) => row[index])))
  return (
    <table className="w-full border-separate border-spacing-0 text-[12px]">
      <thead>
        <tr>
          <th className="sticky left-0 top-0 z-20 border-b border-app-border-subtle bg-app-surface px-3 py-1.5 text-right font-normal text-app-text-muted">#</th>
          {data.columns.map((column, index) => {
            const kind = columnKind(data.types[index] ?? '')
            return (
              <th key={column} className={`sticky top-0 z-10 whitespace-nowrap border-b border-app-border-subtle bg-app-surface px-3 py-1.5 font-semibold ${kind === 'number' ? 'text-right' : 'text-left'}`}>
                <span className={`inline-flex items-center gap-1.5 ${kind === 'number' ? 'flex-row-reverse' : ''}`}>
                  <KindIcon kind={kind} />
                  {column}
                </span>
              </th>
            )
          })}
        </tr>
      </thead>
      <tbody>
        {shown.map((row, rowIndex) => (
          <tr key={rowIndex} className="hover:bg-[var(--surface-hover)]">
            <td className="sticky left-0 border-b border-app-border-subtle bg-app-surface px-3 py-1 text-right text-app-text-muted">{rowIndex + 1}</td>
            {data.columns.map((column, index) => (
              <td key={column} className={`whitespace-nowrap border-b border-app-border-subtle px-3 py-1 ${columnKind(data.types[index] ?? '') === 'number' ? 'text-right tabular-nums' : 'text-left'}`}>
                {days[index] ? dayOnly(row[index]) : cellText(row[index])}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
}
