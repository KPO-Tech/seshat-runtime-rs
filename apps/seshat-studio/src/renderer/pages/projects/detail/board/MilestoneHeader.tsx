import { useTranslation } from 'react-i18next'
import { Delete, Edit, Left } from '@icon-park/react'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { addedByAgent, progress, stateOf, type Card, type Milestone } from '@renderer/lib/board'
import { AgentMark } from './AgentMark'
import { formatSpan, STATE_LOOK } from './milestoneLook'

type Props = {
  /** The milestone whose kanban is shown; none for the cards that have no milestone. */
  milestone: Milestone | null
  cards: Card[]
  /** The milestone open beside the board. */
  editing: boolean
  onBack: () => void
  onEdit: () => void
  onDelete: () => void
}

const icon =
  'flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'

/**
 * What sits above the columns of one milestone (26.11): a way back to the milestones, its title, its state, how far
 * it is and its days, and the button that opens it beside the board.
 */
export function MilestoneHeader({ milestone, cards, editing, onBack, onEdit, onDelete }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const mine = milestone ? progress(cards, milestone.id) : { done: 0, all: cards.filter((card) => !card.milestone).length }
  const state = milestone ? stateOf(cards, milestone) : null
  const days = milestone ? formatSpan(milestone.starts_on, milestone.due_on, i18n.language) : ''
  const facts = [milestone ? (mine.all > 0 ? t(key('progress'), { done: mine.done, all: mine.all }) : t(key('noCards'))) : t(key('cardsCount'), { count: mine.all }), days]
    .filter(Boolean)
    .join(' · ')

  return (
    <div className="flex shrink-0 flex-wrap items-center gap-2">
      <Tooltip label={t(key('backToBoard'))} side="bottom">
        <button type="button" onClick={onBack} aria-label={t(key('backToBoard'))} className={icon}>
          <Left size={15} />
        </button>
      </Tooltip>
      <h2 className="m-0 min-w-0 truncate text-[15px] font-medium text-[var(--text-primary)]">{milestone ? milestone.title : t(key('noMilestoneGroup'))}</h2>
      {milestone && addedByAgent(milestone) && <AgentMark size={14} />}
      {state && <span className={`rounded-md px-2 py-0.5 text-[11.5px] ${STATE_LOOK[state].pill}`}>{t(key(STATE_LOOK[state].word))}</span>}
      <span className="text-[12.5px] text-[var(--text-muted)]">{facts}</span>
      {milestone && (
        <Tooltip label={t(key('editMilestone'))} side="bottom">
          <button
            type="button"
            onClick={onEdit}
            aria-label={t(key('editMilestone'))}
            aria-pressed={editing}
            className={`${icon} ${editing ? 'text-[var(--accent-primary)]' : ''}`}
          >
            <Edit size={13} />
          </button>
        </Tooltip>
      )}
      {milestone && (
        <Tooltip label={t(key('deleteMilestone'))} side="bottom">
          <button type="button" onClick={onDelete} aria-label={t(key('deleteMilestone'))} className={icon}>
            <Delete size={13} />
          </button>
        </Tooltip>
      )}
    </div>
  )
}
