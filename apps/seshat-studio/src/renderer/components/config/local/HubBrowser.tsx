import { useState } from 'react'
import { Download, Search } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { ActionButton, Notice } from '../../settings/kit'
import { fetchVariants, searchHub, startDownload } from './localApi'
import type { Gpu, HubRepo, HubVariant } from './localTypes'
import { formatBytes, formatCount, splitRepo, verdictOf, type Verdict } from './localUtils'

const SUGGESTIONS = ['gemma 3', 'qwen3', 'llama 3.2', 'mistral', 'phi 4', 'smollm2']

const VERDICT_STYLE: Record<Verdict, string> = {
  gpu: 'bg-[var(--accent-success)]/12 text-[var(--accent-success)]',
  mixed: 'bg-[var(--accent-primary)]/12 text-[var(--accent-text)]',
  cpu: 'bg-[var(--accent-primary)]/12 text-[var(--accent-text)]',
  tooBig: 'bg-[var(--surface-muted)] text-[var(--text-faint)]'
}

function RepoCard({ repo, onOpen }: { repo: HubRepo; onOpen: () => void }) {
  const { t } = useTranslation('config')
  const { owner, name } = splitRepo(repo.id)
  return (
    <button
      type="button"
      onClick={onOpen}
      className="group flex min-w-0 flex-col gap-2 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4 text-left transition hover:border-[var(--accent-primary)]/60 hover:bg-[var(--surface-muted)]"
    >
      <span className="truncate text-[11px] font-medium text-[var(--text-muted)]">{owner}</span>
      <span className="line-clamp-2 break-words text-[14px] font-semibold leading-snug text-[var(--text-primary)]">{name}</span>
      <span className="mt-auto flex items-center gap-3 pt-1 text-[12px] text-[var(--text-muted)]">
        <span>{formatCount(repo.downloads)} ↓</span>
        <span>{formatCount(repo.likes)} ♥</span>
        {repo.gated && <span className="rounded-full bg-[var(--accent-primary)]/12 px-2 py-0.5 text-[11px] font-semibold text-[var(--accent-text)]">{t('local.hub.gated')}</span>}
      </span>
    </button>
  )
}

function VariantRow({ variant, max, gpus, onDownload }: { variant: HubVariant; max: number; gpus: Gpu[]; onDownload: () => void }) {
  const { t } = useTranslation('config')
  const verdict = verdictOf(variant, gpus)
  return (
    <div className="grid grid-cols-[minmax(110px,150px)_1fr_auto_auto] items-center gap-4 px-4 py-3">
      <div className="min-w-0">
        <div className="truncate text-[13px] font-semibold text-[var(--text-primary)]">{variant.quantisation ?? '?'}</div>
        <div className="truncate text-[11px] text-[var(--text-faint)]">{variant.projector ? t('local.hub.projector') : variant.parts > 1 ? t('local.hub.parts', { count: variant.parts }) : (variant.file?.split('/').pop() ?? t('local.hub.weights'))}</div>
      </div>
      <div className="flex min-w-0 items-center gap-3">
        <div className="h-1.5 min-w-8 flex-1 overflow-hidden rounded-full bg-[var(--border-soft)]">
          <div className="h-full rounded-full bg-[color-mix(in_srgb,var(--accent-primary)_75%,transparent)]" style={{ width: `${Math.max(3, (variant.size / max) * 100)}%` }} />
        </div>
        <span className="w-16 shrink-0 text-right text-[12px] tabular-nums text-[var(--text-secondary)]">{formatBytes(variant.size)}</span>
      </div>
      {variant.projector ? <span /> : <span className={`rounded-full px-2.5 py-1 text-[11px] font-semibold ${VERDICT_STYLE[verdict]}`}>{t(`local.verdict.${verdict}`)}</span>}
      <ActionButton type="button" onClick={onDownload} disabled={!variant.quantisation}>
        <span className="flex items-center gap-1.5">
          <Download size={14} fill="currentColor" />
          {t('local.hub.download')}
        </span>
      </ActionButton>
    </div>
  )
}

