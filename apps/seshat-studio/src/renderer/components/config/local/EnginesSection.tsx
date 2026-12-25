import { useCallback, useEffect, useState, type KeyboardEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { ProviderIcon } from '@renderer/components/ui/ProviderIcon'
import { ActionButton } from '../../settings/kit'
import { HardwareStrip } from './HardwareStrip'
import { LlamaInstall, VllmNote } from './EngineInstall'
import { ModelList } from './ModelList'
import { fetchEngines, fetchHardware, fetchLocalModels, fetchServer, restartServer, stopServer } from './localApi'
import type { Hardware, LlamaServer, LocalEngine, LocalModelEntry } from './localTypes'
import { formatBytes } from './localUtils'

function StatusDot({ on }: { on: boolean }) {
  return (
    <span className="relative flex size-2.5 shrink-0">
      {on && <span className="absolute inline-flex size-full animate-ping rounded-full bg-[var(--accent-success)] opacity-50" />}
      <span className={`relative inline-flex size-2.5 rounded-full ${on ? 'bg-[var(--accent-success)]' : 'bg-[var(--text-faint)]'}`} />
    </span>
  )
}

function Fact({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <div className="text-[10.5px] font-semibold uppercase tracking-[0.08em] text-[var(--text-faint)]">{label}</div>
      <div className="truncate text-[14px] font-semibold text-[var(--text-primary)]">{value}</div>
    </div>
  )
}

type CardProps = {
  engine: LocalEngine
  models: LocalModelEntry[]
  server: LlamaServer | null
  selected: boolean
  onSelect: () => void
  onChanged: () => void
}

/**
 * One engine as facts: whether it runs, where, what build, how many models and how much disk they take. The models are not
 * named here: the card opens them when it is clicked. What is done on the engine itself (install, restart, stop) stays on it.
 */
function EngineCard({ engine, models, server, selected, onSelect, onChanged }: CardProps) {
  const { t } = useTranslation('config')
  const [other, setOther] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const llama = engine.id === 'llamacpp'
  const ours = Boolean(llama && server?.running)
  const installed = llama && Boolean(server?.installed)
  const running = engine.running || ours
  const count = llama ? (server?.models.length ?? 0) : engine.id === 'ollama' ? models.filter((m) => m.engines.includes('ollama')).length : engine.models.length
  const disk = llama ? (server?.models ?? []).reduce((sum, m) => sum + m.size, 0) : engine.id === 'ollama' ? models.filter((m) => m.engines.includes('ollama')).reduce((sum, m) => sum + m.size, 0) : engine.models.reduce((sum, m) => sum + (m.size ?? 0), 0)
  const status = running ? t('local.engines.answering') : llama && installed ? t('local.engines.ready') : llama ? t('local.engines.notInstalled') : t('local.engines.stopped')

  async function restart() {
    setError(null)
    try {
      await restartServer()
      onChanged()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('local.engines.restartFailed'))
    }
  }

  const keys = (event: KeyboardEvent) => {
    if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault()
      onSelect()
    }
  }
  const quiet = (children: React.ReactNode) => <div onClick={(event) => event.stopPropagation()}>{children}</div>

  return (
    <article
      role="button"
      tabIndex={0}
      aria-pressed={selected}
      onClick={onSelect}
      onKeyDown={keys}
      className={`flex min-w-0 cursor-pointer flex-col gap-3 rounded-2xl border bg-[var(--surface-panel)] p-3.5 transition ${selected ? 'border-[var(--accent-primary)] shadow-[0_0_0_1px_var(--accent-primary)]' : 'border-[var(--border-soft)] hover:border-[var(--accent-primary)]/50'}`}
    >
      <header className="flex items-center gap-3">
        <ProviderIcon provider={engine.id} size={40} />
        <div className="min-w-0 flex-1">
          <h3 className="m-0 truncate text-[14px] font-semibold text-[var(--text-primary)]">{engine.name}</h3>
          <p className="m-0 truncate text-[11px] text-[var(--text-muted)]">{engine.version ? `${engine.url} · ${engine.version}` : engine.url}</p>
        </div>
        <span className="flex shrink-0 items-center gap-2 text-[12px] font-medium text-[var(--text-secondary)]">
          <StatusDot on={running} />
          {status}
        </span>
      </header>

      <div className="grid grid-cols-2 gap-3">
        <Fact label={t('local.engines.models')} value={String(count)} />
        <Fact label={t('local.engines.disk')} value={count > 0 ? formatBytes(disk) : '-'} />
      </div>

      {llama && (!installed || other) && quiet(<LlamaInstall onInstalled={onChanged} />)}
      {llama && installed && !other && (
        <div className="flex items-center justify-between gap-2 text-[11px]">
          {quiet(
            <button type="button" onClick={() => setOther(true)} className="border-0 bg-transparent p-0 text-[var(--text-faint)] underline-offset-2 hover:text-[var(--text-muted)] hover:underline">
              {t('local.engines.changeBuild')}
            </button>
          )}
          {ours &&
            quiet(
              <span className="flex items-center gap-2">
                <ActionButton type="button" onClick={() => void stopServer().then(onChanged)}>
                  {t('local.engines.stop')}
                </ActionButton>
                <ActionButton type="button" onClick={() => void restart()}>
                  {t('local.engines.restart')}
                </ActionButton>
              </span>
            )}
        </div>
      )}
      {engine.id === 'vllm' && !engine.running && <VllmNote />}
      {(error || (llama && server?.error)) && <p className="m-0 line-clamp-2 text-[11px] leading-4 text-[var(--accent-danger)]">{error ?? server?.error}</p>}
    </article>
  )
}

