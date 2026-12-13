import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Left, Right } from '@icon-park/react'
import { daysOf, marksOn, monthWeeks, stateOf, type Card, type Milestone } from '@renderer/lib/board'
import { localDay, STATE_LOOK } from './milestoneLook'

type Props = {
  /** The milestones that have a day. */
  milestones: Milestone[]
  cards: Card[]
  onOpen: (id: string) => void
}

const step =
  'flex size-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'

/** The month to open on: this one when it holds a mark, else the one of the earliest milestone, else this one. */
function firstMonth(milestones: Milestone[], today: Date): { year: number; month: number } {
  const here = { year: today.getFullYear(), month: today.getMonth() }
  const marked = milestones.some((milestone) => [milestone.starts_on, milestone.due_on].some((day) => day?.startsWith(`${here.year}-${String(here.month + 1).padStart(2, '0')}`)))
  if (marked) return here
  const earliest = milestones.map((milestone) => daysOf(milestone)?.from).filter((from): from is number => from !== undefined)
  if (earliest.length === 0) return here
  const first = new Date(Math.min(...earliest) * 86_400_000)
  return { year: first.getUTCFullYear(), month: first.getUTCMonth() }
}

/** A month (26.10): each milestone marked on the day it begins and the day it is due, a click to open its kanban. */
export function MilestoneCalendar({ milestones, cards, onOpen }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const [shown, setShown] = useState(() => firstMonth(milestones, new Date()))
  const weeks = monthWeeks(shown.year, shown.month)
  const move = (by: number) =>
    setShown(({ year, month }) => {
      const next = new Date(Date.UTC(year, month + by, 1))
      return { year: next.getUTCFullYear(), month: next.getUTCMonth() }
    })
  const title = new Date(Date.UTC(shown.year, shown.month, 1)).toLocaleDateString(i18n.language, { month: 'long', year: 'numeric', timeZone: 'UTC' })
  // 2024-01-01 is a Monday.
  const weekdays = Array.from({ length: 7 }, (_, n) => new Date(Date.UTC(2024, 0, 1 + n)).toLocaleDateString(i18n.language, { weekday: 'short', timeZone: 'UTC' }))
  const today = localDay()

  return (
    <div className="rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-3.5">
      <div className="mb-2.5 flex items-center gap-1">
        <button type="button" className={step} onClick={() => move(-1)} aria-label={t(key('previousMonth'))}>
          <Left size={14} />
        </button>
        <span className="min-w-[140px] text-center text-[13.5px] font-medium capitalize text-[var(--text-primary)]">{title}</span>
        <button type="button" className={step} onClick={() => move(1)} aria-label={t(key('nextMonth'))}>
          <Right size={14} />
        </button>
      </div>
      <div className="grid grid-cols-7 gap-1">
        {weekdays.map((name) => (
          <span key={name} className="px-1.5 pb-0.5 text-[11.5px] capitalize text-[var(--text-muted)]">
            {name}
          </span>
        ))}
        {weeks.flat().map((day, place) =>
          day === null ? (
            <span key={place} />
          ) : (
            <div
              key={day}
              className={`flex min-h-[64px] min-w-0 flex-col gap-0.5 rounded-md bg-[var(--surface-root)] p-1 text-[11.5px] ${day === today ? 'ring-1 ring-[var(--accent-primary)]' : ''}`}
            >
              <span className="px-0.5 text-[var(--text-muted)]">{Number(day.slice(8))}</span>
              {marksOn(milestones, day).map(({ milestone, kind }) => (
                <button
                  key={milestone.id}
                  type="button"
                  onClick={() => onOpen(milestone.id)}
                  aria-label={t(key(kind === 'due' ? 'dueMark' : kind === 'start' ? 'startMark' : 'bothMark'), { title: milestone.title })}
                  className={`block min-w-0 cursor-pointer truncate rounded border-0 px-1 py-0.5 text-left text-[11px] ${STATE_LOOK[stateOf(cards, milestone)].pill}`}
                >
                  {kind === 'due' ? '⚑ ' : '▸ '}
                  {milestone.title}
                </button>
              ))}
            </div>
          ),
        )}
      </div>
    </div>
  )
}

