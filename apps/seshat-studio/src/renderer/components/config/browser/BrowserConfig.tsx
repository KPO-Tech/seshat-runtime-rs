import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Browser, FolderOpen } from '@icon-park/react'
import { native } from '@renderer/native'
import { ActionButton, ChoiceCards, Notice, SettingRow, SettingsCard, SettingsPage, StatusBadge, TextField, type Choice } from '../../settings/kit'
import { PlaywrightCard } from './PlaywrightCard'
import { fetchBrowserSettings, saveBrowserSettings, type AgentBrowser, type BrowserChange, type BrowserSettings, type NetworkPreset } from './browserApi'

function message(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback
}

/** Browser: where the agent's browser runs (the internal one, or a browser installed here), what its pages load, and
 * where its downloads go. */
export function BrowserConfig() {
  const { t } = useTranslation('config')
  const [settings, setSettings] = useState<BrowserSettings | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [typed, setTyped] = useState('')
  const canBrowse = typeof native?.dialog?.openDirectory === 'function'

  const refresh = useCallback(async () => {
    try {
      setSettings(await fetchBrowserSettings())
    } catch (err) {
      setError(message(err, t('browserPage.loadFailed')))
    }
  }, [t])

  useEffect(() => {
    void refresh()
  }, [refresh])

  async function save(change: BrowserChange) {
    setError(null)
    try {
      setSettings(await saveBrowserSettings(change))
      return true
    } catch (err) {
      setError(message(err, t('browserPage.failed')))
      return false
    }
  }

  async function browse() {
    const result = await native?.dialog?.openDirectory?.()
    if (result && !result.canceled && result.filePaths[0]) await save({ downloads: result.filePaths[0] })
  }

  async function useTyped() {
    if (await save({ downloads: typed.trim() })) setTyped('')
  }

  const current = settings?.choice === settings?.internal ? t('browserPage.internal') : settings?.installed.find((b) => b.id === settings.choice)?.name
  const choices: Array<Choice<string>> = settings
    ? [
        {
          value: settings.internal,
          label: t('browserPage.internal'),
          hint: settings.internal_available ? t('browserPage.internalHint') : t('browserPage.internalMissing'),
          icon: <Browser theme="outline" size={18} />
        },
        ...settings.installed.map((browser) => ({
          value: browser.id,
          label: browser.name,
          hint: browser.supported ? t('browserPage.visibleHint') : t('browserPage.soon'),
          icon: <Browser theme="outline" size={18} />,
          disabled: !browser.supported
        }))
      ]
    : []
  const agents: Array<Choice<AgentBrowser>> = (settings?.agent_choices ?? []).map((agent) => ({
    value: agent,
    label: t(`browserPage.agentChoice.${agent}`),
    hint: t(`browserPage.agentChoice.${agent}Hint`),
    icon: <Browser theme="outline" size={18} />
  }))
  const presets: Array<Choice<NetworkPreset>> = (settings?.network_presets ?? []).map((preset) => ({
    value: preset,
    label: t(`browserPage.preset.${preset}`),
    hint: t(`browserPage.preset.${preset}Hint`)
  }))
  const engines: Array<Choice<string>> = (settings?.search_engines ?? []).map((engine) => ({
    value: engine.id,
    label: engine.name,
    hint: new URL(engine.url).hostname
  }))

  return (
    <SettingsPage id="browser" badge={<StatusBadge tone={settings ? 'ok' : 'muted'}>{settings ? current : t('browserPage.loading')}</StatusBadge>}>
      {error && <Notice tone="error">{error}</Notice>}

      <PlaywrightCard />

      <SettingsCard title={t('browserPage.agent')} padded>
        {settings && (
          <div className="grid gap-3">
            <ChoiceCards label={t('browserPage.agent')} value={settings.agent} options={agents} onChange={(agent) => void save({ agent })} />
            <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{t('browserPage.agentHint')}</p>
            <p className="m-0 text-[12px] leading-5 text-[var(--text-secondary)]">
              {t('browserPage.agentNow', { browser: t(`browserPage.agentChoice.${settings.agent_now}Short`) })}
            </p>
            {settings.agent === 'playwright' && settings.agent_now !== 'playwright' && (
              <p className="m-0 text-[12px] leading-5 text-[var(--accent-warning)]">{t('browserPage.agentFallback')}</p>
            )}
          </div>
        )}
      </SettingsCard>

      <SettingsCard title={t('browserPage.where')} padded>
        {settings && (
          <div className="grid gap-3">
            <ChoiceCards label={t('browserPage.where')} value={settings.choice} options={choices} onChange={(choice) => void save({ choice })} />
            {settings.installed.length === 0 && <p className="m-0 text-[12px] text-[var(--text-muted)]">{t('browserPage.noneFound')}</p>}
            <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{t('browserPage.profileNote')}</p>
          </div>
        )}
      </SettingsCard>

      <SettingsCard title={t('browserPage.network')} padded>
        {settings && (
          <div className="grid gap-3">
            <ChoiceCards label={t('browserPage.network')} value={settings.network} options={presets} onChange={(network) => void save({ network })} />
            <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{t('browserPage.networkHint')}</p>
          </div>
        )}
      </SettingsCard>

      <SettingsCard title={t('browserPage.search')} padded>
        {settings && (
          <div className="grid gap-3">
            <ChoiceCards label={t('browserPage.search')} value={settings.search} options={engines} onChange={(search) => void save({ search })} />
            <p className="m-0 text-[12px] leading-5 text-[var(--text-muted)]">{t('browserPage.searchHint')}</p>
          </div>
        )}
      </SettingsCard>

      <SettingsCard title={t('browserPage.downloads')}>
        {settings && (
          <>
            <SettingRow title={t('browserPage.downloadsFolder')} hint={t('browserPage.downloadsHint')}>
              <span className="max-w-[320px] truncate font-mono text-[12px] text-[var(--text-secondary)]" title={settings.downloads.folder}>
                {settings.downloads.folder}
              </span>
              <StatusBadge tone={settings.downloads.custom ? 'ok' : 'muted'}>{settings.downloads.custom ? t('browserPage.custom') : t('browserPage.default')}</StatusBadge>
              {canBrowse && (
                <ActionButton type="button" tone="primary" onClick={() => void browse()}>
                  <FolderOpen theme="outline" size={14} /> {t('browserPage.browse')}
                </ActionButton>
              )}
              {settings.downloads.custom && (
                <ActionButton type="button" onClick={() => void save({ downloads: null })}>
                  {t('browserPage.reset')}
                </ActionButton>
              )}
            </SettingRow>
            <SettingRow title={t('browserPage.typed')}>
              <TextField label={t('browserPage.typed')} value={typed} onChange={setTyped} placeholder={settings.downloads.folder} mono width={320} />
              <ActionButton type="button" tone="primary" disabled={!typed.trim()} onClick={() => void useTyped()}>
                {t('browserPage.save')}
              </ActionButton>
            </SettingRow>
          </>
        )}
      </SettingsCard>
    </SettingsPage>
  )
}
