import type { LocalConnector } from './api/localConnectorsApi'
import { BrandIcon } from './catalog/BrandIcon'
import { categoryLabel } from './connectorGroups'
import { LocalConnectorPanel } from './panels/LocalConnectorPanel'
import { GitHubAgent } from './github/GitHubAgent'
import { GitHubConnection } from './github/GitHubConnection'
import type { GitHubAccountState } from './github/useGitHubAccount'
import { useTranslation } from 'react-i18next'

type Props = {
  connector: LocalConnector
  /** The person's GitHub account, shown on GitHub's plugin. */
  github: GitHubAccountState
  onChanged: () => void
  onClose: () => void
}

export function PluginDetailModal({ connector, github, onChanged, onClose }: Props) {
  const { t } = useTranslation('plugins')
  return (
    <div className="fixed inset-0 z-[80] flex items-center justify-center bg-black/55 p-6 backdrop-blur-sm" onMouseDown={onClose}>
      {/* As wide as the card of what changed (What's new): room for accounts, repositories and tools without crowding. */}
      <div
        className="relative flex max-h-full w-full max-w-[720px] flex-col overflow-hidden rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] shadow-[0_30px_80px_rgba(0,0,0,0.45)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <button type="button" onClick={onClose} aria-label={t('plugins.pluginDetailModal.close')} className="absolute right-4 top-4 flex size-8 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-[var(--surface-muted)] hover:text-[var(--text-primary)]">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" /></svg>
        </button>

        <div className="flex items-start gap-4 border-b border-[var(--border-soft)] px-6 pb-4 pt-5">
          <BrandIcon brand={connector.kind} title={connector.label} size={48} />
          <div className="min-w-0 pr-8">
            <h2 className="m-0 text-[19px] font-semibold leading-tight text-[var(--text-primary)]">{connector.label}</h2>
            <div className="mt-1 text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--accent-text)]">{categoryLabel(connector.category, t)}</div>
            <p className="m-0 mt-1.5 text-[13px] leading-[1.6] text-[var(--text-secondary)]">{connector.description}</p>
          </div>
        </div>

        <div className="no-scrollbar grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)] content-start gap-3 overflow-y-auto px-6 py-5">
          {connector.kind === 'github' ? (
            <>
              <section className="min-w-0 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-root)] p-3.5">
                <GitHubConnection state={github} />
              </section>
              {/* The same account serves the agent's tools; what the agent may do is chosen apart. */}
              <GitHubAgent connector={connector} github={github} onChanged={onChanged} />
            </>
          ) : (
            <section className="min-w-0 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-root)] p-3.5">
              <LocalConnectorPanel connector={connector} onChanged={onChanged} />
            </section>
          )}
        </div>
      </div>
    </div>
  )
}
