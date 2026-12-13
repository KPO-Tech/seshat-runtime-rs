import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'
import { ActionButton, Notice, ProgressRow, SettingRow, SettingsCard, StatusBadge, Toggle } from '../../settings/kit'
import { playwrightWords } from './playwrightWords'
import { cancelPlaywright, downloadPercent, fetchPlaywright, installPlaywright, removePlaywright, savePlaywright, type PlaywrightStatus } from './playwrightApi'

function message(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback
}

/** The Playwright engine: a browser the agent drives through Microsoft's Playwright server, set up in one step (Node.js, the package, a browser). The built-in browser stays as the fallback. */
export function PlaywrightCard() {
  const { t } = useTranslation('config')
  const [status, setStatus] = useState<PlaywrightStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  const running = status?.install.state === 'running'
  const words = playwrightWords(Boolean(native?.browser), Boolean(status?.browser))

  const refresh = useCallback(async () => {
    try {
      setStatus(await fetchPlaywright())
    } catch (err) {
      setError(message(err, t('playwright.loadFailed')))
    }
  }, [t])

  useEffect(() => {
    void refresh()
  }, [refresh])

  // While the install runs, its progress is read again.
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => void refresh(), 1500)
    return () => window.clearInterval(timer)
  }, [running, refresh])

  async function act(work: () => Promise<PlaywrightStatus | { cancelled: boolean }>) {
    setError(null)
    try {
      await work()
      await refresh()
    } catch (err) {
      setError(message(err, t('playwright.failed')))
    }
  }

  const step = status?.install.step ?? ''
  const badge = running ? (
    <StatusBadge tone="muted">{t('playwright.installing')}</StatusBadge>
  ) : status?.ready ? (
    <StatusBadge tone="ok">{t('playwright.ready')}</StatusBadge>
  ) : (
    <StatusBadge tone="muted">{t('playwright.notInstalled')}</StatusBadge>
  )

  return (
    <SettingsCard title={t('playwright.title')} padded>
      <div className="grid gap-3">
        <div className="flex items-center justify-between gap-3">
          <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{t(words.intro)}</p>
          {badge}
        </div>
        {error && <Notice tone="error">{error}</Notice>}
        {status?.install.state === 'failed' && status.install.error && <Notice tone="error">{status.install.error}</Notice>}
        {running && <ProgressRow label={t(`playwright.step.${step}`, { defaultValue: step })} percent={step === 'node' ? downloadPercent(status.install) : 0} />}
        {status && (
          <>
            <SettingRow title={t('playwright.node')} hint={status.node ? (status.node.managed ? t('playwright.nodeManaged') : t('playwright.nodeOwn')) : t('playwright.nodeMissing')}>
              <span className="font-mono text-[12px] text-[var(--text-secondary)]">{status.node?.version ?? '—'}</span>
            </SettingRow>
            <SettingRow title={t('playwright.package')}>
              <span className="font-mono text-[12px] text-[var(--text-secondary)]">{status.package ?? '—'}</span>
            </SettingRow>
            <SettingRow title={t('playwright.browser')} hint={t(words.browserHint)}>
              <span className="max-w-[320px] truncate font-mono text-[12px] text-[var(--text-secondary)]" title={status.browser ?? ''}>
                {status.browser ?? '—'}
              </span>
            </SettingRow>
            <SettingRow title={t('playwright.enabled')} hint={t('playwright.enabledHint')}>
              <Toggle label={t('playwright.enabled')} enabled={status.settings.enabled} onChange={(enabled) => void act(() => savePlaywright({ enabled }))} />
            </SettingRow>
            {words.ownWindow && (
              <>
                <SettingRow title={t('playwright.headed')} hint={t('playwright.headedHint')}>
                  <Toggle label={t('playwright.headed')} enabled={status.settings.headed} onChange={(headed) => void act(() => savePlaywright({ headed }))} />
                </SettingRow>
                <SettingRow title={t('playwright.profile')} hint={t('playwright.profileHint')}>
                  <span className="max-w-[320px] truncate font-mono text-[12px] text-[var(--text-secondary)]" title={status.profile}>
                    {status.profile}
                  </span>
                </SettingRow>
              </>
            )}
            <div className="flex flex-wrap gap-2">
              {running ? (
                <ActionButton type="button" onClick={() => void act(cancelPlaywright)}>
                  {t('playwright.cancel')}
                </ActionButton>
              ) : (
                <ActionButton type="button" tone="primary" onClick={() => void act(installPlaywright)}>
                  {status.package ? t('playwright.reinstall') : t('playwright.install')}
                </ActionButton>
              )}
              {status.package && !running && (
                <ActionButton type="button" onClick={() => void act(removePlaywright)}>
                  {t('playwright.remove')}
                </ActionButton>
              )}
            </div>
            <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{t('playwright.fallbackNote')}</p>
          </>
        )}
      </div>
    </SettingsCard>
  )
}
