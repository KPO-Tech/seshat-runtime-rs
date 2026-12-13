import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowRightUp, Down } from '@icon-park/react'
import { Dropdown } from '@renderer/components/ui/Dropdown'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { COLUMNS, type Card, type Column, type Milestone } from '@renderer/lib/board'
import { openExternal } from '@renderer/native'
import { Close, Delete } from '../../icons'
import { COLUMN_DOTS } from './columnDots'

type Field = 'title' | 'text' | 'link'

type Props = {
  card: Card
  milestones: Milestone[]
  /** Throws the host's refusal. */
  onChange: (fields: Partial<Record<Field | 'milestone', string>>) => Promise<void>
  onMove: (column: Column) => void
  onDelete: () => void
  onClose: () => void
}

const input =
  'w-full min-w-0 rounded-md border border-[var(--border-soft)] bg-[var(--surface-root)] px-2.5 py-1.5 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]'
const label = 'm-0 text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]'
const icon =
  'flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'

/**
 * A card opened beside the board: its title, its column, its milestone, its text and its link, each saved when left; then its moves.
 * Drawn afresh for each card (keyed by it).
 */
export function CardPanel({ card, milestones, onChange, onMove, onDelete, onClose }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  // What is being written in a field, until it is saved: else the field shows the card as the host has it.
  const [drafts, setDrafts] = useState<Partial<Record<Field, string>>>({})
  const [refused, setRefused] = useState<Partial<Record<Field, string>>>({})
  const [writingText, setWritingText] = useState(false)
  // Escape leaves the text at once, before the page is drawn again: the leaving must not save what was just given up.
  const givenUp = useRef(false)
  const value = (field: Field) => drafts[field] ?? card[field] ?? ''
  const write = (field: Field, text: string) => setDrafts((held) => ({ ...held, [field]: text }))
  const forget = (field: Field) => {
    setDrafts(({ [field]: _, ...rest }) => rest)
    setRefused(({ [field]: _, ...rest }) => rest)
  }

  const save = async (field: Field) => {
    const draft = drafts[field]
    if (draft === undefined || draft === (card[field] ?? '')) return forget(field)
    try {
      await onChange({ [field]: draft })
      forget(field)
    } catch (err) {
      // What was written stays, with why it was refused.
      setRefused((held) => ({ ...held, [field]: err instanceof Error ? err.message : String(err) }))
    }
  }
  const problem = (field: Field) => refused[field] && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{refused[field]}</p>
  const when = (at: number) => new Date(at * 1000).toLocaleString(i18n.language, { dateStyle: 'medium', timeStyle: 'short' })

  return (
    <aside
      aria-label={card.title}
      onKeyDown={(event) => event.key === 'Escape' && !event.defaultPrevented && onClose()}
      className="flex w-[340px] shrink-0 flex-col overflow-hidden rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]"
    >
      <div className="flex shrink-0 items-center gap-1.5 border-b border-[var(--border-soft)] py-1.5 pl-2.5 pr-1.5">
        <Dropdown
          align="left"
          label={t(key('column'))}
          items={COLUMNS.map((column) => ({
            id: column,
            label: t(key(column)),
            checked: column === card.column,
            onSelect: () => column !== card.column && onMove(column),
          }))}
          trigger={({ open, toggle }) => (
            <button
              type="button"
              onClick={toggle}
              aria-expanded={open}
              aria-label={`${t(key('column'))} : ${t(key(card.column))}`}
              className="flex h-7 cursor-pointer items-center gap-2 rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 text-[12.5px] font-semibold text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
            >
              <span aria-hidden className={`size-2 rounded-full ${COLUMN_DOTS[card.column]}`} />
              {t(key(card.column))}
              <Down size={12} />
            </button>
          )}
        />
        <span className="ml-auto flex">
          <Tooltip label={t(key('delete'))} side="bottom">
            <button type="button" className={icon} onClick={onDelete} aria-label={t(key('delete'))}>
              <Delete size={14} />
            </button>
          </Tooltip>
          <Tooltip label={t(key('close'))} side="bottom">
            <button type="button" className={icon} onClick={onClose} aria-label={t(key('close'))}>
              <Close size={14} />
            </button>
          </Tooltip>
        </span>
      </div>
      <div className="no-scrollbar flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3">
        <textarea
          rows={2}
          value={value('title')}
          aria-label={t(key('cardTitle'))}
          onChange={(event) => write('title', event.target.value.replace(/\n/g, ' '))}
          onBlur={() => void save('title')}
          onKeyDown={(event) => {
            if (event.key === 'Enter') {
              event.preventDefault()
              event.currentTarget.blur()
            }
            if (event.key === 'Escape') {
              event.preventDefault()
              forget('title')
            }
          }}
          className={`${input} resize-none border-transparent bg-transparent text-[15px] font-semibold`}
        />
        {problem('title')}

        {(milestones.length > 0 || card.milestone) && (
          <div className="flex flex-col gap-1.5">
            <h3 className={label}>{t(key('milestone'))}</h3>
            <Dropdown
              align="left"
              label={t(key('milestone'))}
              items={[
                { id: '', label: t(key('noMilestone')), checked: !card.milestone, onSelect: () => card.milestone && void onChange({ milestone: '' }) },
                ...milestones.map((milestone) => ({
                  id: milestone.id,
                  label: milestone.title,
                  checked: milestone.id === card.milestone,
                  onSelect: () => milestone.id !== card.milestone && void onChange({ milestone: milestone.id }),
                })),
              ]}
              trigger={({ open, toggle }) => (
                <button
                  type="button"
                  onClick={toggle}
                  aria-expanded={open}
                  className="flex h-8 w-full min-w-0 cursor-pointer items-center justify-between gap-2 rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 text-[13px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
                >
                  <span className="truncate">{milestones.find((milestone) => milestone.id === card.milestone)?.title ?? t(key('noMilestone'))}</span>
                  <Down size={12} />
                </button>
              )}
            />
          </div>
        )}

        <div className="flex flex-col gap-1.5">
          <h3 className={label}>{t(key('text'))}</h3>
          {writingText || drafts.text !== undefined || !card.text ? (
            <textarea
              autoFocus={writingText}
              rows={8}
              value={value('text')}
              placeholder={t(key('textHint'))}
              aria-label={t(key('text'))}
              onChange={(event) => write('text', event.target.value)}
              onFocus={() => setWritingText(true)}
              onBlur={() => {
                setWritingText(false)
                if (givenUp.current) givenUp.current = false
                else void save('text')
              }}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  event.preventDefault()
                  givenUp.current = true
                  forget('text')
                  event.currentTarget.blur()
                }
              }}
              className={`${input} resize-y leading-[1.55]`}
            />
          ) : (
            // Read as it is written, a click to change it. Its links open as links, not as a way to edit.
            <div
              role="button"
              tabIndex={0}
              onClick={(event) => !(event.target as HTMLElement).closest('a,button') && setWritingText(true)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' && event.target === event.currentTarget) {
                  event.preventDefault()
                  setWritingText(true)
                }
              }}
              className="cursor-text rounded-md border border-transparent px-2.5 py-1.5 text-[13px] hover:border-[var(--border-soft)]"
            >
              <MarkdownView untrusted>{card.text}</MarkdownView>
            </div>
          )}
          {problem('text')}
        </div>

        <div className="flex flex-col gap-1.5">
          <h3 className={label}>{t(key('link'))}</h3>
          <div className="flex items-center gap-1">
            <input
              value={value('link')}
              placeholder="https://"
              aria-label={t(key('link'))}
              onChange={(event) => write('link', event.target.value)}
              onBlur={() => void save('link')}
              onKeyDown={(event) => {
                if (event.key === 'Enter') event.currentTarget.blur()
                if (event.key === 'Escape') {
                  event.preventDefault()
                  forget('link')
                }
              }}
              className={input}
            />
            {card.link && (
              <Tooltip label={t(key('openLink'))} side="bottom">
                <button type="button" className={icon} onClick={() => openExternal(card.link!)} aria-label={t(key('openLink'))}>
                  <ArrowRightUp size={14} />
                </button>
              </Tooltip>
            )}
          </div>
          {problem('link')}
        </div>

        <div className="flex flex-col gap-1.5">
          <h3 className={label}>{t(key('history'))}</h3>
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {[...card.moves].reverse().map((move, index) => (
              <li key={`${move.at}:${index}`} className="text-[12px] leading-[1.45] text-[var(--text-muted)]">
                <span className="text-[var(--text-primary)]">
                  {move.from
                    ? t(key(move.by === 'agent' ? 'movedByAgent' : 'movedByYou'), { from: t(key(move.from)), to: t(key(move.to)) })
                    : t(key(move.by === 'agent' ? 'addedByAgent' : 'addedByYou'), { to: t(key(move.to)) })}
                </span>
                <span className="block text-[11px]">{when(move.at)}</span>
              </li>
            ))}
          </ul>
        </div>
      </div>
    </aside>
  )
}
