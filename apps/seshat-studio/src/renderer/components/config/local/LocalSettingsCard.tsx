import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ActionButton, Notice, SettingRow, SettingsCard, TextField, Toggle } from '../../settings/kit'
import { fetchLocalSettings, saveLocalSettings } from './localApi'
import type { LocalSettings } from './localTypes'

/** Where the models are kept, where llama-server is, whether it starts with the app, and the Hugging Face token. */
export function LocalSettingsCard({ onChanged }: { onChanged: () => void }) {
  const { t } = useTranslation('config')
  const [settings, setSettings] = useState<LocalSettings>({ models_dir: '', llama_server_path: '', llama_autostart: true })
  const [token, setToken] = useState('')
  const [message, setMessage] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null)

  useEffect(() => {
    void fetchLocalSettings()
      .then(setSettings)
      .catch((err) => setMessage({ tone: 'error', text: err instanceof Error ? err.message : t('local.loadFailed') }))
  }, [t])

  async function save(params: Parameters<typeof saveLocalSettings>[0], done: string) {
    setMessage(null)
    try {
      setSettings(await saveLocalSettings(params))
      if (params.hub_token !== undefined) setToken('')
      setMessage({ tone: 'ok', text: done })
      onChanged()
    } catch (err) {
      setMessage({ tone: 'error', text: err instanceof Error ? err.message : t('local.saveFailed') })
    }
  }

  return (
    <>
      {message && <Notice tone={message.tone}>{message.text}</Notice>}
      <SettingsCard title={t('local.settings.title')}>
        <SettingRow title={t('local.settings.folder')} hint={t('local.settings.folderHint')}>
          <div className="flex items-center gap-2">
            <TextField label={t('local.settings.folder')} value={settings.models_dir} onChange={(value) => setSettings({ ...settings, models_dir: value })} mono width={340} />
            <ActionButton type="button" onClick={() => void save({ models_dir: settings.models_dir }, t('local.settings.folderSaved'))}>
              {t('local.save')}
            </ActionButton>
          </div>
        </SettingRow>
        <SettingRow title={t('local.settings.llama')} hint={t('local.settings.llamaHint')}>
          <div className="flex items-center gap-2">
            <TextField label={t('local.settings.llama')} value={settings.llama_server_path} onChange={(value) => setSettings({ ...settings, llama_server_path: value })} mono width={340} />
            <ActionButton type="button" onClick={() => void save({ llama_server_path: settings.llama_server_path }, t('local.settings.llamaSaved'))}>
              {t('local.save')}
            </ActionButton>
          </div>
        </SettingRow>
        <SettingRow title={t('local.settings.autostart')} hint={t('local.settings.autostartHint')}>
          <Toggle label={t('local.settings.autostart')} enabled={settings.llama_autostart} onChange={(enabled) => void save({ llama_autostart: enabled }, t('local.settings.autostartSaved'))} />
        </SettingRow>
        <SettingRow title={t('local.settings.token')} hint={t('local.settings.tokenHint')}>
          <div className="flex items-center gap-2">
            <TextField label={t('local.settings.token')} type="password" value={token} onChange={setToken} placeholder="hf_…" width={340} />
            <ActionButton type="button" onClick={() => void save({ hub_token: token }, token.trim() ? t('local.settings.tokenSaved') : t('local.settings.tokenCleared'))}>
              {t('local.save')}
            </ActionButton>
          </div>
        </SettingRow>
      </SettingsCard>
    </>
  )
}