/** Searches Hugging Face for GGUF models, shows the quantisations of one with where each would run, and starts a download. */
export function HubBrowser() {
  const { t } = useTranslation('config')
  const [query, setQuery] = useState('')
  const [repos, setRepos] = useState<HubRepo[] | null>(null)
  const [repo, setRepo] = useState<string | null>(null)
  const [variants, setVariants] = useState<HubVariant[] | null>(null)
  const [gpus, setGpus] = useState<Gpu[]>([])
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null)

  async function search(text: string) {
    const wanted = text.trim()
    if (!wanted) return
    setQuery(wanted)
    setBusy(true)
    setMessage(null)
    setRepo(null)
    setVariants(null)
    try {
      setRepos(await searchHub(wanted))
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : t('local.hub.searchFailed') })
    } finally {
      setBusy(false)
    }
  }

  async function open(id: string) {
    setBusy(true)
    setMessage(null)
    setRepo(id)
    setVariants(null)
    try {
      const found = await fetchVariants(id)
      setVariants(found.variants)
      setGpus(found.gpus ?? [])
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : t('local.hub.variantsFailed') })
    } finally {
      setBusy(false)
    }
  }

  async function download(variant: HubVariant) {
    if (!repo || !variant.quantisation) return
    setMessage(null)
    try {
      await startDownload({ repo, quantisation: variant.quantisation, projector: variant.projector })
      setMessage({ tone: 'ok', text: t('local.hub.started', { name: `${splitRepo(repo).name} ${variant.quantisation}` }) })
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : t('local.hub.downloadFailed') })
    }
  }

  const max = Math.max(1, ...(variants ?? []).map((v) => v.size))

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-4">
      <form
        className="flex items-center gap-2 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-2 pl-4 focus-within:border-[var(--accent-primary)]/60"
        onSubmit={(event) => {
          event.preventDefault()
          void search(query)
        }}
      >
        <Search size={18} fill="currentColor" className="shrink-0 text-[var(--text-muted)]" />
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t('local.hub.placeholder')}
          aria-label={t('local.hub.search')}
          className="h-9 min-w-0 flex-1 border-0 bg-transparent text-[14px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-faint)]"
        />
        <ActionButton type="submit" tone="primary" disabled={busy || !query.trim()}>
          {t('local.hub.search')}
        </ActionButton>
      </form>

      {!repos && !repo && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-[12px] text-[var(--text-muted)]">{t('local.hub.try')}</span>
          {SUGGESTIONS.map((suggestion) => (
            <button
              key={suggestion}
              type="button"
              onClick={() => void search(suggestion)}
              className="rounded-full border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 py-1 text-[12px] font-medium text-[var(--text-secondary)] transition hover:border-[var(--accent-primary)]/60 hover:text-[var(--text-primary)]"
            >
              {suggestion}
            </button>
          ))}
        </div>
      )}

      {message && <Notice tone={message.tone}>{message.text}</Notice>}
      {busy && !variants && <p className="m-0 text-[13px] text-[var(--text-muted)]">{t('local.hub.loading')}</p>}
      {repos && repos.length === 0 && !busy && <p className="m-0 text-[13px] text-[var(--text-muted)]">{t('local.hub.noResults')}</p>}

      {repos && repos.length > 0 && !repo && (
        <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {repos.map((entry) => (
            <RepoCard key={entry.id} repo={entry} onOpen={() => void open(entry.id)} />
          ))}
        </div>
      )}

      {repo && (
        <section className="overflow-hidden rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)]">
          <header className="flex items-center justify-between gap-3 border-b border-[var(--border-soft)] px-4 py-3">
            <div className="min-w-0">
              <div className="truncate text-[11px] font-medium text-[var(--text-muted)]">{splitRepo(repo).owner}</div>
              <h3 className="m-0 truncate text-[15px] font-semibold text-[var(--text-primary)]">{splitRepo(repo).name}</h3>
            </div>
            <ActionButton
              type="button"
              onClick={() => {
                setRepo(null)
                setVariants(null)
              }}
            >
              {t('local.hub.back')}
            </ActionButton>
          </header>
          {variants && variants.length === 0 && <p className="m-0 px-4 py-4 text-[13px] text-[var(--text-muted)]">{t('local.hub.noFiles')}</p>}
          {variants && variants.length > 0 && (
            <div className="divide-y divide-[var(--border-soft)]">
              {variants.map((variant) => (
                <VariantRow key={`${variant.projector}-${variant.file}`} variant={variant} max={max} gpus={gpus} onDownload={() => void download(variant)} />
              ))}
            </div>
          )}
          {variants && variants.length > 0 && <p className="m-0 border-t border-[var(--border-soft)] px-4 py-2.5 text-[11px] text-[var(--text-faint)]">{t('local.hub.fitNote')}</p>}
        </section>
      )}
    </div>
  )
}
