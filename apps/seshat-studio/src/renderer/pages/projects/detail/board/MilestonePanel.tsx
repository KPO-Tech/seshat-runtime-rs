import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { CheckOne } from '@icon-park/react'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { progress, type Card, type Milestone } from '@renderer/lib/board'
import { Close, Delete } from '../../icons'

type Field = 'title' | 'text' | 'starts_on' | 'due_on'

type Props = {
  milestone: Milestone
  cards: Card[]
  /** Throws the host's refusal. */
  onChange: (fields: { title?: string; text?: string; reached?: boolean; starts_on?: string; due_on?: string }) => Promise<void>
  onDelete: () => void
  onClose: () => void
}

const input =
  'w-full min-w-0 rounded-md border border-[var(--border-soft)] bg-[var(--surface-root)] px-2.5 py-1.5 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]'
const label = 'm-0 text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]'
const icon =
  'flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]'

/**
 * A milestone opened beside the board (26.6): whether it is reached (the person's to say), its title and its text,
 * each saved when left, and how far its cards are. Drawn afresh for each milestone (keyed by it).
 */
export function MilestonePanel({ milestone, cards, onChange, onDelete, onClose }: Props) {
  const { t, i18n } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.board.${name}`
  const [drafts, setDrafts] = useState<Partial<Record<Field, string>>>({})
  const [refused, setRefused] = useState<Partial<Record<Field, string>>>({})
  // Escape leaves a field at once, before the page is drawn again: the leaving must not save what was given up.
  const givenUp = useRef(false)
  const value = (field: 'title' | 'text') => drafts[field] ?? milestone[field] ?? ''
  const write = (field: 'title' | 'text', text: string) => setDrafts((held) => ({ ...held, [field]: text }))
  const forget = (field: Field) => {
    setDrafts(({ [field]: _, ...rest }) => rest)
    setRefused(({ [field]: _, ...rest }) => rest)
  }
  const save = async (field: 'title' | 'text') => {
    if (givenUp.current) {
      givenUp.current = false
      return
    }
    const draft = drafts[field]
    if (draft === undefined || draft === (milestone[field] ?? '')) return forget(field)
    try {
      await onChange({ [field]: draft })
      forget(field)
    } catch (err) {
      setRefused((held) => ({ ...held, [field]: err instanceof Error ? err.message : String(err) }))
    }
  }
  const problem = (field: Field) => refused[field] && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{refused[field]}</p>
  const { done, all } = progress(cards, milestone.id)
  const reached = milestone.reached_at !== undefined
  const reachedOn = reached ? new Date((milestone.reached_at ?? 0) * 1000).toLocaleDateString(i18n.language, { dateStyle: 'medium' }) : ''

  return (
    <aside
      aria-label={milestone.title}
      onKeyDown={(event) => event.key === 'Escape' && !event.defaultPrevented && onClose()}
      className="flex w-[340px] shrink-0 flex-col overflow-hidden rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]"
    >
      <div className="flex shrink-0 items-center gap-1.5 border-b border-[var(--border-soft)] py-1.5 pl-2.5 pr-1.5">
        <button
          type="button"
          onClick={() => void onChange({ reached: !reached }).catch(() => undefined)}
          className="flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 text-[12.5px] font-semibold text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
        >
          <CheckOne size={13} className={reached ? 'text-[var(--accent-success)]' : 'text-[var(--text-muted)]'} />
          {reached ? t(key('reopen')) : t(key('markReached'))}
        </button>
        <span className="ml-auto flex">
          <Tooltip label={t(key('deleteMilestone'))} side="bottom">
            <button type="button" className={icon} onClick={onDelete} aria-label={t(key('deleteMilestone'))}>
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
          aria-label={t(key('milestoneTitle'))}
          onChange={(event) => write('title', event.target.value.replace(/\n/g, ' '))}
          onBlur={() => void save('title')}
          onKeyDown={(event) => {
            if (event.key === 'Enter') {
              event.preventDefault()
              event.currentTarget.blur()
            }
            if (event.key === 'Escape') {
              event.preventDefault()
              givenUp.current = true
              forget('title')
              event.currentTarget.blur()
            }
          }}
          className={`${input} resize-none border-transparent bg-transparent text-[15px] font-semibold`}
        />
        {problem('title')}
        <p className="m-0 text-[12px] text-[var(--text-muted)]">
          {all > 0 ? t(key('progress'), { done, all }) : t(key('noCards'))}
          {reached && ` · ${t(key('reachedOn'), { date: reachedOn })}`}
        </p>
        <div className="grid grid-cols-2 gap-2">
          {(['starts_on', 'due_on'] as const).map((field) => (
            <label key={field} className="flex min-w-0 flex-col gap-1.5">
              <span className={label}>{t(key(field === 'starts_on' ? 'startsOn' : 'dueOn'))}</span>
              <input
                type="date"
                value={milestone[field] ?? ''}
                aria-label={t(key(field === 'starts_on' ? 'startsOn' : 'dueOn'))}
                onChange={(event) => {
                  const day = event.target.value
                  setRefused(({ [field]: _, ...rest }) => rest)
                  onChange({ [field]: day }).catch((err) => setRefused((held) => ({ ...held, [field]: err instanceof Error ? err.message : String(err) })))
                }}
                className={input}
              />
            </label>
          ))}
        </div>
        {problem('starts_on')}
        {problem('due_on')}
        <div className="flex flex-col gap-1.5">
          <h3 className={label}>{t(key('text'))}</h3>
          <textarea
            rows={8}
            value={value('text')}
            placeholder={t(key('milestoneText'))}
            aria-label={t(key('text'))}
            onChange={(event) => write('text', event.target.value)}
            onBlur={() => void save('text')}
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
          {problem('text')}
        </div>
      </div>
    </aside>
  )
}
