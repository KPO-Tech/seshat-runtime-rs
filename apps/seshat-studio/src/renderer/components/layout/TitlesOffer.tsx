import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Close } from '@icon-park/react'
import { downloadTitleModel, fetchTitles, formatBytes, type TitlesStatus } from '@renderer/components/config/titles/titlesApi'
import { BROWSER_ROOM } from '@renderer/components/chat/panels/browserRoom'
import { fetchInstall, fetchInstallPlan, startInstall } from '@renderer/components/config/local/localApi'
import type { InstallOption } from '@renderer/components/config/local/localTypes'

type Phase = 'offer' | 'working' | 'done' | 'failed'

const ANSWERED = 'seshat.titlesOffer.answered'
/** Long enough for the window and the first offer cards to settle: this one is a small card, never in the way. */
const SHOW_AFTER_MS = 20_000
const POLL_MS = 1500

function answered(): boolean {
  try {
    return localStorage.getItem(ANSWERED) === '1'
  } catch {
    return false
  }
}

function remember() {
  try {
    localStorage.setItem(ANSWERED, '1')
  } catch {
    // Without storage the card may come back at the next opening: harmless.
  }
}

const wait = (ms: number) => new Promise<void>((resolve) => window.setTimeout(resolve, ms))

/** Titles are made from the chat's own model when no small local model is there. Once, some time after opening, this card offers the
 * small one (llama.cpp on the processor plus a 250 MB model): sharper titles, nothing sent to a provider, nothing to configure. */
