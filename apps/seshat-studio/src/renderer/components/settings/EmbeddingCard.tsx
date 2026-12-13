import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api } from '@renderer/api/client'
import { useUserPreferences } from '@renderer/hooks/useUserPreferences'
import { useProviders } from '@renderer/hooks/useProviders'
import { useProvidersStore } from '@renderer/stores/providers'
import { ActionButton, SelectField, SettingRow, SettingsCard } from './kit'
import { embeddingChoice, embeddingProviders, embeddingSuggestions, sendsMemoriesAway } from './embeddingSettings'

type Check = { ok: true; dims: number; millis: number }
type Outcome = { tone: 'ok'; text: string } | { tone: 'error'; text: string } | null

/** The memory search by meaning (phase 20.3): the model that turns memories and questions into vectors, a local Ollama or a provider, tested before it is kept. */
export function EmbeddingCard() {
  const { t } = useTranslation('settings')
  const { prefs, busy, save } = useUserPreferences()
  useProviders()
  const providers = useProvidersStore((state) => state.providers)
  const usable = useMemo(() => embeddingProviders(providers), [providers])
  const [providerId, setProviderId] = useState('')
  const [model, setModel] = useState('')
  const [testing, setTesting] = useState(false)
  const [outcome, setOutcome] = useState<Outcome>(null)

  // The fields show what is stored, once it is read.
  const stored = prefs?.embedding_model
  useEffect(() => {
    setProviderId(stored?.provider ?? '')
    setModel(stored?.model ?? '')
  }, [stored?.provider, stored?.model])

  const provider = usable.find((entry) => entry.id === providerId)
  const choice = embeddingChoice(providerId, model)
  const unchanged = choice !== null && stored?.provider === choice.provider && stored?.model === choice.model

  async function testAndUse() {
    if (!choice) return
    setTesting(true)
    setOutcome(null)
    try {
      const found = await api.post<Check>('/settings/embedding/check', { provider: choice.provider, model_id: choice.model })
      await save({ embedding_model: choice })
      setOutcome({ tone: 'ok', text: t('memories.embedding.works', { dims: found.dims, millis: found.millis }) })
    } catch (error) {
      setOutcome({ tone: 'error', text: error instanceof Error ? error.message : String(error) })
    } finally {
      setTesting(false)
    }
  }

  async function turnOff() {
    setOutcome(null)
    await save({ embedding_model: null })
    setProviderId('')
    setModel('')
  }

  const options = [{ value: '', label: t('memories.embedding.none') }, ...usable.map((entry) => ({ value: entry.id, label: entry.name }))]

  return (
    <SettingsCard title={t('memories.embedding.card')} padded>
      <div className="grid gap-1">
        <SettingRow title={t('memories.embedding.provider')} hint={t('memories.embedding.providerHint')}>
          <div className="w-[320px] max-w-full">
            <SelectField value={providerId} options={options} disabled={busy || testing} onChange={(value) => { setProviderId(value); setOutcome(null) }} compact />
          </div>
        </SettingRow>
        <SettingRow title={t('memories.embedding.model')} hint={stored ? t('memories.embedding.on', { model: stored.model }) : t('memories.embedding.off')}>
          <div className="flex flex-wrap items-center justify-end gap-2">
            <input
              list="embedding-models"
              value={model}
              disabled={!providerId || busy || testing}
              aria-label={t('memories.embedding.model')}
              placeholder={embeddingSuggestions(provider)[0] ?? ''}
              onChange={(event) => { setModel(event.target.value); setOutcome(null) }}
              onKeyDown={(event) => event.key === 'Enter' && choice && !testing && void testAndUse()}
              style={{ width: 240 }}
              className="h-9 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[12.5px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-faint)] focus:border-[var(--accent-primary)] disabled:opacity-50"
            />
            <datalist id="embedding-models">
              {embeddingSuggestions(provider).map((name) => (
                <option key={name} value={name} />
              ))}
            </datalist>
            <ActionButton type="button" onClick={() => void testAndUse()} disabled={!choice || unchanged || testing || busy}>
              {testing ? t('memories.embedding.testing') : t('memories.embedding.testAndUse')}
            </ActionButton>
            {stored && (
              <ActionButton type="button" onClick={() => void turnOff()} disabled={testing || busy}>
                {t('memories.embedding.turnOff')}
              </ActionButton>
            )}
          </div>
        </SettingRow>
        {sendsMemoriesAway(provider) && <p className="m-0 px-1 text-[12.5px] leading-[19px] text-[var(--accent-danger)]">{t('memories.embedding.sendsAway', { name: provider?.name })}</p>}
        {outcome && (
          <p role="status" className={`m-0 px-1 text-[12.5px] font-semibold ${outcome.tone === 'ok' ? 'text-[var(--accent-success)]' : 'text-[var(--accent-danger)]'}`}>
            {outcome.text}
          </p>
        )}
      </div>
    </SettingsCard>
  )
}
