import { useEffect, useMemo, useState } from 'react'
import { PageTitle } from '@renderer/components/ui/PageTitle'
import { useNavigate } from 'react-router'
import { ToastStack, useToast } from '@renderer/components/ui/Toast'
import { useSessionStore } from '@renderer/stores/session'
import { listProjects, type ProjectSummary } from '@renderer/lib/projects'
import { useProjectsStore, type ProjectChange } from '@renderer/stores/projects'
import { arrangeProjects, countTabs, PROJECT_SORTS, PROJECT_TABS, type ProjectSort, type ProjectTab } from '@renderer/lib/projectsView'
import { ConfirmDialog } from '@renderer/pages/knowledge/collections/ConfirmDialog'
import { Dropdown } from '@renderer/components/ui/Dropdown'
import { EditProjectDialog } from './EditProjectDialog'
import { Archive, Folder, FolderPlus, GridView, ListView, Pin, Play, Search, Sort, Time } from './icons'
import { ProjectCard, type ProjectActions } from './ProjectCard'
import { ProjectRow } from './ProjectRow'
import { readmeSentence } from './readmeSentence'
import { useFileCounts } from './useFileCounts'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'

type ViewMode = 'grid' | 'list'

const VIEW_KEY = 'seshat.projects.view'
const SORT_KEY = 'seshat.projects.sort'

function readSetting<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const value = localStorage.getItem(key)
    return allowed.includes(value as T) ? (value as T) : fallback
  } catch {
    return fallback
  }
}

function saveSetting(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // the choice is kept for this visit only
  }
}

const TAB_ICON: Record<ProjectTab, typeof Folder> = { all: Folder, recent: Time, pinned: Pin, active: Play, archived: Archive }

