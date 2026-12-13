import { useCallback, useEffect, useMemo, useState } from 'react'
import { Plus, Refresh } from '@icon-park/react'
import { ActionButton, Notice, SettingsPage, StatusBadge } from '../../settings/kit'
import { ProviderEmptyState } from './ProviderEmptyState'
import { AddProviderDialog } from './AddProviderDialog'
import { ProviderCard, type TestResult } from './ProviderCard'
import {
  deleteProviderSetting,
  fetchProviderChoices,
  fetchProviderModels,
  fetchProviderSettings,
  fetchSystemStatus,
  setDefaultProvider,
  syncProviderModels,
  updateProviderSetting
} from './providerApi'
import type { ProviderChoice, ProviderModel, ProviderSetting } from './providerTypes'
import { buildProviderRows, isCodexProvider, upsertProviderSetting } from './providerUtils'
import { useTranslation } from 'react-i18next'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'

/** The providers of the assistant: each one as a card with its key, its state, a test and its default model. */
export function ProvidersConfig() {
  const { t } = useTranslation('config')
  const [catalog, setCatalog] = useState<ProviderChoice[]>([])
  const [settings, setSettings] = useState<ProviderSetting[]>([])
  const [systemMode, setSystemMode] = useState<'standalone' | 'connected' | null>(null)
  const [models, setModels] = useState<Record<string, ProviderModel[]>>({})
  const [tests, setTests] = useState<Record<string, TestResult>>({})
  const [adding, setAdding] = useState<{ provider?: string } | null>(null)
  const [loading, setLoading] = useState(true)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    setLoading(true)
    setError(null)
    try {
      const [nextCatalog, nextSettings, status] = await Promise.all([fetchProviderChoices(), fetchProviderSettings(), fetchSystemStatus().catch(() => null)])
      const localMode = status?.mode !== 'connected'
      setCatalog(nextCatalog)
      setSettings(localMode ? nextSettings : nextSettings.filter((setting) => !isCodexProvider(setting.provider)))
      setSystemMode(status?.mode ?? 'standalone')
      // The models of every provider that is set up, so that the cards can name them and offer a default.
      void Promise.all(
        (localMode ? nextSettings : nextSettings.filter((setting) => !isCodexProvider(setting.provider))).map((setting) =>
          fetchProviderModels(setting.id).then((list) => setModels((current) => ({ ...current, [setting.id]: list })), () => undefined)
        )
      )
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load the providers.')
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  const visibleCatalog = useMemo(() => (systemMode === 'connected' ? catalog.filter((entry) => !isCodexProvider(entry.id)) : catalog), [catalog, systemMode])
  const rows = useMemo(() => buildProviderRows(visibleCatalog, settings), [visibleCatalog, settings])
  // The providers that are set up come first, the default one at the top.
  const ordered = useMemo(() => [...rows].sort((a, b) => Number(Boolean(b.setting?.is_default)) - Number(Boolean(a.setting?.is_default)) || Number(Boolean(b.setting)) - Number(Boolean(a.setting))), [rows])

  async function run(id: string, action: () => Promise<void>, failure: string) {
    setBusyId(id)
    setError(null)
    try {
      await action()
    } catch (err) {
      setError(err instanceof Error ? err.message : failure)
    } finally {
      setBusyId(null)
    }
  }

  // A test is the list of models asked of the provider: it answers only if the key and the address are good.
  async function test(setting: ProviderSetting) {
    setTests((current) => ({ ...current, [setting.id]: { state: 'testing' } }))
    try {
      const list = await syncProviderModels(setting.id)
      setModels((current) => ({ ...current, [setting.id]: list }))
      setTests((current) => ({ ...current, [setting.id]: { state: 'ok', models: list.length } }))
    } catch (err) {
      setTests((current) => ({ ...current, [setting.id]: { state: 'failed', message: err instanceof Error ? err.message : 'The provider did not answer.' } }))
    }
  }

  async function testAll() {
    await Promise.all(settings.map((setting) => test(setting)))
  }

  const active = settings.filter((setting) => setting.has_api_key || setting.connection_status === 'connected').length

  return (
    <SettingsPage
      id="providers"
      badge={<StatusBadge tone={active > 0 ? 'ok' : 'muted'}>{`${active} connected`}</StatusBadge>}
      actions={
        <>
          <ActionButton type="button" onClick={() => void load()} disabled={loading} aria-label={t('providers.providersConfig.refresh')}>
            <Refresh theme="outline" size={14} />
            {t('providers.providersConfig.refresh')}
          </ActionButton>
          <ActionButton type="button" onClick={() => void testAll()} disabled={settings.length === 0}>
            {t('providers.providersConfig.testAll')}
          </ActionButton>
          <ActionButton type="button" tone="primary" onClick={() => setAdding({})}>
            <Plus theme="outline" size={14} />
            {t('providers.providersConfig.addProvider')}
          </ActionButton>
        </>
      }
    >
      {error && <Notice tone="error">{error}</Notice>}

      <div className="grid min-w-0 gap-3">
          {loading && rows.length === 0 ? (
            <ProviderEmptyState label={t('providers.providersConfig.loadingProviders')} />
          ) : ordered.length === 0 ? (
            <ProviderEmptyState label={t('providers.providersConfig.noProvidersYet')} />
          ) : (
            ordered.map((row) => (
              <ProviderCard
                key={row.id}
                row={row}
                models={row.setting ? models[row.setting.id] ?? [] : []}
                busy={row.setting?.id === busyId}
                test={row.setting ? tests[row.setting.id] : undefined}
                onSetUp={() => setAdding({ provider: row.provider })}
                onTest={(setting) => void test(setting)}
                onSetDefault={(setting) =>
                  void run(setting.id, async () => {
                    const updated = await setDefaultProvider(setting.id)
                    setSettings((current) => current.map((item) => ({ ...item, is_default: item.id === updated.id })))
                  }, 'Failed to set the default provider.')
                }
                onRemove={async (setting) => {
                  if (!(await confirmAction(t('providers.providersConfig.confirmRemove', { name: row.name })))) return
                  void run(setting.id, async () => {
                    await deleteProviderSetting(setting.id)
                    setSettings((current) => current.filter((item) => item.id !== setting.id))
                  }, 'Failed to remove the provider.')
                }}
                onToggleChat={(setting, inChat) =>
                  void run(setting.id, async () => {
                    const updated = await updateProviderSetting(setting.id, { in_chat: inChat })
                    setSettings((current) => upsertProviderSetting(current, updated))
                  }, 'Failed to change whether the chat offers this provider.')
                }
                onChangeSecret={(setting, change) =>
                  run(setting.id, async () => {
                    const updated = await updateProviderSetting(setting.id, change)
                    setSettings((current) => upsertProviderSetting(current, updated))
                  }, 'Failed to save the change.')
                }
                onProviderChanged={(setting) => {
                  if (!setting) return void load()
                  setSettings((current) => current.map((item) => (item.id === setting.id ? setting : item)))
                }}
                onError={setError}
              />
            ))
          )}
      </div>

      {adding && (
        <AddProviderDialog
          choices={visibleCatalog}
          initialProvider={adding.provider}
          onAdded={(created) => {
            setSettings((current) => upsertProviderSetting(current, created))
            void fetchProviderModels(created.id).then((list) => setModels((current) => ({ ...current, [created.id]: list })), () => undefined)
          }}
          onClose={() => setAdding(null)}
        />
      )}
    </SettingsPage>
  )
}
