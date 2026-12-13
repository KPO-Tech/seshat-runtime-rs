import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useUserPreferences } from '@renderer/hooks/useUserPreferences'
import { Notice, SelectField, SettingRow, SettingsCard, SettingsPage, TextField } from '../../settings/kit'
import { MAX_TURNS, MIN_TURNS, choiceValue, parseChoice, parseTurns } from './agentSettings'
import { useModelChoices } from './useModelChoices'

/** Long tasks: how many steps a turn may take, the model a turn falls back to, and the model that summarizes a long conversation. */
export function AgentConfig() {
  const { t } = useTranslation('config')
  const { prefs, busy, error, save } = useUserPreferences()
  const { options, loading } = useModelChoices()
  const [turns, setTurns] = useState('')
  const [invalid, setInvalid] = useState(false)

  // The field shows what is stored, once it is read.
  const stored = prefs?.max_turns
  useEffect(() => {
    setTurns(typeof stored === 'number' ? String(stored) : '')
  }, [stored])

  const none = { value: '', label: t('agentPage.none') }
  const choices = [none, ...options]

  function commitTurns() {
    const value = parseTurns(turns)
    if (Number.isNaN(value)) {
      setInvalid(true)
      return
    }
    setInvalid(false)
    if (value !== (stored ?? null)) void save({ max_turns: value })
  }

  return (
    <SettingsPage id="agent">
      {error && <Notice tone="error">{error}</Notice>}
      <SettingsCard title={t('agentPage.turnsCard')}>
        <SettingRow title={t('agentPage.maxTurns')} hint={invalid ? t('agentPage.maxTurnsInvalid', { min: MIN_TURNS, max: MAX_TURNS }) : t('agentPage.maxTurnsHint', { min: MIN_TURNS, max: MAX_TURNS })}>
          <div onBlur={commitTurns} onKeyDown={(event) => event.key === 'Enter' && commitTurns()}>
            <TextField label={t('agentPage.maxTurns')} value={turns} onChange={setTurns} placeholder={t('agentPage.maxTurnsDefault')} width={140} />
          </div>
        </SettingRow>
      </SettingsCard>
      <SettingsCard title={t('agentPage.modelsCard')}>
        <SettingRow title={t('agentPage.fallback')} hint={loading && options.length === 0 ? t('agentPage.loading') : t('agentPage.fallbackHint')}>
          <div className="w-[320px] max-w-full">
            <SelectField
              value={choiceValue(prefs?.fallback_model)}
              options={choices}
              disabled={busy}
              onChange={(value) => void save({ fallback_model: parseChoice(value) })}
              compact
            />
          </div>
        </SettingRow>
        <SettingRow title={t('agentPage.summary')} hint={loading && options.length === 0 ? t('agentPage.loading') : t('agentPage.summaryHint')}>
          <div className="w-[320px] max-w-full">
            <SelectField
              value={choiceValue(prefs?.summary_model)}
              options={choices}
              disabled={busy}
              onChange={(value) => void save({ summary_model: parseChoice(value) })}
              compact
            />
          </div>
        </SettingRow>
      </SettingsCard>
    </SettingsPage>
  )
}