// Local folders the user works with - see lib/projects.ts for what a "project" actually is here (no backend entity: a folder, with what the
// person says about it). The page finds one, shows what is in it and what it is doing, and starts a conversation in it.
export function ProjectsPage() {
  const { t } = useTranslation('shell')
  const navigate = useNavigate()
  const { toasts, show } = useToast()
  const sessions = useSessionStore((state) => state.sessions)
  const streaming = useSessionStore((state) => state.isStreamingBySession)
  const setActive = useSessionStore((state) => state.setActive)
  const [query, setQuery] = useState('')
  const [tab, setTab] = useState<ProjectTab>('all')
  const [sort, setSort] = useState<ProjectSort>(() => readSetting<ProjectSort>(SORT_KEY, PROJECT_SORTS.map((item) => item.id), 'recent'))
  const [mode, setMode] = useState<ViewMode>(() => readSetting<ViewMode>(VIEW_KEY, ['grid', 'list'], 'grid'))
  const [editing, setEditing] = useState<ProjectSummary | null>(null)
  const [suggestion, setSuggestion] = useState('')
  const [removing, setRemoving] = useState<ProjectSummary | null>(null)
  const stored = useProjectsStore((state) => state.projects)
  const store = useProjectsStore.getState
  const [now, setNow] = useState(() => Date.now())

  // The host's projects, read again each time the page opens.
  useEffect(() => {
    void store().load().catch((err: unknown) => show(err instanceof Error ? err.message : 'The projects could not be read.', 'err'))
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  // "2 hours ago" stays true while the page is open.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [])

  const projects = useMemo(() => listProjects(stored, sessions, streaming), [stored, sessions, streaming])
  const files = useFileCounts(useMemo(() => projects.map((project) => project.rootPath), [projects]))
  const counts = useMemo(() => countTabs(projects, now), [projects, now])
  const shown = useMemo(() => arrangeProjects(projects, { tab, query, sort }, now), [projects, tab, query, sort, now])

  // A change is shown at once and kept by the host; one it refuses is said, and the list read again.
  const save = (project: ProjectSummary, change: ProjectChange) =>
    void store().save(project, change).catch((err: unknown) => show(err instanceof Error ? err.message : 'The project could not be saved.', 'err'))

  const actions: ProjectActions = {
    open: (project) => navigate(`/projects/${encodeURIComponent(project.id)}`),
    // The overview of the project, with the cursor in its input: the conversation is begun there, in the folder of the project.
    startSession: (project) => {
      navigate(`/projects/${encodeURIComponent(project.id)}?focus=1`)
      setActive(null)
    },
    continueSession: (project) => {
      if (!project.lastSessionId) return
      setActive(project.lastSessionId)
      navigate(`/conversation/${project.lastSessionId}`)
    },
    openFolder: (project) => void native?.openLocalPath?.(project.rootPath).catch(() => show('The folder could not be opened.', 'err')),
    edit: setEditing,
    togglePinned: (project) => save(project, { pinned: !project.pinned }),
    toggleArchived: (project) => save(project, { archived: !project.archived, pinned: false }),
    remove: setRemoving
  }

  async function handleNewProject() {
    const result = await native?.dialog?.openDirectory?.()
    if (!result || result.canceled || !result.filePaths?.length) return
    let project
    try {
      project = await store().add(result.filePaths[0])
    } catch (err) {
      show(err instanceof Error ? err.message : 'The folder could not be added.', 'err')
      return
    }
    // A project is worth a name, a line about it and tags, and the person has just chosen it: ask for them now, over the list where the new
    // card is. Closing the dialog keeps the project with the name of its folder.
    setTab('all')
    setQuery('')
    const added = listProjects(store().projects, sessions, streaming).find((item) => item.id === project.id)
    if (added) {
      setSuggestion(added.description ? '' : await readmeSentence(added.rootPath))
      setEditing(added)
    }
    else navigate(`/projects/${encodeURIComponent(project.id)}`)
  }

  const sortLabel = PROJECT_SORTS.find((item) => item.id === sort)?.label ?? 'Sort by'
  const emptyAll = projects.length === 0

  return (
    <section className="no-scrollbar flex min-h-0 flex-1 flex-col overflow-y-auto px-8 pb-8 pt-5">
      <div className="w-full">
        <header className="flex items-center justify-between gap-4">
          <div className="flex min-w-0 items-center gap-3.5">
            <span className="flex size-12 shrink-0 items-center justify-center rounded-2xl text-[var(--accent-text)]" style={{ background: 'color-mix(in srgb, var(--accent-primary) 16%, transparent)' }}>
              <Folder theme="filled" size={24} />
            </span>
            <div className="min-w-0">
              <PageTitle>{t('pages.projects.index.projects')}</PageTitle>
              <p className="m-0 mt-0.5 text-[13px] text-[var(--text-muted)]">{t('pages.projects.index.openOrganizeAndWorkWith')}</p>
            </div>
          </div>
          <button
            type="button"
            onClick={() => void handleNewProject()}
            className="flex h-9 shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border-0 bg-[var(--accent-primary)] px-4 text-[13px] font-semibold text-app-on-primary transition-opacity hover:opacity-90"
          >
            <FolderPlus size={15} />
            {t('pages.projects.index.newProject')}
          </button>
        </header>

        <div className="mt-5 flex items-center gap-2">
          <div className="relative min-w-0 flex-1">
            <span className="pointer-events-none absolute left-3.5 top-1/2 flex -translate-y-1/2 text-[var(--text-muted)]">
              <Search size={16} />
            </span>
            <input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t('pages.projects.index.searchProjectsByNameFolder')}
              aria-label={t('pages.projects.index.searchProjects')}
              className="h-10 w-full rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] pl-10 pr-3 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
            />
          </div>
          <div className="flex h-10 shrink-0 items-center rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1" role="group" aria-label={t('pages.projects.index.view')}>
            {(['grid', 'list'] as const).map((value) => (
              <button
                key={value}
                type="button"
                aria-pressed={mode === value}
                aria-label={value === 'grid' ? t('pages.projects.index.gridView') : t('pages.projects.index.listView')}
                onClick={() => {
                  setMode(value)
                  saveSetting(VIEW_KEY, value)
                }}
                className={`flex size-8 cursor-pointer items-center justify-center rounded-lg border-0 ${mode === value ? 'bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-muted)] hover:text-[var(--text-primary)]'}`}
              >
                {value === 'grid' ? <GridView size={15} /> : <ListView size={15} />}
              </button>
            ))}
          </div>
          <Dropdown
            label={t('pages.projects.index.sortProjects')}
            items={PROJECT_SORTS.map((item) => ({
              id: item.id,
              label: item.label,
              checked: item.id === sort,
              onSelect: () => {
                setSort(item.id)
                saveSetting(SORT_KEY, item.id)
              }
            }))}
            trigger={({ toggle }) => (
              <button type="button" onClick={toggle} aria-haspopup="menu" className="flex h-10 cursor-pointer items-center gap-2 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3.5 text-[13px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
                <Sort size={14} className="text-[var(--text-muted)]" />
                {sortLabel}
                <span className="text-[var(--text-muted)]">&#9662;</span>
              </button>
            )}
          />
        </div>

        <div className="mt-4 flex flex-wrap gap-2" role="tablist" aria-label={t('pages.projects.index.show')}>
          {PROJECT_TABS.map((item) => {
            const Icon = TAB_ICON[item.id]
            const selected = tab === item.id
            return (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={selected}
                onClick={() => setTab(item.id)}
                className={`flex h-9 cursor-pointer items-center gap-2 rounded-full border px-4 text-[13px] font-medium transition-colors ${selected ? 'border-[var(--border-strong)] bg-[var(--surface-panel)] text-[var(--text-primary)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-primary)] hover:bg-[var(--surface-hover)]'}`}
              >
                <Icon size={15} />
                {item.label}
                <span className={`rounded-full px-1.5 py-0.5 text-[11px] leading-none ${selected ? 'bg-[var(--surface-muted)] text-[var(--text-primary)]' : 'bg-[var(--surface-muted)] text-[var(--text-muted)]'}`}>{counts[item.id]}</span>
              </button>
            )
          })}
        </div>

        {shown.length === 0 ? (
          <div className="flex flex-col items-center justify-center gap-1.5 py-24 text-center">
            <Folder size={24} className="mb-1 text-[var(--text-muted)]" />
            <h2 className="m-0 text-[15px] font-semibold text-[var(--text-primary)]">{emptyAll ? t('pages.projects.index.noProjectsYet') : t('pages.projects.index.noProjectsHere')}</h2>
            <p className="m-0 max-w-[360px] text-[13px] leading-[1.6] text-[var(--text-muted)]">
              {emptyAll ? t('pages.projects.index.addAFolderOrPick') : query ? t('pages.projects.index.tryADifferentSearch') : t('pages.projects.index.nothingInThisTabYet')}
            </p>
            {emptyAll && (
              <button type="button" onClick={() => void handleNewProject()} className="mt-3 cursor-pointer rounded-xl border-0 bg-[var(--accent-primary)] px-4 py-2 text-[13.5px] font-semibold text-app-on-primary hover:opacity-90">
                {t('pages.projects.index.newProject')}
              </button>
            )}
          </div>
        ) : mode === 'grid' ? (
          <div className="mt-4 grid grid-cols-[repeat(auto-fill,minmax(300px,1fr))] gap-3">
            {shown.map((project) => (
              <ProjectCard key={project.id} project={project} files={files[project.rootPath]} now={now} actions={actions} />
            ))}
          </div>
        ) : (
          <ul className="m-0 mt-4 flex list-none flex-col gap-2 p-0">
            {shown.map((project) => (
              <ProjectRow key={project.id} project={project} files={files[project.rootPath]} now={now} actions={actions} />
            ))}
          </ul>
        )}
      </div>

      {editing && (
        <EditProjectDialog
          project={editing}
          suggestedDescription={suggestion}
          onClose={() => {
            setEditing(null)
            setSuggestion('')
          }}
          onSave={(details) => {
            save(editing, details)
            setEditing(null)
            setSuggestion('')
          }}
        />
      )}
      {removing && (
        <ConfirmDialog
          title={t('pages.projects.index.removeTheProject')}
          message={t('pages.projects.index.removeMessage', { name: removing.name })}
          confirmLabel={t('pages.projects.index.remove')}
          onClose={() => setRemoving(null)}
          onConfirm={() => {
            void store()
              .remove(removing.id)
              .catch((err: unknown) => show(err instanceof Error ? err.message : 'The project could not be removed.', 'err'))
            setRemoving(null)
          }}
        />
      )}
      <ToastStack toasts={toasts} />
    </section>
  )
}
