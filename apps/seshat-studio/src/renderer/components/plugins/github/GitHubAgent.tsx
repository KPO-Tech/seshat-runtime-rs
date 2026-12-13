// What the agent may do with the connected GitHub account (22.1d), apart from the connection: read it, or nothing. The same account
// serves it, so no key is ever typed here.
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { Toggle } from '@renderer/components/settings/kit/SettingsControls'
import { disconnectLocalConnector, type LocalConnector } from '../api/localConnectorsApi'
import { ErrorNote } from '../panels/formParts'
import { setGitHubAgent } from './githubApi'
import { agentView } from './githubView'
import type { GitHubAccountState } from './useGitHubAccount'

// The tools start just after the account is kept: how often the page looks for them, and how many times at most.
const LOOK_EVERY_MS = 2000
const LOOKS = 30

const CARD = 'min-w-0 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-root)] p-3.5'
const NOTE = 'm-0 text-[11.5px] leading-[17px] text-[var(--text-muted)]'
const SECONDARY = 'h-7 shrink-0 rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 text-[11.5px] font-semibold text-[var(--text-secondary)] hover:bg-[var(--surface-muted)] disabled:opacity-50'

export function GitHubAgent({ connector, github, onChanged }: { connector: LocalConnector; github: GitHubAccountState; onChanged: () => void }) {
  const { t } = useTranslation('plugins')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const view = agentView(github.status, connector)
  const changed = useRef(onChanged)
  changed.current = onChanged

  // Another account, or none: the connector is read again.
  const login = github.status?.account?.login ?? null
  useEffect(() => {
    changed.current()
  }, [login])

  const starting = view.name === 'starting'
  useEffect(() => {
    if (!starting) return
    let looks = 0
    const timer = window.setInterval(() => {
      looks += 1
      if (looks >= LOOKS) window.clearInterval(timer)
      changed.current()
    }, LOOK_EVERY_MS)
    return () => window.clearInterval(timer)
  }, [starting])

  async function run(action: () => Promise<unknown>) {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      await action()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      await github.reload()
      changed.current()
      setBusy(false)
    }
  }

  async function removeKey(question: string) {
    if (!(await confirmAction(question))) return
    await run(() => disconnectLocalConnector(connector.kind))
  }

  if (view.name === 'none') return null

  // A key typed before, with no account connected: it still serves, and can be removed. No new one is asked for.
  if (view.name === 'oldKey') {
    return (
      <section className={`${CARD} grid gap-2`}>
        <p className={NOTE}>{t('plugins.github.agent.oldKey')}</p>
        {connector.status === 'error' && <ErrorNote message={connector.last_error || t('plugins.github.agent.failed')} />}
        <div>
          <button type="button" className={SECONDARY} disabled={busy} onClick={() => void removeKey(t('plugins.github.agent.confirmRemoveKey'))}>
            {t('plugins.github.agent.removeKey')}
          </button>
        </div>
        <ErrorNote message={error} />
      </section>
    )
  }

  const reading = view.name !== 'off'
  return (
    <section className={`${CARD} grid gap-2`}>
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">{t('plugins.github.agent.allow')}</div>
          <p className={`${NOTE} mt-0.5`}>{t('plugins.github.agent.readOnly')}</p>
        </div>
        <Toggle label={t('plugins.github.agent.allow')} enabled={reading} onChange={(enabled) => void run(() => setGitHubAgent(enabled ? 'read_only' : 'off'))} />
      </div>
      {view.name === 'off' && <p className={NOTE} role="status">{t('plugins.github.agent.off')}</p>}
      {view.name === 'starting' && <p className={NOTE} role="status">{t('plugins.github.agent.starting')}</p>}
      {view.name === 'failed' && <ErrorNote message={view.why ? `${t('plugins.github.agent.failed')} (${view.why})` : t('plugins.github.agent.failed')} />}
      {view.name === 'ready' && (
        <details>
          <summary className="cursor-pointer text-[11.5px] font-semibold text-[var(--accent-success)]">{t('plugins.github.agent.tools', { count: view.tools.length })}</summary>
          <ul className="m-0 mt-1.5 grid max-h-40 list-none grid-cols-[repeat(auto-fill,minmax(200px,1fr))] gap-x-4 gap-y-1 overflow-y-auto p-0">
            {view.tools.map((tool) => (
              <li key={tool.name} className="truncate text-[11.5px] text-[var(--text-muted)]" title={tool.description}>{tool.name}</li>
            ))}
          </ul>
        </details>
      )}
      {connector.unused_key && (
        <p className={`${NOTE} flex flex-wrap items-center gap-2`}>
          {t('plugins.github.agent.unusedKey')}
          <button type="button" className={SECONDARY} disabled={busy} onClick={() => void removeKey(t('plugins.github.agent.confirmForgetKey'))}>
            {t('plugins.github.agent.forgetKey')}
          </button>
        </p>
      )}
      <ErrorNote message={error} />
    </section>
  )
}
