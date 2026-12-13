import { useEffect, useState } from 'react'
import { ActionButton, StatusBadge, Toggle } from '../../settings/kit'
import { testSearchProvider, updateSearchProvider } from './webSearchApi'
import type { ProviderTestState, SearchProviderConfig } from './webSearchTypes'
import { providerStatus } from './webSearchUtils'
import { WebSearchProviderIcon } from './WebSearchProviderIcon'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'
import { Down } from '@icon-park/react'

type SearchProviderCardProps = {
  provider: SearchProviderConfig
  onSaved: (provider: SearchProviderConfig) => void
}

/** One search provider: its switch, its credentials and a test, in a card of its own. */
export function SearchProviderCard({ provider, onSaved }: SearchProviderCardProps) {
  const { t } = useTranslation('config')
  const [enabled, setEnabled] = useState(provider.enabled)
  const [apiKey, setApiKey] = useState('')
  const [baseUrl, setBaseUrl] = useState(provider.base_url || provider.default_base_url || '')
  const [authUsername, setAuthUsername] = useState(provider.auth_username || '')
  const [authPassword, setAuthPassword] = useState('')
  const [apiKeyChanged, setApiKeyChanged] = useState(false)
  // The SearXNG user name and password change apart: a new user name must not send an empty password over the saved one.
  const [usernameChanged, setUsernameChanged] = useState(false)
  const [passwordChanged, setPasswordChanged] = useState(false)
  const [clientIdChanged, setClientIdChanged] = useState(false)
  const isResearch = provider.kind === 'research'
  const isReddit = provider.provider === 'reddit'
  const isSearxng = provider.provider === 'searxng'
  const isKeyless = provider.provider === 'keyless'
  // The free plan as the page's language says it, else as the host does.
  const freeTier = provider.free_tier
    ? t(`webSearch.freeTier.${provider.provider}`, { defaultValue: provider.free_tier })
    : ''
  const [dirty, setDirty] = useState(false)
  const [saving, setSaving] = useState(false)
  const [testing, setTesting] = useState<ProviderTestState>('idle')
  // SearXNG's login is folded under "More options" (14.17d): most instances need only their address. Folded again when the
  // page is left, as the card's state goes with it.
  const [moreOptions, setMoreOptions] = useState(false)
  const [message, setMessage] = useState('')

  useEffect(() => {
    setEnabled(provider.enabled)
    setBaseUrl(provider.base_url || provider.default_base_url || '')
    setAuthUsername(provider.auth_username || '')
  }, [provider])

  const status = providerStatus({ ...provider, enabled }, t)

  /** What was typed in the secret field (the key, or SearXNG's password), or nothing when it was left alone. */
  function typedSecret() {
    if (isSearxng) return passwordChanged ? authPassword : undefined
    return apiKeyChanged ? apiKey : undefined
  }

  function markDirty() {
    setDirty(true)
    setTesting('idle')
    setMessage('')
  }

  async function handleSave() {
    if (saving) return
    setSaving(true)
    setMessage('')
    try {
      const updated = await updateSearchProvider(provider.provider, {
        enabled,
        api_key: typedSecret(),
        base_url: provider.requires_base_url || baseUrl ? baseUrl : undefined,
        auth_username: usernameChanged || clientIdChanged ? authUsername : undefined
      })
      setDirty(false)
      setApiKey('')
      setAuthPassword('')
      setApiKeyChanged(false)
      setUsernameChanged(false)
      setPasswordChanged(false)
      setClientIdChanged(false)
      onSaved(updated)
    } catch (err) {
      setMessage(err instanceof Error ? err.message : 'Failed to save provider.')
    } finally {
      setSaving(false)
    }
  }

  async function handleTest() {
    setTesting('running')
    setMessage('')
    try {
      const result = await testSearchProvider(provider.provider, {
        api_key: typedSecret(),
        base_url: baseUrl || undefined,
        auth_username: usernameChanged || clientIdChanged ? authUsername : undefined
      })
      setTesting(result.ok ? 'ok' : 'error')
      const connected = t('webSearch.searchProviderCard.connectedIn', { ms: result.latency_ms })
      // A test never saves: when something typed is still unsaved, the message says so, so a working key is not mistaken for a kept one.
      setMessage(result.ok ? (dirty ? `${connected} · ${t('webSearch.searchProviderCard.testedNotSaved')}` : connected) : result.error || 'Provider test failed.')
    } catch (err) {
      setTesting('error')
      setMessage(err instanceof Error ? err.message : 'Provider test failed.')
    }
  }

  // A SearXNG behind a login takes a password; one open to its network takes none: its login is under "More options".
  const showsSecret = provider.requires_api_key && !isSearxng
  const fromEnvironment = provider.source === 'environment'
  const secretPlaceholder = provider.has_api_key
    ? fromEnvironment ? t('webSearch.searchProviderCard.fromTheEnvironment') : t('webSearch.searchProviderCard.saved')
    : provider.requires_api_key ? t('webSearch.searchProviderCard.required') : t('webSearch.searchProviderCard.optional')
  const credentialLabel = isSearxng ? t('webSearch.searchProviderCard.password') : isReddit ? t('webSearch.searchProviderCard.clientSecret') : t('webSearch.searchProviderCard.apiKey')
  const hasActions = !isResearch || dirty

  return (
    <section className="flex min-w-0 flex-col rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <WebSearchProviderIcon provider={provider.provider} label={provider.label} size={32} />
          <div className="min-w-0">
            <h2 className="m-0 truncate text-[14px] font-semibold text-[var(--text-primary)]">{provider.label}</h2>
            <div className="mt-1">
              <StatusBadge tone={status.tone === 'success' ? 'ok' : status.tone}>{status.label}</StatusBadge>
            </div>
          </div>
        </div>
        <Toggle
          label={t('webSearch.searchProviderCard.enable', { name: provider.label })}
          enabled={enabled}
          onChange={(next) => {
            setEnabled(next)
            markDirty()
          }}
        />
      </div>

      {isKeyless && (
        <p className="m-0 mt-3 text-[12.5px] leading-relaxed text-[var(--text-muted)]">
          {t('webSearch.searchProviderCard.keylessCovers')}
        </p>
      )}
      {provider.signup_url && (
        <div className="mt-3 flex min-w-0 items-center justify-between gap-3">
          <span className="min-w-0 text-[12px] text-[var(--text-muted)]">
            {freeTier && (
              <>
                <span className="font-semibold">{t('webSearch.searchProviderCard.freePlan')}:</span> {freeTier}
              </>
            )}
          </span>
          <button
            type="button"
            onClick={() => void native?.openExternal?.(provider.signup_url!)}
            className="shrink-0 cursor-pointer border-0 bg-transparent text-[12px] font-semibold text-[var(--accent-text)] hover:underline"
          >
            {t('webSearch.searchProviderCard.getFreeKey')}
          </button>
        </div>
      )}

      <div className="mt-4 grid gap-3">
        {showsSecret && (
          <Field label={credentialLabel}>
            <Input
              label={credentialLabel}
              type="password"
              value={isSearxng ? authPassword : apiKey}
              onChange={(value) => {
                if (isSearxng) {
                  setAuthPassword(value)
                  setPasswordChanged(true)
                } else {
                  setApiKey(value)
                  setApiKeyChanged(true)
                  // A key typed is a key to use: the provider is switched on with it (Save keeps both).
                  if (value.trim()) setEnabled(true)
                }
                markDirty()
              }}
              placeholder={secretPlaceholder}
            />
          </Field>
        )}
        {isReddit && (
          <Field label={t('webSearch.searchProviderCard.clientId')}>
            <Input
              label={t('webSearch.searchProviderCard.clientId')}
              value={authUsername}
              onChange={(value) => {
                setAuthUsername(value)
                setClientIdChanged(true)
                markDirty()
              }}
              placeholder={t('webSearch.searchProviderCard.redditAppClientId')}
            />
          </Field>
        )}
        {provider.requires_base_url && (
          <Field label={t('webSearch.searchProviderCard.baseUrl')}>
            <Input
              label={t('webSearch.searchProviderCard.baseUrl')}
              value={baseUrl}
              onChange={(value) => {
                setBaseUrl(value)
                markDirty()
              }}
              placeholder={provider.default_base_url || 'https://...'}
              mono
            />
          </Field>
        )}
        {isSearxng && (
          <>
            <button
              type="button"
              aria-expanded={moreOptions}
              onClick={() => setMoreOptions((open) => !open)}
              className="flex w-fit cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              <Down size={12} className={`transition-transform duration-150 ${moreOptions ? 'rotate-180' : ''}`} />
              {t('webSearch.searchProviderCard.moreOptions')}
            </button>
            {moreOptions && (
              <>
                <Field label={t('webSearch.searchProviderCard.username')}>
                  <Input
                    label={t('webSearch.searchProviderCard.username')}
                    value={authUsername}
                    onChange={(value) => {
                      setAuthUsername(value)
                      setUsernameChanged(true)
                      markDirty()
                    }}
                    placeholder={t('webSearch.searchProviderCard.optional')}
                  />
                </Field>
                <Field label={t('webSearch.searchProviderCard.password')}>
                  <Input
                    label={t('webSearch.searchProviderCard.password')}
                    type="password"
                    value={authPassword}
                    onChange={(value) => {
                      setAuthPassword(value)
                      setPasswordChanged(true)
                      markDirty()
                    }}
                    placeholder={provider.has_api_key ? t('webSearch.searchProviderCard.saved') : t('webSearch.searchProviderCard.optional')}
                  />
                </Field>
              </>
            )}
          </>
        )}
      </div>

      {(hasActions || message) && (
        <div className="mt-4 flex min-h-9 items-center justify-between gap-3">
          <span className={`min-w-0 truncate text-[12px] ${testing === 'error' || (dirty && message) ? 'text-[var(--accent-danger)]' : 'text-[var(--text-muted)]'}`}>{message}</span>
          <div className="flex shrink-0 items-center gap-2">
            {!isResearch && (
              <ActionButton type="button" onClick={() => void handleTest()} disabled={testing === 'running' || saving}>
                {testing === 'running' ? t('webSearch.searchProviderCard.testing') : t('webSearch.searchProviderCard.test')}
              </ActionButton>
            )}
            {dirty && (
              <ActionButton type="button" tone="primary" onClick={() => void handleSave()} disabled={saving}>
                {saving ? t('webSearch.searchProviderCard.saving') : t('webSearch.searchProviderCard.save')}
              </ActionButton>
            )}
          </div>
        </div>
      )}
    </section>
  )
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="grid min-w-0 gap-1.5">
      <span className="text-[12px] font-semibold text-[var(--text-muted)]">{label}</span>
      {children}
    </label>
  )
}

function Input({ label, value, onChange, placeholder, type = 'text', mono = false }: { label: string; value: string; onChange: (value: string) => void; placeholder?: string; type?: 'text' | 'password'; mono?: boolean }) {
  return (
    <input
      type={type}
      value={value}
      aria-label={label}
      placeholder={placeholder}
      onChange={(event) => onChange(event.target.value)}
      className={`h-9 w-full min-w-0 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 text-[12.5px] text-[var(--text-primary)] outline-none placeholder:text-[var(--text-faint)] focus:border-[var(--accent-primary)] ${mono ? 'font-mono' : ''}`}
    />
  )
}
