// Where Seshat Studio is installed on GitHub (22.1c): the offer to install it, the accounts and their repositories, and whether the
// person's projects are among them. Choosing is done on GitHub's own pages; this panel follows what changes there.
import { Lock } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { ErrorNote, PrimaryAction } from '../panels/formParts'
import type { GitHubInstallation, GitHubProjectAccess } from './githubApi'
import { installationSummary } from './githubView'
import { openInBrowser } from './openInBrowser'
import { Picture } from './Picture'
import { useGitHubInstallations } from './useGitHubInstallations'

const SECONDARY = 'h-7 shrink-0 rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 text-[11.5px] font-semibold text-[var(--text-secondary)] hover:bg-[var(--surface-muted)]'
const NOTE = 'm-0 text-[11.5px] leading-[17px] text-[var(--text-muted)]'
const CARD = 'min-w-0 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 py-2.5'
const HEADING = 'm-0 text-[10.5px] font-semibold uppercase tracking-[0.09em] text-[var(--text-secondary)]'

export function GitHubRepositories({ onFailure }: { onFailure: () => void }) {
  const { t } = useTranslation('plugins')
  const state = useGitHubInstallations(onFailure)
  const data = state.data

  // The person goes to GitHub: from then on the page looks for what changed there.
  const goTo = (url: string) => {
    state.watch()
    void openInBrowser(url)
  }

  return (
    <div className="grid grid-cols-[minmax(0,1fr)] gap-2">
      <div className="flex items-center justify-between gap-2">
        <h3 className={HEADING}>{t('plugins.github.access.title')}</h3>
        <button type="button" className={SECONDARY} onClick={() => void state.reload()}>{t('plugins.github.access.refresh')}</button>
      </div>
      {!data && !state.error && <p className={NOTE}>{t('plugins.github.access.reading')}</p>}
      <ErrorNote message={state.error} />
      {data && data.installations.length === 0 && data.install_url && (
        <div className={`${CARD} grid gap-2`}>
          <p className="m-0 text-[12px] leading-[18px] text-[var(--text-secondary)]">{t('plugins.github.access.none')}</p>
          <div>
            <PrimaryAction onClick={() => goTo(data.install_url!)}>{t('plugins.github.access.install')}</PrimaryAction>
          </div>
        </div>
      )}
      {data?.installations.map((installation) => (
        <Installation key={installation.id} installation={installation} onManage={() => goTo(installation.manage_url)} />
      ))}
      {data && data.installations.length > 0 && data.install_url && (
        <div>
          <button type="button" className={SECONDARY} onClick={() => goTo(data.install_url!)}>{t('plugins.github.access.addAccount')}</button>
        </div>
      )}
      {/* It keeps looking after a change, for the next one, but says it is waiting only until the first. */}
      {state.watching && !state.changed && <p className={NOTE} role="status">{t('plugins.github.access.watching')}</p>}
      {state.changed && <p className="m-0 text-[11.5px] font-semibold text-[var(--accent-success)]" role="status">{t('plugins.github.access.updated')}</p>}
      {data && <p className={NOTE}>{t('plugins.github.access.organizationNote')}</p>}
      {data && data.projects.length > 0 && <Projects projects={data.projects} onGrant={goTo} />}
    </div>
  )
}

function Installation({ installation, onManage }: { installation: GitHubInstallation; onManage: () => void }) {
  const { t } = useTranslation('plugins')
  const troubled = installation.suspended || Boolean(installation.problem)
  return (
    <div className={CARD}>
      <div className="flex items-center gap-2.5">
        <Picture url={installation.avatar_url} name={installation.account} className="size-7" />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[12.5px] font-semibold text-[var(--text-primary)]">{installation.account}</div>
          <div className={`truncate text-[11px] ${troubled ? 'text-[var(--accent-danger)]' : 'text-[var(--text-muted)]'}`} title={installation.problem}>
            {t(installation.organization ? 'plugins.github.access.organization' : 'plugins.github.access.personal')} · {installationSummary(installation, t)}
          </div>
        </div>
        <button type="button" className={SECONDARY} onClick={onManage} aria-label={t('plugins.github.access.manageNamed', { account: installation.account })}>
          {t('plugins.github.access.manage')}
        </button>
      </div>
      {installation.repositories.length > 0 && (
        <details className="mt-1.5">
          <summary className="cursor-pointer text-[11.5px] text-[var(--text-secondary)]">{t('plugins.github.access.showRepositories')}</summary>
          <ul className="m-0 mt-1.5 grid max-h-44 list-none grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-x-4 gap-y-1 overflow-y-auto p-0">
            {installation.repositories.map((repository) => (
              <li key={repository.full_name} className="flex items-center gap-1.5 text-[11.5px] text-[var(--text-muted)]">
                <span className="min-w-0 truncate" title={repository.full_name}>{repository.full_name}</span>
                {repository.private && (
                  <span className="flex shrink-0" title={t('plugins.github.access.private')} aria-label={t('plugins.github.access.private')}>
                    <Lock theme="outline" size={11} />
                  </span>
                )}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  )
}

function Projects({ projects, onGrant }: { projects: GitHubProjectAccess[]; onGrant: (url: string) => void }) {
  const { t } = useTranslation('plugins')
  return (
    <>
      <h3 className={`${HEADING} mt-1.5`}>{t('plugins.github.access.projects')}</h3>
      <ul className={`${CARD} m-0 grid list-none grid-cols-[minmax(0,1fr)] gap-2`}>
        {projects.map((project) => (
          <li key={project.project} className="flex items-center gap-2">
            <div className="min-w-0 flex-1">
              <div className="truncate text-[12px] font-semibold text-[var(--text-primary)]">{project.name}</div>
              <div className="truncate text-[11px] text-[var(--text-muted)]" title={project.repository}>{project.repository}</div>
            </div>
            <span className={`shrink-0 text-[11px] ${project.reachable ? 'text-[var(--accent-success)]' : 'text-[var(--accent-warning)]'}`}>
              {t(project.reachable ? 'plugins.github.access.reachable' : 'plugins.github.access.notReachable')}
            </span>
            {!project.reachable && project.grant_url && (
              <button type="button" className={SECONDARY} onClick={() => onGrant(project.grant_url!)}>{t('plugins.github.access.give')}</button>
            )}
          </li>
        ))}
      </ul>
    </>
  )
}
