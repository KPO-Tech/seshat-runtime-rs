import { FileText, Folder } from '../icons'
import { useEffect, useMemo, useState } from 'react'
import { useNavigate, useParams, useSearchParams } from 'react-router'
import { ToastStack, useToast } from '@renderer/components/ui/Toast'
import { findStoredProject, listProjects, projectIdForPath, selectRecentSessions } from '@renderer/lib/projects'
import { useProjectsStore, type ProjectChange } from '@renderer/stores/projects'
import { useSessionStore } from '@renderer/stores/session'
import { EditProjectDialog } from '../EditProjectDialog'
import { OverviewTab } from './OverviewTab'
import { FileContentView } from '@renderer/components/files/FileContentView'
import { FileTreeView } from '@renderer/components/files/FileTreeView'
import { localFileSource } from '@renderer/components/files/fileSource'
import { InfoColumn } from './InfoColumn'
import { ProjectHeader } from './ProjectHeader'
import { SessionsTab } from './SessionsTab'
import { useProjectScan } from './useProjectScan'
import { useTranslation } from 'react-i18next'
import { ProjectTabs, type Tab } from './ProjectTabs'
import { BoardTab } from './board/BoardTab'
import { ProjectTeams } from '@renderer/pages/teams/ProjectTeams'
import { SandboxFolderNotice } from '@renderer/components/sandbox/SandboxFolderNotice'
import { native } from '@renderer/native'

function relativeToRoot(root: string, path: string): string {
  return path.startsWith(root) ? path.slice(root.length).replace(/^[\\/]+/, '') : path
}

