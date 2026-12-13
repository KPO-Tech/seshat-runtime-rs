import type { Column } from '@renderer/lib/board'

/** The colour of each column's dot, on the board and on an open card. */
export const COLUMN_DOTS: Record<Column, string> = {
  todo: 'bg-[var(--text-muted)]',
  doing: 'bg-[var(--accent-primary)]',
  checking: 'bg-[var(--accent-warning)]',
  done: 'bg-[var(--accent-success)]',
}
