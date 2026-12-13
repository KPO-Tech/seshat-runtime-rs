import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ActionButton, Notice, ProgressRow, SettingRow, SettingsCard, SettingsPage, StatusBadge, TextField, Toggle, type Tone } from '../../settings/kit'
import { LlamaInstall } from '../local/EngineInstall'
import { deleteTitleModel, downloadTitleModel, fetchTitles, formatBytes, saveTitles, tryTitle, type TitlesStatus } from './titlesApi'

function message(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback
}

/** Titles: three small models that name sessions on this machine, from the first message, on the processor. */
export function TitlesConfig() {
  const { t } = useTranslation('config')
  const [status, setStatus] = useState<TitlesStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [sample, setSample] = useState('')
  const [result, setResult] = useState<string | null>(null)
  const [trying, setTrying] = useState(false)

  const refresh = useCallback(async () => {
    try {
      setStatus(await fetchTitles())
    } catch (err) {
      setError(message(err, t('titlesPage.loadFailed')))
    }
  }, [t])

  useEffect(() => {
    void refresh()
  }, [refresh])

  // While a model downloads, ask again.
  const downloading = Boolean(status?.models.some((m) => m.download?.state === 'running'))
  useEffect(() => {
    if (!downloading) return
    const timer = window.setInterval(() => void refresh(), 1500)
    return () => window.clearInterval(timer)
  }, [downloading, refresh])

  async function run(work: () => Promise<unknown>) {
    setError(null)
    try {
      await work()
      await refresh()
    } catch (err) {
      setError(message(err, t('titlesPage.failed')))
    }
  }

  async function test() {
    setTrying(true)
    setResult(null)
    setError(null)
    try {
      setResult((await tryTitle(sample)).title)
    } catch (err) {
      setError(message(err, t('titlesPage.failed')))
    } finally {
      setTrying(false)
      void refresh()
    }
  }

  const current = status?.models.find((m) => m.id === status.model)
  const ready = Boolean(status?.enabled && status.engine_installed && current?.downloaded)
  const badge: { tone: Tone; label: string } = !status
    ? { tone: 'muted', label: t('titlesPage.loading') }
    : !status.enabled
      ? { tone: 'muted', label: t('titlesPage.off') }
      : ready
        ? { tone: 'ok', label: status.running ? t('titlesPage.running') : t('titlesPage.ready') }
        : { tone: 'warn', label: t('titlesPage.needsSetup') }

  return (
    <SettingsPage id="titles" badge={<StatusBadge tone={badge.tone}>{badge.label}</StatusBadge>}>
      {error && <Notice tone="error">{error}</Notice>}

      <SettingsCard>
        <SettingRow title={t('titlesPage.toggle')} hint={t('titlesPage.toggleHint')}>
          <Toggle label={t('titlesPage.toggle')} enabled={Boolean(status?.enabled)} onChange={(enabled) => void run(() => saveTitles({ enabled }))} />
        </SettingRow>
        {status && !status.engine_installed && (
          <SettingRow title={t('titlesPage.engine')} hint={t('titlesPage.engineHint')}>
            <div className="w-[340px] max-w-full">
              <LlamaInstall onInstalled={() => void refresh()} />
            </div>
          </SettingRow>
        )}
      </SettingsCard>

      <SettingsCard title={t('titlesPage.models')}>
        {status?.models.map((model) => {
          const active = status.model === model.id
          const running = model.download?.state === 'running' ? model.download : null
          const failed = model.download?.state === 'failed' ? model.download : null
          return (
            <div key={model.id}>
              <SettingRow title={model.name} hint={failed?.error ?? t(`titlesPage.note.${model.id}`)}>
                <span className="text-[12px] text-[var(--text-faint)]">{formatBytes(model.size)}</span>
                {!model.downloaded ? (
                  <ActionButton type="button" tone="primary" disabled={Boolean(running)} onClick={() => void run(() => downloadTitleModel(model.id))}>
                    {t('titlesPage.download')}
                  </ActionButton>
                ) : active ? (
                  <StatusBadge tone="ok">{t('titlesPage.inUse')}</StatusBadge>
                ) : (
                  <ActionButton type="button" tone="primary" onClick={() => void run(() => saveTitles({ model: model.id }))}>
                    {t('titlesPage.use')}
                  </ActionButton>
                )}
                {model.downloaded && (
                  <ActionButton type="button" tone="danger" onClick={() => void run(() => deleteTitleModel(model.id))}>
                    {t('titlesPage.delete')}
                  </ActionButton>
                )}
              </SettingRow>
              {running && <ProgressRow label={t('titlesPage.downloading')} percent={running.total > 0 ? (running.downloaded / running.total) * 100 : 0} />}
            </div>
          )
        })}
      </SettingsCard>

      <SettingsCard title={t('titlesPage.tryIt')}>
        <SettingRow title={t('titlesPage.sample')} hint={result ? t('titlesPage.resultHint') : t('titlesPage.sampleHint')}>
          <div className="flex items-center gap-2">
            <TextField label={t('titlesPage.sample')} value={sample} onChange={setSample} placeholder={t('titlesPage.samplePlaceholder')} width={340} />
            <ActionButton type="button" tone="primary" disabled={!ready || trying || !sample.trim()} onClick={() => void test()}>
              {trying ? t('titlesPage.naming') : t('titlesPage.name')}
            </ActionButton>
          </div>
        </SettingRow>
        {result && (
          <SettingRow title={t('titlesPage.title')}>
            <span className="text-[14px] font-semibold text-[var(--text-primary)]">{result}</span>
          </SettingRow>
        )}
        {status?.error && !error && <p className="m-0 px-4 pb-3 text-[12px] text-[var(--accent-danger)]">{status.error}</p>}
      </SettingsCard>
    </SettingsPage>
  )
}
