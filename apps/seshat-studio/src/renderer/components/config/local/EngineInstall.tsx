import { useCallback, useEffect, useState } from 'react'
import { Download } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { ActionButton } from '../../settings/kit'
import { cancelInstall, fetchInstall, fetchInstallPlan, startInstall } from './localApi'
import type { InstallOption, InstallPlan, InstallStatus } from './localTypes'
import { formatBytes } from './localUtils'

function optionLabel(option: InstallOption, t: (key: string, values?: Record<string, string>) => string): string {
  const name = t(`local.install.build.${option.id}`)
  return option.detail ? `${name} ${option.detail}` : name
}

/** The one-click install of llama.cpp: the build that suits this machine is the default, the others are one choice away. */
export function LlamaInstall({ onInstalled }: { onInstalled: () => void }) {
  const { t } = useTranslation('config')
  const [plan, setPlan] = useState<InstallPlan | null>(null)
  const [status, setStatus] = useState<InstallStatus | null>(null)
  const [choice, setChoice] = useState<string>('')
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const [found, current] = await Promise.all([fetchInstallPlan(), fetchInstall()])
      setPlan(found)
      setStatus(current)
      setChoice((previous) => previous || (found.options.find((o) => o.recommended) ?? found.options[0])?.id || '')
    } catch (err) {
      setError(err instanceof Error ? err.message : t('local.install.planFailed'))
    }
  }, [t])

  useEffect(() => {
    void load()
  }, [load])

  // While it installs, ask again every second; when it ends, tell the page.
  const running = status?.state === 'running'
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => {
      void fetchInstall().then((current) => {
        setStatus(current)
        if (current.state !== 'running') {
          if (current.state === 'done') onInstalled()
          void load()
        }
      })
    }, 1000)
    return () => window.clearInterval(timer)
  }, [running, load, onInstalled])

  async function install() {
    setError(null)
    try {
      setStatus(await startInstall(choice))
    } catch (err) {
      setError(err instanceof Error ? err.message : t('local.install.failed'))
    }
  }

  if (!plan && !error) return <p className="m-0 text-[12px] text-[var(--text-muted)]">{t('local.install.checking')}</p>
  if (!plan) return <p className="m-0 text-[12px] text-[var(--accent-danger)]">{error}</p>

  if (running && status) {
    const percent = status.total > 0 ? (status.downloaded / status.total) * 100 : 0
    return (
      <div className="grid grid-cols-[minmax(0,1fr)] gap-2">
        <div className="h-2 overflow-hidden rounded-full bg-[var(--border-soft)]">
          <div className="h-full rounded-full bg-[var(--accent-primary)] transition-[width] duration-500" style={{ width: `${status.step === 'downloading' ? Math.max(1, percent) : 100}%` }} />
        </div>
        <div className="flex items-center justify-between gap-2 text-[12px] text-[var(--text-muted)]">
          <span>
            {t(`local.install.step.${status.step || 'downloading'}`)}
            {status.step === 'downloading' && ` · ${formatBytes(status.downloaded)} / ${formatBytes(status.total)}`}
          </span>
          <ActionButton type="button" onClick={() => void cancelInstall().then(load)}>
            {t('local.install.cancel')}
          </ActionButton>
        </div>
      </div>
    )
  }

  const selected = plan.options.find((o) => o.id === choice)
  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-2">
      {(error || status?.state === 'failed') && <p className="m-0 text-[12px] leading-5 text-[var(--accent-danger)]">{error ?? status?.error}</p>}
      <div className="flex flex-wrap items-center gap-2">
        {plan.options.map((option) => (
          <button
            key={option.id}
            type="button"
            onClick={() => setChoice(option.id)}
            className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition ${choice === option.id ? 'border-[var(--accent-primary)] bg-[var(--accent-primary)]/12 text-[var(--text-primary)]' : 'border-[var(--border-soft)] text-[var(--text-secondary)] hover:border-[var(--accent-primary)]/50'}`}
          >
            {optionLabel(option, t)}
            {option.recommended && <span className="ml-1.5 text-[var(--accent-text)]">★</span>}
          </button>
        ))}
      </div>
      <div className="flex items-center justify-between gap-3">
        <span className="text-[11px] text-[var(--text-faint)]">{selected ? t('local.install.size', { size: formatBytes(selected.size), tag: plan.tag }) : ''}</span>
        <ActionButton type="button" tone="primary" onClick={() => void install()} disabled={!choice}>
          <span className="flex items-center gap-1.5 whitespace-nowrap">
            <Download size={14} fill="currentColor" />
            {t('local.install.install')}
          </span>
        </ActionButton>
      </div>
    </div>
  )
}

/** vLLM is a Python server for Linux and an NVIDIA card: no one-click install here, and no pretending. */
export function VllmNote() {
  const { t } = useTranslation('config')
  const linux = typeof navigator !== 'undefined' && /linux/i.test(navigator.userAgent) && !/android/i.test(navigator.userAgent)
  return <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{linux ? t('local.install.vllmLinux') : t('local.install.vllmOther')}</p>
}
