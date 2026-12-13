import { useState, type DragEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { placeAt, type Card, type Column } from '@renderer/lib/board'
import { Plus } from '../../icons'
import { BoardCard } from './BoardCard'
import { COLUMN_DOTS } from './columnDots'

type Props = {
  column: Column
  cards: Card[]
  /** The title of each milestone, to name a card's; none while one milestone is chosen, which says it already. */
  milestoneTitles: Record<string, string> | null
  openId: string | null
  dragged: string | null
  onDragged: (id: string | null) => void
  onOpen: (id: string) => void
  onAdd: (title: string) => void
  onMove: (id: string, column: Column, place?: number) => void
  onDelete: (card: Card) => void
}

/** One column: its name, how many cards it holds, a "+" to write a new one at its bottom, and the cards, which take a drop. */
export function BoardColumn({ column, cards, milestoneTitles, openId, dragged, onDragged, onOpen, onAdd, onMove, onDelete }: Props) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const [writing, setWriting] = useState(false)
  const [title, setTitle] = useState('')
  // Where the dragged card would go, while it is over this column.
  const [over, setOver] = useState<number | null>(null)
  const others = cards.filter((card) => card.id !== dragged)

  const placeUnder = (event: DragEvent<HTMLDivElement>) => {
    const middles = [...event.currentTarget.querySelectorAll<HTMLElement>('[data-card]')]
      .filter((element) => element.dataset.card !== dragged)
      .map((element) => {
        const box = element.getBoundingClientRect()
        return box.top + box.height / 2
      })
    return placeAt(middles, event.clientY)
  }

  const submit = () => {
    const wanted = title.trim()
    setTitle('')
    if (wanted) onAdd(wanted)
  }

  const line = <div aria-hidden className="h-0.5 shrink-0 rounded-full bg-[var(--accent-primary)]" />
  return (
    <section aria-label={t(key(column))} className="flex min-h-0 min-w-[190px] flex-1 flex-col rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]">
      <div className="flex shrink-0 items-center gap-2 border-b border-[var(--border-soft)] py-1.5 pl-3 pr-1.5">
        <span aria-hidden className={`size-2 shrink-0 rounded-full ${COLUMN_DOTS[column]}`} />
        <h2 className="m-0 truncate text-[13px] font-semibold text-[var(--text-primary)]">{t(key(column))}</h2>
        {cards.length > 0 && <span className="text-[11.5px] text-[var(--text-muted)]">{cards.length}</span>}
        <span className="ml-auto">
          <Tooltip label={t(key('addCard'))} side="bottom">
            <button
              type="button"
              onClick={() => setWriting(true)}
              aria-label={`${t(key('addCard'))} · ${t(key(column))}`}
              className="flex size-7 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
            >
              <Plus size={14} />
            </button>
          </Tooltip>
        </span>
      </div>
      <div
        className={`no-scrollbar flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-2 ${over !== null ? 'bg-[var(--surface-hover)]' : ''}`}
        onDragOver={(event) => {
          // Only a card of this board: a file or a text dragged over the page is none.
          if (!dragged) return
          event.preventDefault()
          event.dataTransfer.dropEffect = 'move'
          setOver(placeUnder(event))
        }}
        onDragLeave={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(null)
        }}
        onDrop={(event) => {
          if (!dragged) return
          event.preventDefault()
          const place = placeUnder(event)
          setOver(null)
          onDragged(null)
          onMove(dragged, column, place)
        }}
      >
        {cards.map((card, index) => {
          // The line sits above the card now at that place, the dragged one not counted.
          const before = dragged && card.id !== dragged && over === others.indexOf(card)
          return (
            <div key={card.id} className="flex shrink-0 flex-col gap-2">
              {before && line}
              <BoardCard
                card={card}
                milestone={card.milestone ? milestoneTitles?.[card.milestone] : undefined}
                place={index}
                count={cards.length}
                open={card.id === openId}
                dragged={card.id === dragged}
                onOpen={() => onOpen(card.id)}
                onMove={(to, place) => onMove(card.id, to, place)}
                onDelete={() => onDelete(card)}
                onDragStart={() => onDragged(card.id)}
                onDragEnd={() => {
                  onDragged(null)
                  setOver(null)
                }}
              />
            </div>
          )
        })}
        {dragged && over === others.length && line}
        {writing && (
          <textarea
            autoFocus
            rows={2}
            value={title}
            placeholder={t(key('cardTitle'))}
            aria-label={t(key('cardTitle'))}
            onChange={(event) => setTitle(event.target.value.replace(/\n/g, ' '))}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
                event.preventDefault()
                // Left open, for the next one.
                submit()
              }
              if (event.key === 'Escape') {
                setTitle('')
                setWriting(false)
              }
            }}
            onBlur={() => {
              submit()
              setWriting(false)
            }}
            className="w-full shrink-0 resize-none rounded-lg border border-[var(--accent-primary)] bg-[var(--surface-root)] px-3 py-2 text-[13px] text-[var(--text-primary)] outline-none"
          />
        )}
      </div>
    </section>
  )
}
