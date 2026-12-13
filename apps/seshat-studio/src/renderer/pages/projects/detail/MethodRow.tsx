import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'

type Method = { on: boolean; text: string }

/**
 * The method of working with the board (26.7): advice given to the agent in every conversation of the project, on until
 * the person turns it off. The text the agent receives can be read here.
 */
export function MethodRow({ projectId }: { projectId: string }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.projects.detail.method.${name}`
  const base = `/projects/${encodeURIComponent(projectId)}/board`
  const [method, setMethod] = useState<Method | null>(null)
  const [shown, setShown] = useState(false)
  const [refused, setRefused] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const answer = await api.get<{ method?: Method }>(base)
      if (answer.method) setMethod(answer.method)
    } catch {
      // the board's tab says why a board cannot be read
    }
  }, [base])

  useEffect(() => {
    setMethod(null)
    void load()
  }, [load])

  if (!method) return null
  const change = async (on: boolean) => {
    try {
      setMethod(await api.put<Method>(`${base}/method`, { on }))
      setRefused(null)
    } catch (err) {
      setRefused(err instanceof Error ? err.message : String(err))
    }
  }

  return (
    <section aria-label={t(key('title'))} className="rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <h2 className="m-0 text-[13px] font-semibold text-[var(--text-primary)]">{t(key('title'))}</h2>
          <p className="m-0 mt-0.5 text-[12px] leading-[1.5] text-[var(--text-muted)]">{t(key('hint'))}</p>
        </div>
        <span className="flex shrink-0 items-center gap-3">
          <button
            type="button"
            onClick={() => setShown(!shown)}
            className="cursor-pointer border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--accent-text)] hover:underline"
          >
            {shown ? t(key('hide')) : t(key('show'))}
          </button>
          <button
            type="button"
            role="switch"
            aria-checked={method.on}
            aria-label={t(key('title'))}
            onClick={() => void change(!method.on)}
            className={`flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-0 p-0.5 transition-colors ${method.on ? 'justify-end bg-[var(--accent-primary)]' : 'justify-start bg-[var(--surface-muted)]'}`}
          >
            <span className="size-4 rounded-full bg-white" />
          </button>
        </span>
      </div>
      {shown && (
        <div className="mt-3 text-[12.5px]">
          <MarkdownView untrusted>{method.text}</MarkdownView>
        </div>
      )}
      {refused && <p className="m-0 mt-2 text-[12px] text-[var(--accent-danger)]">{refused}</p>}
    </section>
  )
}
