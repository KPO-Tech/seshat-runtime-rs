import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { NO_MILESTONE, sortedByDay, stateOf, type Card, type Milestone } from '@renderer/lib/board'
import { MilestoneAdder } from './MilestoneAdder'
import { MilestoneCalendar } from './MilestoneCalendar'
import { MilestoneCards } from './MilestoneCards'
import { MilestoneTimeline } from './MilestoneTimeline'

const VIEWS = ['timeline', 'cards', 'calendar'] as const
type View = (typeof VIEWS)[number]

/** The view last chosen for a project, the timeline when none; a browser that keeps nothing keeps it for this visit only. */
function readView(projectId: string): View {
  try {
    const value = localStorage.getItem(`seshat.board.view.${projectId}`)
    return VIEWS.includes(value as View) ? (value as View) : 'timeline'
  } catch {
    return 'timeline'
  }
}

function saveView(projectId: string, view: View) {
  try {
    localStorage.setItem(`seshat.board.view.${projectId}`, view)
  } catch {
    // kept for this visit only
  }
}

type Props = {
  projectId: string
  milestones: Milestone[]
  cards: Card[]
  /** Opens the kanban of a milestone, or of the cards with none (`NO_MILESTONE`). */
  onOpen: (id: string) => void
  onEdit: (id: string) => void
  onDelete: (milestone: Milestone) => void
  onAdd: (title: string) => void
}

/**
 * The first level of a board (26.10): the milestones of the project in one of three views over the same days, a
 * timeline (the first), tiles, or a calendar. What has no day is kept in a zone of its own, so nothing is lost.
 */
export function MilestoneOverview({ projectId, milestones, cards, onOpen, onEdit, onDelete, onAdd }: Props) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const [view, setView] = useState(() => readView(projectId))
  const choose = (next: View) => {
    setView(next)
    saveView(projectId, next)
  }
  const { dated, undated } = sortedByDay(milestones)
  const loose = cards.filter((card) => !card.milestone).length
  const underway = milestones.filter((milestone) => stateOf(cards, milestone) === 'doing').length
  const words: Record<View, string> = { timeline: t(key('viewTimeline')), cards: t(key('viewCards')), calendar: t(key('viewCalendar')) }

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3 overflow-y-auto">
      <div className="flex shrink-0 flex-wrap items-center gap-2">
        <span className="text-[13px] text-[var(--text-muted)]">
          {milestones.length === 0 ? t(key('noMilestones')) : t(key('milestonesCount'), { count: milestones.length, underway })}
        </span>
        <MilestoneAdder onAdd={onAdd} />
        <div role="group" aria-label={t(key('views'))} className="ml-auto flex gap-0.5 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] p-0.5">
          {VIEWS.map((one) => (
            <button
              key={one}
              type="button"
              onClick={() => choose(one)}
              aria-pressed={view === one}
              className={`h-7 cursor-pointer rounded-md border-0 px-3 text-[12.5px] ${
                view === one ? 'bg-[var(--surface-hover)] text-[var(--text-primary)]' : 'bg-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'
              }`}
            >
              {words[one]}
            </button>
          ))}
        </div>
      </div>
      {view === 'cards' && <MilestoneCards milestones={[...dated, ...undated]} cards={cards} onOpen={onOpen} onEdit={onEdit} onDelete={onDelete} />}
      {view === 'timeline' && milestones.length > 0 && <MilestoneTimeline milestones={dated} cards={cards} onOpen={onOpen} />}
      {view === 'calendar' && milestones.length > 0 && <MilestoneCalendar milestones={dated} cards={cards} onOpen={onOpen} />}
      {view !== 'cards' && (undated.length > 0 || loose > 0) && (
        <section aria-label={t(key('noDayZone'))} className="flex flex-col gap-1.5">
          <h3 className="m-0 text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">{t(key('noDayZone'))}</h3>
          <div className="flex flex-wrap gap-1.5">
            {undated.map((milestone) => (
              <button
                key={milestone.id}
                type="button"
                onClick={() => onOpen(milestone.id)}
                className="inline-flex h-7 max-w-[260px] cursor-pointer items-center rounded-full border border-[var(--border-soft)] bg-transparent px-3 text-[12.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
              >
                <span className="truncate">{milestone.title}</span>
              </button>
            ))}
            {loose > 0 && (
              <button
                type="button"
                onClick={() => onOpen(NO_MILESTONE)}
                className="inline-flex h-7 cursor-pointer items-center rounded-full border border-dashed border-[var(--border-soft)] bg-transparent px-3 text-[12.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
              >
                {t(key('noMilestoneGroup'))}
              </button>
            )}
          </div>
        </section>
      )}
    </div>
  )
}
