import type { MilestoneState } from '@renderer/lib/board'

/** How each state is told apart: the colours of its mark and of its bar, and the words that name it. */
export const STATE_LOOK: Record<MilestoneState, { pill: string; bar: string; word: string }> = {
  reached: {
    pill: 'bg-[color-mix(in_srgb,var(--accent-success)_16%,transparent)] text-[var(--accent-success)]',
    bar: 'bg-[color-mix(in_srgb,var(--accent-success)_22%,transparent)] text-[var(--accent-success)] border-[color-mix(in_srgb,var(--accent-success)_45%,transparent)]',
    word: 'stateReached',
  },
  doing: {
    pill: 'bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-primary)]',
    bar: 'bg-[color-mix(in_srgb,var(--accent-primary)_22%,transparent)] text-[var(--accent-primary)] border-[color-mix(in_srgb,var(--accent-primary)_45%,transparent)]',
    word: 'stateDoing',
  },
  idle: {
    pill: 'bg-[var(--surface-hover)] text-[var(--text-muted)]',
    bar: 'bg-[var(--surface-hover)] text-[var(--text-secondary)] border-[var(--border-soft)]',
    word: 'stateIdle',
  },
}

/** Today, on the person's clock, as `YYYY-MM-DD`. */
export function localDay(at = new Date()): string {
  const two = (n: number) => String(n).padStart(2, '0')
  return `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`
}

/** A day written for the reader, in the language of the window: `2026-12-06` as "Dec 6, 2026". */
export function formatDay(day: string, language: string): string {
  const [year, month, of] = day.split('-').map(Number)
  const at = new Date(Date.UTC(year, month - 1, of))
  if (Number.isNaN(at.getTime())) return day
  return at.toLocaleDateString(language, { dateStyle: 'medium', timeZone: 'UTC' })
}

/** The days of a milestone as one line ("Dec 6, 2026 → Dec 31, 2026"); empty when it has none. */
export function formatSpan(starts: string | undefined, due: string | undefined, language: string): string {
  if (starts && due) return starts === due ? formatDay(starts, language) : `${formatDay(starts, language)} → ${formatDay(due, language)}`
  const only = starts ?? due
  return only ? formatDay(only, language) : ''
}
