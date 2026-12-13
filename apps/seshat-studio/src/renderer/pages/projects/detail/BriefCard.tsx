import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import type { Brief } from '@renderer/lib/board'
import { AgentMark } from './board/AgentMark'

const link = 'cursor-pointer border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--accent-text)] hover:underline'

/**
 * What the project is for (26.8), on its Overview above the input: the problem it answers, for whom, what is in and what
 * is out, how success is told. Read as Markdown, a click to write in it, saved when left; the agent reads it and writes it
 * too, and what it wrote can be taken back one step.
 */
export function BriefCard({ projectId }: { projectId: string }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.brief.${name}`
  const base = `/projects/${encodeURIComponent(projectId)}/board`
  const [brief, setBrief] = useState<Brief | null>(null)
  const [writing, setWriting] = useState(false)
  const [draft, setDraft] = useState('')
  const [refused, setRefused] = useState<string | null>(null)
  // Escape leaves the field at once, before the page is drawn again: the leaving must not save what was given up.
  const givenUp = useRef(false)
  // A reading answered after a later one was asked says nothing.
  const asked = useRef(0)

  const load = useCallback(async () => {
    const number = ++asked.current
    try {
      const answer = await api.get<{ brief?: Brief }>(base)
      if (number === asked.current) setBrief(answer.brief ?? { text: '' })
    } catch {
      // the card stays as it was: the board's tab says why a board cannot be read
    }
  }, [base])

  useEffect(() => {
    setBrief(null)
    void load()
    // What the agent wrote meanwhile shows when the window comes back.
    const again = () => void load()
    window.addEventListener('focus', again)
    return () => window.removeEventListener('focus', again)
  }, [load])

  const save = async () => {
    if (givenUp.current) {
      givenUp.current = false
      setWriting(false)
      return
    }
    setWriting(false)
    if (!brief || draft.trimEnd() === brief.text) return
    try {
      asked.current += 1
      setBrief(await api.put<Brief>(`${base}/brief`, { text: draft }))
      setRefused(null)
    } catch (err) {
      setRefused(err instanceof Error ? err.message : String(err))
    }
  }

  const restore = async () => {
    try {
      asked.current += 1
      setBrief(await api.post<Brief>(`${base}/brief/restore`))
      setRefused(null)
    } catch (err) {
      setRefused(err instanceof Error ? err.message : String(err))
    }
  }

  if (!brief) return null
  const empty = brief.text.trim() === ''
  const agentMade = brief.written_by === 'agent'
  const open = () => {
    setDraft(brief.text)
    setWriting(true)
  }

  return (
    <section aria-label={t(key('title'))} className="rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="mb-2 flex items-center justify-between gap-3">
        <h2 className="m-0 flex items-center gap-1.5 text-[13px] font-semibold text-[var(--text-primary)]">
          {t(key('title'))}
          {agentMade && <AgentMark />}
        </h2>
        <span className="flex items-center gap-3">
          {agentMade && brief.previous !== undefined && (
            <button type="button" onClick={() => void restore()} className={link}>
              {t(key('restore'))}
            </button>
          )}
          {!writing && (
            <button type="button" onClick={open} className={link}>
              {empty ? t(key('write')) : t(key('edit'))}
            </button>
          )}
        </span>
      </div>
      {writing ? (
        <textarea
          autoFocus
          rows={8}
          value={draft}
          placeholder={t(key('placeholder'))}
          aria-label={t(key('title'))}
          onChange={(event) => setDraft(event.target.value)}
          onBlur={() => void save()}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              event.preventDefault()
              givenUp.current = true
              event.currentTarget.blur()
            }
          }}
          className="w-full min-w-0 resize-y rounded-md border border-[var(--border-soft)] bg-[var(--surface-root)] px-2.5 py-1.5 text-[13px] leading-[1.55] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
        />
      ) : empty ? (
        <p className="m-0 text-[12.5px] leading-[1.6] text-[var(--text-muted)]">{t(key('empty'))}</p>
      ) : (
        // Its links open as links, not as a way to edit.
        <div
          role="button"
          tabIndex={0}
          onClick={(event) => !(event.target as HTMLElement).closest('a,button') && open()}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && event.target === event.currentTarget) {
              event.preventDefault()
              open()
            }
          }}
          className="cursor-text rounded-md text-[13px]"
        >
          <MarkdownView untrusted>{brief.text}</MarkdownView>
        </div>
      )}
      {refused && <p className="m-0 mt-2 text-[12px] text-[var(--accent-danger)]">{refused}</p>}
    </section>
  )
}
