import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ActionButton } from '../../settings/kit'
import { cancelDownload, fetchDownloads, fetchImports, importIntoOllama, startServer } from './localApi'
import type { DownloadState, LlamaServer, ModelDownload, OllamaImport } from './localTypes'
import { formatBytes, splitRepo } from './localUtils'

const STATE_CLASS: Record<DownloadState, string> = {
  running: 'bg-[var(--accent-primary)]/12 text-[var(--accent-text)]',
  done: 'bg-[var(--accent-success)]/12 text-[var(--accent-success)]',
  failed: 'bg-[var(--surface-muted)] text-[var(--accent-danger)]',
  cancelled: 'bg-[var(--surface-muted)] text-[var(--text-muted)]'
}

function eta(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return ''
  if (seconds < 90) return `${Math.round(seconds)} s`
  if (seconds < 5400) return `${Math.round(seconds / 60)} min`
  return `${(seconds / 3600).toFixed(1)} h`
}

type Props = {
  /** The server this app started, so a card can say it is the one running. */
  server: LlamaServer | null
  /** Called after something changed what the engines hold. */
  onChanged: () => void
}

/** The downloads of this session of the host, with what to do with a finished one: use it in Ollama or in llama.cpp. */
export function DownloadsCard({ server, onChanged }: Props) {
  const { t } = useTranslation('config')
  const [items, setItems] = useState<ModelDownload[]>([])
  const [imports, setImports] = useState<OllamaImport[]>([])
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [speeds, setSpeeds] = useState<Record<string, number>>({})
  const last = useRef<Record<string, { bytes: number; at: number }>>({})

  useEffect(() => {
    let alive = true
    let timer: number | undefined
    async function tick() {
      let busy = false
      try {
        const [next, imported] = await Promise.all([fetchDownloads(), fetchImports()])
        if (!alive) return
        const now = Date.now()
        const rates: Record<string, number> = {}
        for (const item of next) {
          const before = last.current[item.id]
          if (item.state === 'running' && before && now > before.at) {
            const rate = ((item.downloaded - before.bytes) / (now - before.at)) * 1000
            rates[item.id] = rate > 0 ? rate : 0
          }
          last.current[item.id] = { bytes: item.downloaded, at: now }
        }
        setSpeeds(rates)
        setItems(next)
        setImports((previous) => {
          if (previous.some((p) => p.state === 'running') && imported.every((i) => i.state !== 'running')) onChanged()
          return imported
        })
        busy = next.some((d) => d.state === 'running') || imported.some((i) => i.state === 'running')
      } catch {
        // Try again later: the host may be restarting.
      }
      if (alive) timer = window.setTimeout(() => void tick(), busy ? 1000 : 4000)
    }
    void tick()
    return () => {
      alive = false
      if (timer) window.clearTimeout(timer)
    }
  }, [onChanged])

  async function act(id: string, work: () => Promise<unknown>) {
    setErrors((current) => ({ ...current, [id]: '' }))
    try {
      await work()
      setImports(await fetchImports())
      onChanged()
    } catch (err) {
      setErrors((current) => ({ ...current, [id]: err instanceof Error ? err.message : t('local.downloads.failed') }))
    }
  }

  if (items.length === 0) {
    return <p className="m-0 rounded-2xl border border-dashed border-[var(--border-soft)] px-4 py-6 text-center text-[13px] text-[var(--text-muted)]">{t('local.downloads.none')}</p>
  }

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-3">
      {[...items].reverse().map((item) => {
        const percent = item.total > 0 ? (item.downloaded / item.total) * 100 : 0
        const rate = speeds[item.id] ?? 0
        const mine = imports.find((i) => i.id === item.id)
        const serving = server?.running && item.path != null && server.model === item.path
        return (
          <article key={item.id} className="rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
            <div className="flex items-start justify-between gap-3">
              <div className="min-w-0">
                <div className="truncate text-[11px] font-medium text-[var(--text-muted)]">{splitRepo(item.repo).owner}</div>
                <h3 className="m-0 truncate text-[14px] font-semibold text-[var(--text-primary)]">
                  {splitRepo(item.repo).name} <span className="font-medium text-[var(--text-muted)]">{item.quantisation}</span>
                </h3>
              </div>
              <span className={`shrink-0 rounded-full px-2.5 py-1 text-[11px] font-semibold ${STATE_CLASS[item.state]}`}>{t(`local.downloads.state.${item.state}`)}</span>
            </div>

            {item.state !== 'done' && (
              <div className="mt-3">
                <div className="h-2 overflow-hidden rounded-full bg-[var(--border-soft)]">
                  <div className="h-full rounded-full bg-[var(--accent-primary)] transition-[width] duration-500" style={{ width: `${Math.max(1, Math.min(100, percent))}%` }} />
                </div>
                <div className="mt-1.5 flex items-center justify-between gap-3 text-[12px] text-[var(--text-muted)]">
                  <span>
                    {formatBytes(item.downloaded)} / {formatBytes(item.total)} · {Math.round(percent)}%
                  </span>
                  {item.state === 'running' && rate > 0 && (
                    <span>
                      {formatBytes(rate)}/s {eta((item.total - item.downloaded) / rate) && `· ${eta((item.total - item.downloaded) / rate)}`}
                    </span>
                  )}
                </div>
              </div>
            )}
            {item.state === 'failed' && item.error && <p className="m-0 mt-2 text-[12px] text-[var(--accent-danger)]">{item.error}</p>}

            <div className="mt-3 flex flex-wrap items-center gap-2">
              {item.state === 'running' && (
                <ActionButton type="button" onClick={() => void cancelDownload(item.id).then(() => fetchDownloads().then(setItems))}>
                  {t('local.downloads.cancel')}
                </ActionButton>
              )}
              {item.state === 'done' && (
                <>
                  <ActionButton type="button" tone="primary" disabled={item.parts > 1 || mine?.state === 'running' || mine?.state === 'done'} onClick={() => void act(item.id, () => importIntoOllama(item.id))}>
                    {mine?.state === 'running' ? t('local.downloads.importing') : mine?.state === 'done' ? t('local.downloads.imported') : t('local.downloads.useOllama')}
                  </ActionButton>
                  <ActionButton type="button" disabled={serving} onClick={() => void act(item.id, () => startServer(item.id))}>
                    {serving ? t('local.downloads.serving') : t('local.downloads.useLlama')}
                  </ActionButton>
                  {item.parts > 1 && <span className="text-[11px] text-[var(--text-faint)]">{t('local.downloads.severalParts')}</span>}
                </>
              )}
              {mine?.state === 'done' && <span className="text-[12px] text-[var(--text-muted)]">{t('local.downloads.importedAs', { name: mine.name })}</span>}
              {mine?.state === 'running' && <span className="text-[12px] text-[var(--text-muted)]">{mine.status}</span>}
            </div>
            {(errors[item.id] || mine?.error) && <p className="m-0 mt-2 text-[12px] text-[var(--accent-danger)]">{errors[item.id] || mine?.error}</p>}
            {item.state === 'done' && item.path && <p className="m-0 mt-2 truncate text-[11px] text-[var(--text-faint)]">{item.path}</p>}
          </article>
        )
      })}
    </div>
  )
}
