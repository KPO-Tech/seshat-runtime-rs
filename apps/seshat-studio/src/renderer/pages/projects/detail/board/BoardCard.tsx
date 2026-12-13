import { useTranslation } from 'react-i18next'
import { LinkOne } from '@icon-park/react'
import { Dropdown, type DropdownItem } from '@renderer/components/ui/Dropdown'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { addedByAgent, COLUMNS, excerpt, type Card, type Column } from '@renderer/lib/board'
import { Delete, MoreOne } from '../../icons'
import { AgentMark } from './AgentMark'

type Props = {
  card: Card
  /** The title of its milestone, when the board names it. */
  milestone?: string
  /** Its place in the column, and how many cards the column holds. */
  place: number
  count: number
  open: boolean
  dragged: boolean
  onOpen: () => void
  onMove: (column: Column, place?: number) => void
  onDelete: () => void
  onDragStart: () => void
  onDragEnd: () => void
}

/** A card in its column: its title and the start of its text; dragged, or moved from its menu with the keyboard. */
export function BoardCard({ card, milestone, place, count, open, dragged, onOpen, onMove, onDelete, onDragStart, onDragEnd }: Props) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const items: DropdownItem[] = [
    ...(place > 0 ? [{ id: 'up', label: t(key('moveUp')), onSelect: () => onMove(card.column, place - 1) }] : []),
    ...(place < count - 1 ? [{ id: 'down', label: t(key('moveDown')), onSelect: () => onMove(card.column, place + 1) }] : []),
    ...COLUMNS.filter((column) => column !== card.column).map((column) => ({
      id: column,
      label: t(key('moveTo'), { column: t(key(column)) }),
      onSelect: () => onMove(column),
    })),
    { id: 'delete', label: t(key('delete')), danger: true, icon: <Delete size={13} />, onSelect: onDelete },
  ]
  return (
    <div
      data-card={card.id}
      draggable
      onDragStart={(event) => {
        event.dataTransfer.effectAllowed = 'move'
        // Some engines start no drag without data.
        event.dataTransfer.setData('text/plain', card.title)
        onDragStart()
      }}
      onDragEnd={onDragEnd}
      className={`group relative rounded-lg border bg-[var(--surface-root)] transition-colors ${open ? 'border-[var(--accent-primary)]' : 'border-[var(--border-soft)] hover:border-[var(--border-strong)]'} ${dragged ? 'opacity-40' : ''}`}
    >
      <button type="button" onClick={onOpen} aria-pressed={open} className="block w-full cursor-pointer border-0 bg-transparent px-3 py-2.5 text-left">
        <span className="line-clamp-3 block pr-5 text-[13px] font-medium leading-[1.4] text-[var(--text-primary)]">{card.title}</span>
        {card.text && <span className="mt-1 line-clamp-2 block break-words text-[12px] leading-[1.45] text-[var(--text-muted)]">{excerpt(card.text)}</span>}
        {(card.link || milestone || addedByAgent(card)) && (
          <span className="mt-1.5 flex min-w-0 items-center gap-1.5">
            {addedByAgent(card) && <AgentMark />}
            {card.link && (
              <Tooltip label={card.link} side="bottom">
                <span className="inline-flex shrink-0 text-[var(--text-muted)]">
                  <LinkOne size={12} />
                </span>
              </Tooltip>
            )}
            {milestone && <span className="min-w-0 truncate rounded-full bg-[var(--surface-hover)] px-2 py-px text-[11px] text-[var(--text-muted)]">{milestone}</span>}
          </span>
        )}
      </button>
      <div className="absolute right-1 top-1.5 opacity-0 focus-within:opacity-100 group-hover:opacity-100">
        <Dropdown
          label={t(key('cardMenu'))}
          items={items}
          trigger={({ open: shown, toggle }) => (
            <button
              type="button"
              onClick={toggle}
              aria-expanded={shown}
              aria-label={t(key('cardMenu'))}
              className="flex size-6 cursor-pointer items-center justify-center rounded-md border-0 bg-[var(--surface-root)] text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
            >
              <MoreOne size={14} />
            </button>
          )}
        />
      </div>
    </div>
  )
}
