import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { byColumn, COLUMNS, inMilestone, NO_MILESTONE, type Card, type Milestone } from '@renderer/lib/board'
import { BoardColumn } from './BoardColumn'
import { CardPanel } from './CardPanel'
import { MilestoneAdder } from './MilestoneAdder'
import { MilestoneHeader } from './MilestoneHeader'
import { MilestoneOverview } from './MilestoneOverview'
import { MilestonePanel } from './MilestonePanel'
import { useBoard } from './useBoard'

/**
 * The board of a project (26.2) on two levels: its milestones laid out over time (26.10), then the four columns of the
 * one opened (26.11), and the card or the milestone opened beside them.
 */
export function BoardTab({ projectId, onProblem }: { projectId: string; onProblem: (problem: string) => void }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const { cards, milestones, unread, add, change, move, remove, addMilestone, changeMilestone, removeMilestone } = useBoard(projectId, onProblem)
  // What is opened beside the board: a card or a milestone, never both.
  const [opened, setOpened] = useState<{ kind: 'card' | 'milestone'; id: string } | null>(null)
  const [chosen, setChosen] = useState<string | null>(null)
  const [dragged, setDragged] = useState<string | null>(null)
  // Which level is shown: the milestones, or the columns. Until the person chooses, the milestones when there are some.
  const [level, setLevel] = useState<'overview' | 'kanban' | null>(null)

  if (!cards) {
    return (
      <p className="m-0 flex-1 self-center text-center text-[13px] text-[var(--text-muted)]">
        {unread ? `${t(key('unread'))} ${unread}` : t(key('loading'))}
      </p>
    )
  }

  // A milestone removed meanwhile is no filter, and with milestones left the person is back at the first level.
  const filter = chosen === NO_MILESTONE || milestones.some((milestone) => milestone.id === chosen) ? chosen : null
  const shown = level === 'kanban' && filter === null && milestones.length > 0 ? 'overview' : (level ?? (milestones.length > 0 ? 'overview' : 'kanban'))
  const back = () => {
    setChosen(null)
    setOpened(null)
    setLevel('overview')
  }
  const columns = byColumn(inMilestone(cards, filter))
  const openId = opened?.kind === 'card' ? opened.id : null
  const open = cards.find((card) => card.id === openId)
  const openMilestone = milestones.find((milestone) => milestone.id === (opened?.kind === 'milestone' ? opened.id : null))
  const openable = milestones.find((milestone) => milestone.id === filter)
  const titles = filter === null ? Object.fromEntries(milestones.map((milestone) => [milestone.id, milestone.title])) : null
  const dropMilestone = async (milestone: Milestone) => {
    if (await confirmAction(t(key('confirmDeleteMilestone'), { title: milestone.title }))) await removeMilestone(milestone.id)
  }
  const drop = async (card: Card) => {
    if (await confirmAction(t(key('confirmDelete'), { title: card.title }))) await remove(card.id)
  }

  if (shown === 'overview') {
    return (
      <div className="flex min-h-0 min-w-0 flex-1 gap-3">
        <MilestoneOverview
          projectId={projectId}
          milestones={milestones}
          cards={cards}
          onOpen={(id) => {
            setChosen(id)
            setLevel('kanban')
          }}
          onEdit={(id) => setOpened({ kind: 'milestone', id })}
          onDelete={(milestone) => void dropMilestone(milestone)}
          onAdd={(title) => void addMilestone(title)}
        />
        {openMilestone && (
          <MilestonePanel
            key={openMilestone.id}
            milestone={openMilestone}
            cards={cards}
            onChange={(fields) => changeMilestone(openMilestone.id, fields)}
            onDelete={() => void dropMilestone(openMilestone)}
            onClose={() => setOpened(null)}
          />
        )}
      </div>
    )
  }

  return (
    <div className="flex min-h-0 min-w-0 flex-1 gap-3">
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
        {filter !== null ? (
          <MilestoneHeader
            milestone={openable ?? null}
            cards={cards}
            editing={openMilestone !== undefined && openMilestone.id === filter}
            onBack={back}
            onEdit={() => setOpened((held) => (held?.kind === 'milestone' && held.id === filter ? null : { kind: 'milestone', id: filter }))}
            onDelete={() => openable && void dropMilestone(openable)}
          />
        ) : (
          <div className="flex shrink-0 items-center gap-2">
            <MilestoneAdder onAdd={(title) => void addMilestone(title)} />
          </div>
        )}
        <div className="flex min-h-0 min-w-0 flex-1 gap-3 overflow-x-auto">
          {COLUMNS.map((column) => (
            <BoardColumn
              key={column}
              column={column}
              cards={columns[column]}
              milestoneTitles={titles}
              openId={openId}
              dragged={dragged}
              onDragged={setDragged}
              onOpen={(id) => setOpened((held) => (held?.kind === 'card' && held.id === id ? null : { kind: 'card', id }))}
              onAdd={(title) => void add(title, column, filter && filter !== NO_MILESTONE ? filter : undefined)}
              onMove={(id, to, place) => void move(id, to, place)}
              onDelete={(card) => void drop(card)}
            />
          ))}
        </div>
      </div>
      {open && (
        <CardPanel
          key={open.id}
          card={open}
          milestones={milestones}
          onChange={(fields) => change(open.id, fields)}
          onMove={(column) => void move(open.id, column)}
          onDelete={() => void drop(open)}
          onClose={() => setOpened(null)}
        />
      )}
      {openMilestone && (
        <MilestonePanel
          key={openMilestone.id}
          milestone={openMilestone}
          cards={cards}
          onChange={(fields) => changeMilestone(openMilestone.id, fields)}
          onDelete={() => void dropMilestone(openMilestone)}
          onClose={() => setOpened(null)}
        />
      )}
    </div>
  )
}
