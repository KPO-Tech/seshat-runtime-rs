import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ANALYTICS_SERVER_ID, privacyOf, withPrivacy, type PrivacyMode } from '@renderer/analytics/privacyMode'
import { fetchMCPServers, reloadMCPServers, updateMCPServer } from '../config/mcp/mcpApi'
import type { MCPServer } from '../config/mcp/mcpTypes'
import { Notice, SettingRow, SettingsCard, Toggle } from './kit'

/** Seshat Analytics: whether the model sees the first rows of a result (data that is not sensitive) or only its shape (the default). */
export function AnalyticsPrivacyCard() {
  const { t } = useTranslation('settings')
  const [server, setServer] = useState<MCPServer | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    fetchMCPServers()
      .then((all) => setServer(all.find((entry) => entry.id === ANALYTICS_SERVER_ID) ?? null))
      .catch(() => setServer(null))
  }, [])

  if (!server) return null
  const mode = privacyOf(server.args)

  async function change(next: PrivacyMode) {
    if (!server) return
    setBusy(true)
    setError(null)
    try {
      const saved = await updateMCPServer(server.id, { ...server, args: withPrivacy(server.args, next) })
      await reloadMCPServers()
      setServer(saved)
    } catch (err) {
      setError(err instanceof Error ? err.message : t('dataControls.analyticsPrivacyFailed'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      {error && <Notice tone="error">{error}</Notice>}
      <SettingsCard>
        <SettingRow title={t('dataControls.analyticsPrivacy')} hint={mode === 'rows' ? t('dataControls.analyticsPrivacyRows') : t('dataControls.analyticsPrivacyShape')}>
          <span className={busy ? 'pointer-events-none opacity-50' : undefined}>
            <Toggle label={t('dataControls.analyticsPrivacy')} enabled={mode === 'rows'} onChange={(on) => void change(on ? 'rows' : 'shape')} />
          </span>
        </SettingRow>
      </SettingsCard>
    </>
  )
}
