// The GitHub panel beside a conversation (22.2, 22.3): the repository of its project, and what the person reads of it.
import { useEffect, useState, type ReactNode } from 'react'
import { Github, Refresh } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { GitHubConnection } from '@renderer/components/plugins/github/GitHubConnection'
import { githubView } from '@renderer/components/plugins/github/githubView'
import { useGitHubAccount } from '@renderer/components/plugins/github/useGitHubAccount'
import { Picture } from '@renderer/components/plugins/github/Picture'
import { openInBrowser } from '@renderer/components/plugins/github/openInBrowser'
import { WindowCloseIcon, WindowMaximizeIcon } from '@renderer/components/ui/WindowControlIcon'
import { findStoredProject, projectIdForPath } from '@renderer/lib/projects'
import { useProjectsStore } from '@renderer/stores/projects'
import { useSessionStore } from '@renderer/stores/session'
import { useGitState } from '@renderer/hooks/useGitState'
import { fetchBranches, fetchRepository, type BranchesAnswer, type Repository, type RepositoryAnswer } from './githubRead'
import { placeUrl, preferredBranch, type Branches } from './panelView'
import { answersOf } from './readCache'
import { BUTTON, MUTED, Note, OnGitHub } from './parts'
import { firstSource, SourceView, type SourcePlace } from './SourceView'
import { firstPlace, IssuesView, PullsView, type ListPlace } from './ThreadViews'
import { firstHistory, HistoryView, type HistoryPlace } from './HistoryViews'
import { ActionsView, firstActions, ReleasesView, type ActionsPlace } from './CiViews'

const TABS = ['source', 'history', 'pulls', 'issues', 'actions', 'releases'] as const
type Tab = (typeof TABS)[number]

/** Where the person is in the panel, by project: closing the panel and opening it again comes back there. */
type Place = { tab: Tab; source: SourcePlace; history: HistoryPlace; pulls: ListPlace; issues: ListPlace; actions: ActionsPlace }
const places = new Map<string, Place>()
const start: Place = { tab: 'pulls', source: firstSource, history: firstHistory, pulls: firstPlace, issues: firstPlace, actions: firstActions }

type Props = { sessionId: string; isMaximized: boolean; onClose: () => void; onToggleMaximize: () => void }

const ICON_BUTTON = 'flex size-7 cursor-pointer items-center justify-center rounded-[7px] border-0 bg-transparent text-app-text-secondary hover:bg-[var(--surface-hover)] hover:text-app-text'

