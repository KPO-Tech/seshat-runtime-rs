import { useCallback, useEffect, useState } from 'react'
import { Download } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { ActionButton } from '../../settings/kit'
import { cancelOllamaPull, fetchOllamaPulls, startOllamaPull } from './localApi'
import type { OllamaPull as Pull } from './localTypes'
import { formatBytes } from './localUtils'

const SUGGESTIONS = ['qwen3:0.6b', 'gemma3:1b', 'llama3.2:1b', 'nomic-embed-text', 'embeddinggemma']

/** Downloads a model into Ollama by name, with its progress. What it fetches shows in the list when it is done. */
export function OllamaPull({ onChanged }: { onChanged: () => void }) {
  const { t } = useTranslation('config')
  const [name, setName] = useState('')
  const [pulls, setPulls] = useState<Pull[]>([])
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      setPulls(await fetchOllamaPulls())
    } catch {
      // The list is not essential: the next ask will do.
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  const running = pulls.some((p) => p.state === 'running')
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => void load(), 1200)
    return () => window.clearInterval(timer)
  }, [running, load])

  // When one ends, the list of models has something new.
  const finished = pulls.filter((p) => p.state === 'done').length
  useEffect(() => {
    if (finished > 0) onChanged()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [finished])

  async function pull(model: string) {
    const wanted = model.trim()
    if (!wanted) return
    setError(null)
    try {
      await startOllamaPull(wanted)
      setName('')
      await load()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('local.pull.failed'))
    }
  }

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-3 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <form
        className="flex items-center gap-2"
        onSubmit={(event) => {
          event.preventDefault()
          void pull(name)
        }}
      >
        <input
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder={t('local.pull.placeholder')}
          aria-label={t('local.pull.title')}
          className="h-9 min-w-0 flex-1 rounded-md border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 font-mono text-[13px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-muted)] focus:border-[var(--accent-primary)]"
        />
        <ActionButton type="submit" tone="primary" disabled={!name.trim()}>
          <span className="flex items-center gap-1.5 whitespace-nowrap">
            <Download size={14} fill="currentColor" />
            {t('local.pull.pull')}
          </span>
        </ActionButton>
      </form>
      <div className="flex flex-wrap items-center gap-2 text-[12px] text-[var(--text-muted)]">
        {t('local.hub.try')}
        {SUGGESTIONS.map((suggestion) => (
          <button key={suggestion} type="button" onClick={() => setName(suggestion)} className="rounded-full border border-[var(--border-soft)] bg-transparent px-2.5 py-0.5 text-[12px] text-[var(--text-secondary)] hover:border-[var(--accent-primary)]/50">
            {suggestion}
          </button>
        ))}
      </div>
      {error && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{error}</p>}
      {pulls.length > 0 && (
        <ul className="m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-2 p-0">
          {[...pulls].reverse().map((item) => {
            const percent = item.total > 0 ? (item.completed / item.total) * 100 : 0
            return (
              <li key={item.name} className="grid grid-cols-[minmax(0,1fr)] gap-1.5">
                <div className="flex items-center justify-between gap-3 text-[12.5px]">
                  <span className="min-w-0 truncate font-mono text-[var(--text-primary)]">{item.name}</span>
                  <span className="flex shrink-0 items-center gap-2 text-[var(--text-muted)]">
                    {item.state === 'running' && `${item.status.startsWith('pulling ') && item.total > 0 ? `${formatBytes(item.completed)} / ${formatBytes(item.total)}` : item.status}`}
                    {item.state === 'done' && t('local.pull.done')}
                    {item.state === 'cancelled' && t('local.pull.cancelled')}
                    {item.state === 'failed' && <span className="text-[var(--accent-danger)]">{item.error ?? t('local.pull.failed')}</span>}
                    {item.state === 'running' && (
                      <ActionButton type="button" onClick={() => void cancelOllamaPull(item.name).then(load)}>
                        {t('local.install.cancel')}
                      </ActionButton>
                    )}
                  </span>
                </div>
                {item.state === 'running' && (
                  <div className="h-1.5 overflow-hidden rounded-full bg-[var(--border-soft)]">
                    <div className="h-full rounded-full bg-[var(--accent-primary)] transition-[width] duration-500" style={{ width: `${Math.max(2, percent)}%` }} />
                  </div>
                )}
              </li>
            )
          })}
        </ul>
      )}
    </div>
  )
}