// A project is a local folder (see lib/projects.ts). Its page reads the folder (the files, shown to be read and not changed), lists the
// conversations had in it, and keeps the person's notes about it.
export function ProjectDetailPage() {
  const { t } = useTranslation('shell')
  const { projectId = '' } = useParams()
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const sessions = useSessionStore((state) => state.sessions)
  const streaming = useSessionStore((state) => state.isStreamingBySession)
  const activeId = useSessionStore((state) => state.activeId)
  const setActive = useSessionStore((state) => state.setActive)
  const { toasts, show } = useToast()

  const [selectedFile, setSelectedFile] = useState<string | null>(null)
  const [refreshKey, setRefreshKey] = useState(0)
  const stored = useProjectsStore((state) => state.projects)
  const [editing, setEditing] = useState(false)
  const [now, setNow] = useState(() => Date.now())

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [])

  // The host's id, or an address written before 14.9h (`path-<folder>`), read as the project of that folder.
  const project = useMemo(() => {
    const projects = listProjects(stored, sessions, streaming)
    const wanted = findStoredProject(stored, projectId)?.id ?? projectId
    return projects.find((item) => item.id === wanted) ?? projects.find((item) => projectIdForPath(item.rootPath) === projectId)
  }, [stored, sessions, streaming, projectId])
  const projectSessions = useMemo(() => (project ? selectRecentSessions(sessions, project.rootPath, Number.MAX_SAFE_INTEGER) : []), [sessions, project])
  const scan = useProjectScan(project?.rootPath ?? '', refreshKey)
  const fileSource = useMemo(() => localFileSource(project?.rootPath ?? ''), [project?.rootPath])

  const rawTab = params.get('tab')
  // A project opens on its overview: the input to begin a conversation in it, and what was asked before.
  // The board is the host's: only a project it registered has one.
  const registered = stored.some((item) => item.id === project?.id)
  const tab: Tab = rawTab === 'files' || rawTab === 'sessions' || ((rawTab === 'board' || rawTab === 'team') && registered) ? rawTab : 'overview'
  const goTo = (next: Tab) => setParams(next === 'overview' ? {} : { tab: next }, { replace: true })

  if (!project) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-2 text-center">
        <span className="text-[var(--text-muted)]">
          <Folder size={22} />
        </span>
        <h2 className="m-0 text-[15px] font-semibold text-[var(--text-primary)]">{t('pages.projects.detail.index.projectNotFound')}</h2>
        <p className="m-0 text-[13px] text-[var(--text-muted)]">{t('pages.projects.detail.index.itMayHaveBeenRemoved')}</p>
        <button type="button" onClick={() => navigate('/projects')} className="mt-2 cursor-pointer rounded-lg border border-[var(--border-soft)] bg-transparent px-3 py-1.5 text-[13px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
          {t('pages.projects.detail.index.backToProjects')}
        </button>
      </div>
    )
  }

  const root = project.rootPath
  const save = (change: ProjectChange) => {
    if (!project) return
    void useProjectsStore
      .getState()
      .save(project, change)
      .catch((err: unknown) => show(err instanceof Error ? err.message : 'The project could not be saved.', 'err'))
  }

  const openFolder = () => void native?.openLocalPath?.(root).catch(() => show('The folder could not be opened.', 'err'))
  const copyPath = () => {
    void navigator.clipboard.writeText(root)
    show('Path copied', 'ok')
  }
  async function openInEditor() {
    const opened = await native?.openInEditor?.(root).catch(() => false)
    if (opened) return
    show('VS Code was not found: the folder was opened instead.', 'info')
    openFolder()
  }
  function openFile(path: string) {
    setSelectedFile(path)
    goTo('files')
  }
  function openSession(id: string) {
    setActive(id)
    navigate(`/conversation/${id}`)
  }
  // Begins a conversation in the project: its overview, with the cursor in the input.
  function newChat() {
    setActive(null)
    navigate(`/projects/${encodeURIComponent(projectId)}?focus=1`)
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      <ProjectHeader
        project={project}
        onTogglePinned={() => {
          save({ pinned: !project.pinned })
        }}
        onOpenInEditor={() => void openInEditor()}
        onOpenFolder={openFolder}
        onCopyPath={copyPath}
        onSettings={() => setEditing(true)}
        onNewChat={newChat}
        onToggleArchived={() => {
          save({ archived: !project.archived, pinned: false })
        }}
      />

      <ProjectTabs tab={tab} sessionCount={projectSessions.length} hasBoard={registered} onSelect={goTo} />

      {stored.some((item) => item.id === project.id) && (
        <div className="px-6 pt-3 empty:hidden">
          <SandboxFolderNotice projectId={project.id} detailed />
        </div>
      )}

      <div className="flex min-h-0 flex-1 gap-3 px-6 py-3">
        <main className="flex min-w-0 flex-1 gap-3">
          {tab === 'overview' && (
            <OverviewTab
              project={project}
              briefProjectId={registered ? project.id : undefined}
              sessions={projectSessions}
              streaming={streaming}
              now={now}
              autoFocus={params.get('focus') === '1'}
              onOpenSession={openSession}
              onViewAll={() => goTo('sessions')}
              onEdit={() => setEditing(true)}
            />
          )}
          {tab === 'files' && (
            <>
              <div className="flex w-[270px] shrink-0 flex-col overflow-hidden rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]">
                <FileTreeView source={fileSource} title={t('pages.projects.detail.index.projectFiles')} selectedPath={selectedFile} onOpenFile={setSelectedFile} refreshKey={refreshKey} onRefresh={() => setRefreshKey((n) => n + 1)} />
              </div>
              <div className="flex min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)]">
                {selectedFile ? (
                  <FileContentView
                    path={selectedFile}
                    relativePath={relativeToRoot(root, selectedFile)}
                    readText={(path) => native?.fs?.readTextFile(path) ?? Promise.reject(new Error('unavailable'))}
                    readData={(path) => native?.fs?.readImage(path) ?? Promise.reject(new Error('unavailable'))}
                    copyPath
                    onOpenSystem={(path) => void native?.openLocalPath?.(path).catch(() => show('This file could not be opened.', 'err'))}
                  />
                ) : (
                  <div className="flex flex-1 flex-col items-center justify-center gap-1.5 p-8 text-center">
                    <span className="text-[var(--text-muted)]">
                      <FileText size={26} />
                    </span>
                    <h2 className="m-0 text-[15px] font-semibold text-[var(--text-primary)]">{t('pages.projects.detail.index.chooseAFileToRead')}</h2>
                    <p className="m-0 max-w-[340px] text-[12.5px] leading-[1.6] text-[var(--text-muted)]">{t('pages.projects.detail.index.markdownCodeNotebooksTablesAnd')}</p>
                  </div>
                )}
              </div>
            </>
          )}
          {tab === 'board' && <BoardTab key={project.id} projectId={project.id} onProblem={(problem) => show(problem, 'err')} />}
          {tab === 'team' && <ProjectTeams key={project.id} projectId={project.id} />}
          {tab === 'sessions' && (
            <SessionsTab
              sessions={projectSessions}
              activeId={activeId}
              now={now}
              onOpen={openSession}
              onNewChat={newChat}
              onDeleted={(id) => {
                if (activeId === id) navigate('/')
              }}
            />
          )}
        </main>

        {/* The board takes the width: its own panel, on the right, is the card opened. */}
        {tab !== 'board' && (
          <aside className="no-scrollbar hidden w-[300px] shrink-0 overflow-y-auto lg:block">
            <InfoColumn
              project={project}
              scan={scan}
              hostId={stored.some((item) => item.id === project.id) ? project.id : null}
              sessions={projectSessions}
              now={now}
              onOpenFile={openFile}
              onOpenInEditor={() => void openInEditor()}
              onOpenFolder={openFolder}
              onCopyPath={copyPath}
            />
          </aside>
        )}
      </div>

      {editing && (
        <EditProjectDialog
          project={project}
          onClose={() => setEditing(false)}
          onSave={(details) => {
            save(details)
            setEditing(false)
          }}
        />
      )}
      <ToastStack toasts={toasts} />
    </div>
  )
}
