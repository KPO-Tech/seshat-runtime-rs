import { useTranslation } from 'react-i18next'
import { addedByAgent, barPlace, dayIndex, monthStarts, progress, stateOf, timelineSpan, type Card, type Milestone } from '@renderer/lib/board'
import { AgentMark } from './AgentMark'
import { formatSpan, localDay, STATE_LOOK } from './milestoneLook'

type Props = {
  /** The milestones that have a day, the earliest first. */
  milestones: Milestone[]
  cards: Card[]
  onOpen: (id: string) => void
}

/** The milestones as bars over whole months (26.10): each from its first day to its last, a click to open its kanban. */
export function MilestoneTimeline({ milestones, cards, onOpen }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const span = timelineSpan(milestones)
  if (!span) return <p className="m-0 text-[13px] text-[var(--text-muted)]">{t(key('noDates'))}</p>
  const months = monthStarts(span)
  const total = span.to - span.from + 1
  const today = dayIndex(localDay())
  const todayLeft = today !== null && today >= span.from && today <= span.to ? ((today - span.from) / total) * 100 : null

  return (
    <div className="overflow-x-auto rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]">
      <div className="min-w-[640px] px-4 py-3">
        <div className="grid grid-cols-[200px_1fr] pb-1.5">
          <span />
          <div className="relative h-4">
            {months.map((month) => (
              <span key={month.index} style={{ left: `${month.left}%` }} className="absolute top-0 text-[11.5px] text-[var(--text-muted)]">
                {new Date(month.index * 86_400_000).toLocaleDateString(i18n.language, { month: 'short', year: 'numeric', timeZone: 'UTC' })}
              </span>
            ))}
          </div>
        </div>
        {milestones.map((milestone) => {
          const place = barPlace(milestone, span)
          const { done, all } = progress(cards, milestone.id)
          const state = stateOf(cards, milestone)
          const days = formatSpan(milestone.starts_on, milestone.due_on, i18n.language)
          return (
            <div key={milestone.id} className="grid h-12 grid-cols-[200px_1fr] items-center border-t border-[var(--border-soft)]">
              <button
                type="button"
                onClick={() => onOpen(milestone.id)}
                className="flex min-w-0 cursor-pointer flex-col items-start border-0 bg-transparent p-0 pr-3 text-left"
              >
                <span className="flex w-full items-center gap-1.5">
                  {addedByAgent(milestone) && <AgentMark />}
                  <span className="min-w-0 truncate text-[13px] text-[var(--text-primary)]">{milestone.title}</span>
                </span>
                <span className="w-full truncate text-[11.5px] text-[var(--text-muted)]">{days}</span>
              </button>
              <div className="relative h-full">
                {months.map((month) => (
                  <span key={month.index} style={{ left: `${month.left}%` }} className="absolute inset-y-0 w-px bg-[var(--border-soft)] opacity-60" />
                ))}
                {todayLeft !== null && <span aria-hidden style={{ left: `${todayLeft}%` }} className="absolute inset-y-0 w-px bg-[var(--accent-primary)] opacity-60" />}
                {place && (
                  <button
                    type="button"
                    onClick={() => onOpen(milestone.id)}
                    aria-label={`${milestone.title}: ${t(key(STATE_LOOK[state].word))}, ${days}`}
                    style={{ left: `${place.left}%`, width: `${place.width}%` }}
                    className={`absolute top-3 flex h-6 min-w-[28px] cursor-pointer items-center overflow-hidden whitespace-nowrap rounded-md border px-2 text-[11.5px] tabular-nums ${STATE_LOOK[state].bar}`}
                  >
                    {all > 0 ? `${done}/${all}` : ''}
                  </button>
                )}
              </div>
            </div>
          )
        })}
      </div>
    </div>
  )
}