/** The machine and its engines: what it can run, what runs, and, on a click, the models of an engine. */
export function EnginesSection() {
  const { t } = useTranslation('config')
  const [engines, setEngines] = useState<LocalEngine[] | null>(null)
  const [hardware, setHardware] = useState<Hardware | null>(null)
  const [server, setServer] = useState<LlamaServer | null>(null)
  const [models, setModels] = useState<LocalModelEntry[]>([])
  const [selected, setSelected] = useState<LocalEngine['id'] | null>(null)

  const load = useCallback(async () => {
    try {
      const [found, machine, running, all] = await Promise.all([fetchEngines(), fetchHardware(), fetchServer(), fetchLocalModels()])
      setEngines(found)
      setHardware(machine)
      setServer(running)
      setModels(all)
    } catch {
      // The Models page has its own errors: this part just stays empty.
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  // While a server loads its model, ask again until it answers.
  useEffect(() => {
    if (!server?.running || server.ready) return
    const timer = window.setTimeout(() => void load(), 2000)
    return () => window.clearTimeout(timer)
  }, [server, load])

  const chosen = engines?.find((e) => e.id === selected) ?? null
  const listed = chosen ? models.filter((m) => m.engines.some((e) => e === chosen.id)) : []

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-4">
      <HardwareStrip machine={hardware?.machine ?? null} gpus={hardware?.gpus ?? []} />

      <section className="grid grid-cols-[minmax(0,1fr)] gap-3">
        <div>
          <h2 className="m-0 text-[15px] font-semibold text-[var(--text-primary)]">{t('local.engines.title')}</h2>
          <p className="m-0 mt-0.5 text-[12px] text-[var(--text-muted)]">{t('local.engines.hint.all')}</p>
        </div>
        {engines && (
          <div className="grid items-start gap-3 md:grid-cols-2 xl:grid-cols-3">
            {engines.map((engine) => (
              <EngineCard key={engine.id} engine={engine} models={models} server={server} selected={selected === engine.id} onSelect={() => setSelected(selected === engine.id ? null : engine.id)} onChanged={() => void load()} />
            ))}
          </div>
        )}
        {chosen && (
          <div className="grid grid-cols-[minmax(0,1fr)] gap-2">
            <h3 className="m-0 text-[13px] font-semibold text-[var(--text-secondary)]">{t('local.engines.modelsOf', { name: chosen.name })}</h3>
            {chosen.id === 'vllm' ? (
              <ul className="m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-1 p-0">
                {chosen.models.length === 0 && <li className="text-[12px] text-[var(--text-muted)]">{t('local.engines.noModels')}</li>}
                {chosen.models.map((model) => (
                  <li key={model.name} className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 py-2 text-[13px]">
                    <span className="truncate text-[var(--text-primary)]">{model.name}</span>
                    <span className="shrink-0 text-[12px] text-[var(--text-muted)]">{formatBytes(model.size)}</span>
                  </li>
                ))}
              </ul>
            ) : (
              <ModelList models={listed} server={server} onChanged={() => void load()} empty={t('local.engines.noneHere', { name: chosen.name })} />
            )}
          </div>
        )}
      </section>
    </div>
  )
}