export function TitlesOffer() {
  const { t } = useTranslation('config')
  const [phase, setPhase] = useState<Phase | null>(null)
  const [status, setStatus] = useState<TitlesStatus | null>(null)
  const [cpu, setCpu] = useState<InstallOption | null>(null)
  const [step, setStep] = useState<'engine' | 'model'>('engine')
  const [percent, setPercent] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const alive = useRef(true)

  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])

  // Some time after opening, once: only when naming is on and the small model or its engine is missing.
  useEffect(() => {
    if (answered()) return
    const timer = window.setTimeout(() => {
      void (async () => {
        try {
          const titles = await fetchTitles()
          const model = titles.models.find((m) => m.id === titles.model)
          if (!titles.enabled || (titles.engine_installed && model?.downloaded)) return
          // The desktop app installs them by itself at its start (electron/defaultSkills.mjs): no card while that is under way.
          if (model?.download?.state === 'running' || (await fetchInstall()).state === 'running') return
          const plan = await fetchInstallPlan()
          const option = plan.options.find((o) => o.id === 'cpu') ?? plan.options.find((o) => o.recommended) ?? plan.options[0] ?? null
          if (!alive.current || !option) return
          setStatus(titles)
          setCpu(option)
          setPhase('offer')
        } catch {
          // The host is not there yet or answers badly: no card, and it asks again at the next opening.
        }
      })()
    }, SHOW_AFTER_MS)
    return () => window.clearTimeout(timer)
  }, [])

  const decline = useCallback(() => {
    remember()
    setPhase(null)
  }, [])

  const close = useCallback(() => setPhase(null), [])

  const install = useCallback(async () => {
    if (!status) return
    setError(null)
    setPhase('working')
    try {
      if (!status.engine_installed && cpu) {
        setStep('engine')
        await startInstall(cpu.id)
        for (;;) {
          await wait(POLL_MS)
          const progress = await fetchInstall()
          if (!alive.current) return
          setPercent(progress.total > 0 ? (progress.downloaded / progress.total) * 100 : 0)
          if (progress.state === 'done') break
          if (progress.state === 'failed' || progress.state === 'cancelled') throw new Error(progress.error ?? t('titlesOffer.failed'))
        }
      }
      setStep('model')
      setPercent(0)
      const chosen = status.model
      if (!status.models.find((m) => m.id === chosen)?.downloaded) {
        await downloadTitleModel(chosen)
        for (;;) {
          await wait(POLL_MS)
          const now = await fetchTitles()
          if (!alive.current) return
          const model = now.models.find((m) => m.id === chosen)
          if (model?.download && model.download.total > 0) setPercent((model.download.downloaded / model.download.total) * 100)
          if (model?.downloaded) break
          if (model?.download?.state === 'failed') throw new Error(model.download.error ?? t('titlesOffer.failed'))
        }
      }
      remember()
      setPhase('done')
    } catch (err) {
      setError(err instanceof Error ? err.message : t('titlesOffer.failed'))
      setPhase('failed')
    }
  }, [status, cpu, t])

  if (!phase || !status) return null

  const model = status.models.find((m) => m.id === status.model)
  const size = (status.engine_installed ? 0 : (cpu?.size ?? 0)) + (model?.downloaded ? 0 : (model?.size ?? 0))
  const button = 'h-8 cursor-pointer rounded-lg px-3.5 text-[12.5px]'
  const ghost = `${button} border border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]`
  const primary = `${button} border-0 bg-[var(--accent-primary)] font-semibold text-app-on-primary hover:brightness-110`

  return (
    <div
      role="dialog"
      aria-label={t('titlesOffer.title')}
      // Beside the browser panel when one is shown, which a notice over it would blank; over it when there is no room beside.
      style={{ right: `min(calc(var(${BROWSER_ROOM}, 0px) + 20px), calc(100vw - 380px))` }}
      className="fixed bottom-5 z-[1380] grid w-[360px] max-w-[calc(100vw-40px)] gap-3 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4 shadow-[0_18px_50px_rgba(0,0,0,0.35)]"
    >
      <div className="flex items-start justify-between gap-3">
        <h2 className="m-0 text-[14.5px] font-semibold leading-snug text-[var(--text-primary)]">{t('titlesOffer.title')}</h2>
        <button
          type="button"
          aria-label={t('titlesOffer.close')}
          onClick={phase === 'offer' ? decline : close}
          className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
        >
          <Close theme="outline" size={14} />
        </button>
      </div>

      {phase === 'offer' && (
        <p className="m-0 text-[12.5px] leading-[1.55] text-[var(--text-secondary)]">
          {t('titlesOffer.intro', { size: formatBytes(size) })}
        </p>
      )}
      {phase === 'working' && (
        <div className="grid gap-1.5">
          <div className="flex items-center justify-between text-[12px] text-[var(--text-muted)]">
            <span>{t(`titlesOffer.step.${step}`)}</span>
            <span>{Math.round(percent)}%</span>
          </div>
          <div className="h-1.5 overflow-hidden rounded-full bg-[var(--border-soft)]">
            <div className="h-full rounded-full bg-[var(--accent-primary)] transition-[width]" style={{ width: `${percent}%` }} />
          </div>
        </div>
      )}
      {phase === 'done' && <p className="m-0 text-[12.5px] font-semibold text-[var(--accent-success)]">{t('titlesOffer.done')}</p>}
      {phase === 'failed' && <p className="m-0 text-[12.5px] text-[var(--accent-danger)]">{error ?? t('titlesOffer.failed')}</p>}

      <div className="flex justify-end gap-2">
        {phase === 'offer' && (
          <>
            <button type="button" onClick={decline} className={ghost}>
              {t('titlesOffer.no')}
            </button>
            <button type="button" onClick={() => void install()} className={primary}>
              {t('titlesOffer.install')}
            </button>
          </>
        )}
        {phase === 'working' && (
          <button type="button" onClick={close} className={ghost}>
            {t('titlesOffer.keepWorking')}
          </button>
        )}
        {phase === 'failed' && (
          <>
            <button type="button" onClick={decline} className={ghost}>
              {t('titlesOffer.no')}
            </button>
            <button type="button" onClick={() => void install()} className={primary}>
              {t('titlesOffer.retry')}
            </button>
          </>
        )}
        {phase === 'done' && (
          <button type="button" onClick={close} className={primary}>
            {t('titlesOffer.gotIt')}
          </button>
        )}
      </div>
    </div>
  )
}
