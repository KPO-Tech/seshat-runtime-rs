import { useTranslation } from 'react-i18next'
import { addedByAgent, progress, stateOf, NO_MILESTONE, type Card, type Milestone } from '@renderer/lib/board'
import { AgentMark } from './AgentMark'
import { MilestoneMenu } from './MilestoneMenu'
import { formatSpan, STATE_LOOK } from './milestoneLook'

type Props = {
  milestones: Milestone[]
  cards: Card[]
  onOpen: (id: string) => void
  onEdit: (id: string) => void
  onDelete: (milestone: Milestone) => void
}

const tile =
  'flex h-full min-w-0 cursor-pointer flex-col items-start gap-1 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-3.5 text-left text-[var(--text-primary)] transition-colors hover:border-[var(--text-muted)]'

/** One tile for each milestone (26.10): its state, its title, how far it is and its days; a click opens its kanban. */
export function MilestoneCards({ milestones, cards, onOpen, onEdit, onDelete }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const loose = cards.filter((card) => !card.milestone)

  return (
    <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-3">
      {milestones.map((milestone) => {
        const { done, all } = progress(cards, milestone.id)
        const state = stateOf(cards, milestone)
        const days = formatSpan(milestone.starts_on, milestone.due_on, i18n.language)
        return (
          <div key={milestone.id} className="group relative flex min-w-0 flex-col">
          <button type="button" onClick={() => onOpen(milestone.id)} className={tile}>
            <span className="flex items-center gap-1.5">
              <span className={`rounded-md px-2 py-0.5 text-[11.5px] ${STATE_LOOK[state].pill}`}>{t(key(STATE_LOOK[state].word))}</span>
              {addedByAgent(milestone) && <AgentMark />}
            </span>
            <span className="mt-1 w-full text-[14px] font-medium leading-snug">{milestone.title}</span>
            <span className="text-[12px] text-[var(--text-muted)]">{all > 0 ? t(key('progress'), { done, all }) : t(key('noCards'))}</span>
            {all > 0 && (
              <span aria-hidden className="h-1 w-full overflow-hidden rounded-full bg-[var(--surface-hover)]">
                <span className="block h-full bg-[var(--accent-primary)]" style={{ width: `${Math.round((100 * done) / all)}%` }} />
              </span>
            )}
            <span className="text-[12px] text-[var(--text-muted)]">{days || t(key('noDay'))}</span>
          </button>
          <div className="absolute right-2 top-2 opacity-0 focus-within:opacity-100 group-hover:opacity-100">
            <MilestoneMenu onEdit={() => onEdit(milestone.id)} onDelete={() => onDelete(milestone)} />
          </div>
          </div>
        )
      })}
      {loose.length > 0 && (
        <button type="button" onClick={() => onOpen(NO_MILESTONE)} className={tile}>
          <span className="w-full text-[14px] font-medium leading-snug">{t(key('noMilestoneGroup'))}</span>
          <span className="text-[12px] text-[var(--text-muted)]">{t(key('cardsCount'), { count: loose.length })}</span>
        </button>
      )}
    </div>
  )
}