export function GitHubPanel({ sessionId, isMaximized, onClose, onToggleMaximize }: Props) {
  const { t } = useTranslation('github')
  const projectPath = useSessionStore((s) => s.sessions.find((item) => item.id === sessionId)?.projectPath)
  const projects = useProjectsStore((s) => s.projects)
  const loadProjects = useProjectsStore((s) => s.load)
  const project = projectPath ? findStoredProject(projects, projectIdForPath(projectPath)) : undefined
  const account = useGitHubAccount()
  const view = githubView(account.status, account.error)
  const login = account.status?.account?.login ?? null
  const [refresh, setRefresh] = useState(0)

  useEffect(() => {
    void loadProjects()
  }, [loadProjects])

  let body: ReactNode
  if (view.name !== 'connected') {
    body = view.name === 'loading'
      ? <Note>{t('loading')}</Note>
      : <div className="min-h-0 flex-1 overflow-auto p-4"><p className={`mb-3 mt-0 ${MUTED}`}>{t('connect')}</p><GitHubConnection state={account} /></div>
  } else if (!projectPath) {
    body = <Note>{t('noProject')}</Note>
  } else if (!project) {
    body = <Note>{t('loading')}</Note>
  } else {
    answersOf(login)
    body = <OfProject key={`${project.id} ${login} ${refresh}`} project={project.id} folder={projectPath} refresh={refresh} />
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-[46px] shrink-0 items-center justify-between gap-2 border-b border-app-border-subtle px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className="flex size-[22px] shrink-0 items-center justify-center rounded-[7px] border border-app-border-subtle bg-app-primary-subtle text-[var(--accent-text)]"><Github size={12} /></span>
          <h2 className="m-0 text-[var(--font-size-base)] font-bold text-app-text">GitHub</h2>
          {view.name === 'connected' && (
            <span className="flex min-w-0 items-center gap-1.5 pl-1">
              <Picture url={view.account.avatar_url} name={view.account.login} className="size-4 !text-[9px]" />
              <span className={`truncate ${MUTED}`}>{view.account.login}</span>
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <button type="button" className={ICON_BUTTON} title={t('refresh')} aria-label={t('refresh')} onClick={() => { void account.reload(); setRefresh((n) => n + 1) }}><Refresh size={13} /></button>
          <button type="button" className={ICON_BUTTON} onClick={onToggleMaximize} aria-label={t(isMaximized ? 'restore' : 'maximize')}><WindowMaximizeIcon /></button>
          <button type="button" className={ICON_BUTTON} onClick={onClose} aria-label={t('close')}><WindowCloseIcon /></button>
        </div>
      </div>
      {body}
    </div>
  )
}

function OfProject({ project, folder, refresh }: { project: string; folder: string; refresh: number }) {
  const { t } = useTranslation('github')
  const [read, setRead] = useState<{ answer?: RepositoryAnswer; error?: string }>({})
  const [tries, setTries] = useState(0)

  useEffect(() => {
    let live = true
    fetchRepository(project)
      .then((answer) => live && setRead({ answer }))
      .catch((err: unknown) => live && setRead({ error: err instanceof Error ? err.message : String(err) }))
    return () => {
      live = false
    }
  }, [project, tries])

  if (read.error) {
    return (
      <div className="flex flex-col items-center gap-2 px-3 py-6">
        <p role="alert" className="m-0 text-center text-[12px] text-[var(--accent-danger)]">{read.error}</p>
        <button type="button" className={BUTTON} onClick={() => { setRead({}); setTries((n) => n + 1) }}>{t('retry')}</button>
      </div>
    )
  }
  if (!read.answer) return <Note>{t('loading')}</Note>
  const { repository, problem } = read.answer
  if (!repository) {
    const install = problem?.install_url
    return (
      <div className="flex flex-col items-center gap-3 px-4 py-6">
        <p className="m-0 max-w-[420px] text-center text-[12.5px] text-[var(--text-secondary)]">{t(`problem.${problem?.kind}`, { defaultValue: problem?.message ?? '' })}</p>
        {install && <button type="button" className={BUTTON} onClick={() => void openInBrowser(install)}>{t('giveAccess')}</button>}
        <button type="button" className={BUTTON} onClick={() => { setRead({}); setTries((n) => n + 1) }}>{t('retry')}</button>
      </div>
    )
  }
  return <Reading project={project} folder={folder} repository={repository} refresh={refresh} />
}

/** The repository's branches, once GitHub's list and the branch of the project's folder are known. */
function useBranches(project: string, folder: string, fallback: string, refresh: number): Branches | null {
  const git = useGitState(folder)
  const [answer, setAnswer] = useState<BranchesAnswer | null>(null)
  useEffect(() => {
    let live = true
    fetchBranches(project)
      .then((next) => live && setAnswer(next))
      // Without the list the default branch is still read.
      .catch(() => live && setAnswer({ branches: [], truncated: false }))
    return () => {
      live = false
    }
  }, [project, refresh])
  if (!answer || !git) return null
  return {
    names: answer.branches.map((branch) => branch.name),
    fallback,
    local: git.repo && !git.detached ? (git.branch ?? null) : null,
    truncated: answer.truncated,
  }
}

function Reading({ project, folder, repository, refresh }: { project: string; folder: string; repository: Repository; refresh: number }) {
  const { t } = useTranslation('github')
  const key = `${project} ${repository.full_name}`
  const [place, setPlace] = useState<Place>(() => places.get(key) ?? start)
  useEffect(() => {
    places.set(key, place)
  }, [key, place])
  const branches = useBranches(project, folder, repository.default_branch, refresh)
  const preferred = branches ? preferredBranch(branches) : repository.default_branch
  const at = (place.tab === 'history' ? place.history.branch : place.source.branch) ?? preferred
  /** Choosing the tab already open goes back to its list. */
  const choose = (tab: Tab) => {
    if (tab !== place.tab) return setPlace({ ...place, tab })
    setPlace({
      ...place,
      source: { ...place.source, file: null },
      history: { ...place.history, commit: null },
      pulls: { ...place.pulls, open: null },
      issues: { ...place.issues, open: null },
      actions: { ...place.actions, run: null, job: null },
    })
  }
  return (
    <>
      <div className="flex shrink-0 items-center justify-between gap-2 px-3 pt-2">
        <span className="flex min-w-0 items-center gap-2">
          <span className="truncate text-[13px] font-semibold text-[var(--text-primary)]">{repository.full_name}</span>
          {repository.private && <span className="rounded-full border border-[var(--border-soft)] px-1.5 text-[10.5px] text-[var(--text-muted)]">{t('private')}</span>}
        </span>
        <OnGitHub url={placeUrl(repository.html_url, place, at)} />
      </div>
      <div role="tablist" className="flex shrink-0 gap-1 overflow-x-auto border-b border-app-border-subtle px-2 pt-1">
        {TABS.map((tab) => (
          <button
            key={tab}
            type="button"
            role="tab"
            aria-selected={place.tab === tab}
            className={`shrink-0 cursor-pointer border-0 border-b-2 bg-transparent px-2.5 py-1.5 text-[12.5px] font-semibold ${place.tab === tab ? 'border-[var(--accent-primary)] text-[var(--text-primary)]' : 'border-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'}`}
            onClick={() => choose(tab)}
          >
            {t(`tabs.${tab}`)}
          </button>
        ))}
      </div>
      {(place.tab === 'source' || place.tab === 'history') && !branches && <Note>{t('loading')}</Note>}
      {place.tab === 'source' && branches && <SourceView project={project} repositoryName={repository.full_name} branches={branches} at={at} place={place.source} onPlace={(source) => setPlace((now) => ({ ...now, source }))} />}
      {place.tab === 'pulls' && <PullsView project={project} place={place.pulls} onPlace={(pulls) => setPlace({ ...place, pulls })} />}
      {place.tab === 'issues' && <IssuesView project={project} place={place.issues} onPlace={(issues) => setPlace({ ...place, issues })} />}
      {place.tab === 'history' && branches && <HistoryView project={project} branches={branches} at={at} place={place.history} onPlace={(history) => setPlace({ ...place, history })} />}
      {place.tab === 'actions' && <ActionsView project={project} place={place.actions} onPlace={(actions) => setPlace({ ...place, actions })} />}
      {place.tab === 'releases' && <ReleasesView project={project} />}
    </>
  )
}
