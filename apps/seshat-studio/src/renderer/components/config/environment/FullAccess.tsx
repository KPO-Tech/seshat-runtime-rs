import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { useUIStore } from '@renderer/stores/ui'
import { Notice, SettingRow, SettingsCard, Toggle } from '../../settings/kit'

/**
 * Full access: the agent asks about nothing but the removal of a home, a drive or a system folder (27.4). It is turned on
 * here first, with its warning, before the mode can be chosen from a conversation; turning it off sends the conversations
 * that were in it back to the autonomous mode.
 */
export function FullAccess() {
  const { t } = useTranslation('config')
  const enabled = useUIStore((s) => s.fullAccessEnabled)
  const setEnabled = useUIStore((s) => s.setFullAccessEnabled)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    api
      .get<{ full_access_enabled?: boolean }>('/users/me/preferences')
      .then((prefs) => setEnabled(prefs.full_access_enabled === true))
      .catch(() => {})
  }, [setEnabled])

  async function change(next: boolean) {
    setBusy(true)
    setError(null)
    try {
      const current = await api.get<Record<string, unknown>>('/users/me/preferences')
      const saved = await api.put<{ full_access_enabled?: boolean }>('/users/me/preferences', { ...current, full_access_enabled: next })
      setEnabled(saved.full_access_enabled === true)
    } catch (err) {
      setError(err instanceof Error ? err.message : t('environment.fullAccess.notSaved'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <SettingsCard title={t('environment.fullAccess.title')}>
      <SettingRow title={t('environment.fullAccess.allow')} hint={t('environment.fullAccess.warning')}>
        <Toggle label={t('environment.fullAccess.allow')} enabled={enabled} onChange={(next) => { if (!busy) void change(next) }} />
      </SettingRow>
      {error && <Notice tone="error">{error}</Notice>}
    </SettingsCard>
  )
}
