import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ProviderIcon } from '@renderer/components/ui/ProviderIcon'
import { ActionButton } from '../../settings/kit'
import { deleteLocalModel, startModel, stopServer } from './localApi'
import type { LlamaServer, LocalModelEntry } from './localTypes'
import { formatBytes, formatCount } from './localUtils'

/** A delete that asks once: the first click arms it for a few seconds, the second does it. */
function DeleteButton({ label, onConfirm }: { label: string; onConfirm: () => void }) {
  const { t } = useTranslation('config')
  const [armed, setArmed] = useState(false)
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return (
    <ActionButton
      type="button"
      tone="danger"
      onClick={() => {
        if (armed) {
          window.clearTimeout(timer.current)
          setArmed(false)
          onConfirm()
        } else {
          setArmed(true)
          timer.current = window.setTimeout(() => setArmed(false), 4000)
        }
      }}
    >
      {armed ? t('local.list.sure') : label}
    </ActionButton>
  )
}

/** The facts of a model that the engine gave: only those that are known. */
function facts(model: LocalModelEntry): string[] {
  return [
    formatBytes(model.size),
    model.quantisation,
    model.parameters,
    model.family,
    model.context_max ? `${formatCount(model.context_max)} ctx` : null
  ].filter((fact): fact is string => Boolean(fact) && fact !== '-')
}

function Chip({ children, tone = 'muted' }: { children: string; tone?: 'muted' | 'accent' }) {
  return (
    <span className={`shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-medium ${tone === 'accent' ? 'bg-[var(--accent-primary)]/12 text-[var(--accent-text)]' : 'bg-[var(--surface-muted)] text-[var(--text-muted)]'}`}>{children}</span>
  )
}

type Props = {
  models: LocalModelEntry[]
  /** The server this app started: a model file can be run on it. */
  server: LlamaServer | null
  /** Called after something changed what the engines hold. */
  onChanged: () => void
  /** Shown when the list is empty. */
  empty: string
}

/** The models, one row each: where it came from, what it is, and what can be done with it (run, delete). */
export function ModelList({ models, server, onChanged, empty }: Props) {
  const { t } = useTranslation('config')
  const [error, setError] = useState<string | null>(null)

  async function act(work: () => Promise<unknown>) {
    setError(null)
    try {
      await work()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('local.list.failed'))
    }
    onChanged()
  }

  if (models.length === 0) return <p className="m-0 rounded-2xl border border-dashed border-[var(--border-soft)] px-4 py-6 text-center text-[13px] text-[var(--text-muted)]">{empty}</p>

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-2">
      {error && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{error}</p>}
      <ul className="m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-2 p-0">
        {models.map((model) => {
          const active = Boolean(server?.running && server.model_id === model.file?.split('/').pop())
          const running = model.running || active
          const both = model.file !== null && model.ollama_name !== null
          return (
            <li key={`${model.file ?? ''}|${model.ollama_name ?? ''}`} className="flex items-center gap-3 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-3">
              <span className="relative flex size-10 shrink-0 items-center justify-center">
                <ProviderIcon provider={model.engines[0]} size={36} />
                {model.engines[1] && (
                  <span className="absolute -bottom-1 -right-1 rounded-md bg-[var(--surface-panel)] p-px">
                    <ProviderIcon provider={model.engines[1]} size={16} />
                  </span>
                )}
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                  <span className="min-w-0 truncate text-[13.5px] font-semibold text-[var(--text-primary)]">{model.name}</span>
                  {running && <Chip tone="accent">{t('local.list.running')}</Chip>}
                  {model.purpose && <Chip tone="accent">{t(`local.list.purpose.${model.purpose}`)}</Chip>}
                  {model.capabilities
                    .filter((c) => c !== 'text')
                    .map((c) => (
                      <Chip key={c}>{t(`local.list.capability.${c}`, { defaultValue: c })}</Chip>
                    ))}
                </div>
                <div className="mt-0.5 truncate text-[12px] text-[var(--text-muted)]">
                  {model.repo ?? t(`local.list.origin.${model.origin}`)}
                  {facts(model).map((fact) => ` · ${fact}`)}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {model.file && server?.installed && (active ? (
                  <ActionButton type="button" onClick={() => void act(stopServer)}>
                    {t('local.engines.stop')}
                  </ActionButton>
                ) : (
                  <ActionButton type="button" tone="primary" onClick={() => void act(() => startModel(model.name))}>
                    {t('local.engines.run')}
                  </ActionButton>
                ))}
                {model.file && <DeleteButton label={both ? t('local.list.deleteFile') : t('local.list.delete')} onConfirm={() => void act(() => deleteLocalModel({ file: model.file as string }))} />}
                {model.ollama_name && <DeleteButton label={both ? t('local.list.deleteOllama') : t('local.list.delete')} onConfirm={() => void act(() => deleteLocalModel({ ollama: model.ollama_name as string }))} />}
              </div>
            </li>
          )
        })}
      </ul>
    </div>
  )
}
