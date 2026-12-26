import { useEffect, useMemo, useState } from 'react'
import { useLocation, useNavigate } from 'react-router'
import { AlarmClock, ApplicationOne, Branch, Browser, ChartHistogram, DashboardOne, FolderClose, History, LeftBar, Peoples, Pin, Plus, Puzzle, Search, Workbench } from '@icon-park/react'
import { SearchModal } from '@renderer/components/layout/SearchModal'
import { SessionHistoryModal } from '@renderer/components/layout/SessionHistoryModal'
import { edition } from '@renderer/lib/edition'
import { useSessionStore } from '@renderer/stores/session'
import { SIDEBAR_COLLAPSED_WIDTH, SIDEBAR_DEFAULT_WIDTH, useUIStore } from '@renderer/stores/ui'
import { createPeek } from './peek'
import { RecentSessions } from './RecentSessions'
import { SidebarFooterMenu } from './SidebarFooterMenu'
import { TaskProgress } from './TaskProgress'
import { KnowledgeNav } from '@renderer/pages/knowledge/components/KnowledgeNav'
import { SidebarItem } from './SidebarItem'
import { listProjects, normalizeProjectPath, resolveProjectContextPath, selectRecentSessions } from '@renderer/lib/projects'
import { chosenProject, isAnalysis } from '@renderer/lib/analyticsHome'
import { useAnalyticsProject } from '@renderer/stores/analyticsProject'
import { useProjectsStore } from '@renderer/stores/projects'
import { useTranslation } from 'react-i18next'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

/** The panel is docked against the rail, and the page against the panel (see `--nav-width`). */
const TASKS_PANEL_LEFT = 'left-[var(--sidebar-collapsed-width)]'

export function Sidebar() {
  const { t } = useTranslation('shell')
  const collapsed = useUIStore((state) => state.sidebarCollapsed)
  const toggleSidebar = useUIStore((state) => state.toggleSidebar)
  const setSidebarCollapsed = useUIStore((state) => state.setSidebarCollapsed)
  const setSidebarWidth = useUIStore((state) => state.setSidebarWidth)
  const sessions = useSessionStore((state) => state.sessions)
  const activeId = useSessionStore((state) => state.activeId)
  const setActive = useSessionStore((state) => state.setActive)
  const navigate = useNavigate()
  const { pathname, search } = useLocation()
  const [searchOpen, setSearchOpen] = useState(false)
  const [historyOpen, setHistoryOpen] = useState(false)
  const storedProjects = useProjectsStore((state) => state.projects)
  const loadProjects = useProjectsStore((state) => state.load)

  // The host's projects, read once the window opens (the rail is always there); the pages read them again when they open.
  useEffect(() => {
    void loadProjects().catch(() => {})
  }, [loadProjects])

  // On the Analytics home the panel follows the project chosen there, as it follows the open project elsewhere.
  const analyticsProjectId = useAnalyticsProject((state) => state.id)
  const analyticsPath = pathname === '/analytics' ? chosenProject(storedProjects, analyticsProjectId)?.path : undefined
  const projectContextPath = useMemo(
    () => analyticsPath ?? resolveProjectContextPath(
      {
        projectParam: new URLSearchParams(search).get('project'),
        projectRouteId: pathname.match(/^\/projects\/([^/]+)/)?.[1],
        conversationRouteId: pathname.match(/^\/conversation\/([^/]+)/)?.[1]
      },
      sessions,
      storedProjects
    ),
    [analyticsPath, pathname, search, sessions, storedProjects]
  )
  // The project that is open (its page, or one of its conversations): its tasks are what the panel lists, and its name names them.
  const currentProject = useMemo(() => {
    if (!projectContextPath) return undefined
    const wanted = normalizeProjectPath(projectContextPath).toLowerCase()
    return listProjects(storedProjects, sessions).find((project) => project.rootPath.toLowerCase() === wanted)
  }, [projectContextPath, sessions, storedProjects])
  // Analytics works in the project the person was last in: opened from a project, it opens on that project.
  const openRootPath = currentProject?.rootPath
  useEffect(() => {
    if (!openRootPath || analyticsPath) return
    const stored = storedProjects.find((project) => normalizeProjectPath(project.path).toLowerCase() === openRootPath.toLowerCase())
    if (stored) useAnalyticsProject.getState().choose(stored.id)
  }, [openRootPath, analyticsPath, storedProjects])
  // In Analytics (its pages, or an analysis that is open) the panel is about analyses; everywhere else, about conversations.
  const conversationId = pathname.match(/^\/conversation\/([^/]+)/)?.[1]
  const inAnalytics =
    pathname.startsWith('/analytics') || pathname.startsWith('/dashboards') || sessions.some((session) => session.id === conversationId && isAnalysis(session))
  const kind = inAnalytics ? 'analysis' : 'chat'
  const recentSessions = useMemo(() => selectRecentSessions(sessions, projectContextPath, 12, kind), [sessions, projectContextPath, kind])
  const scopedSessions = useMemo(() => selectRecentSessions(sessions, projectContextPath, Number.MAX_SAFE_INTEGER, kind), [sessions, projectContextPath, kind])
  // What the tasks belong to: Analytics, the open project, or Home.
  const scopeLabel = currentProject?.name ?? (inAnalytics ? t('layout.sidebar.sidebar.analytics') : t('layout.sidebar.sidebar.home'))

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key === 'k') {
        event.preventDefault()
        setSearchOpen((open) => !open)
      }
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [])

  // Folded, the panel shows over the page while the mouse is on the "+" or on it (28.1).
  const [peeking, setPeeking] = useState(false)
  const peek = useMemo(() => createPeek(setPeeking), [])
  const floating = collapsed && peeking
  // Gone with a change of page, once the panel is there for good, and with the window's end.
  useEffect(() => () => peek.close(), [peek, pathname, collapsed])
  useEffect(() => {
    if (!floating) return
    const escape = (event: KeyboardEvent) => event.key === 'Escape' && peek.close()
    document.addEventListener('keydown', escape)
    return () => document.removeEventListener('keydown', escape)
  }, [floating, peek])

  function goHome() {
    setSidebarCollapsed(false)
    navigate(projectContextPath ? `/?project=${encodeURIComponent(projectContextPath)}` : '/')
    setActive(null)
  }

  // The panel's own button begins what the panel lists.
  function newInPanel() {
    if (!inAnalytics) return goHome()
    navigate('/analytics')
    setActive(null)
  }

  function openSession(id: string) {
    setActive(id)
    navigate(`/conversation/${id}`)
  }

  function handleHistoryDeleted(ids: string[]) {
    if (activeId && ids.includes(activeId)) {
      setActive(null)
      navigate('/')
    }
  }

  function startResize(event: React.PointerEvent<HTMLDivElement>) {
    event.preventDefault()
    const root = document.documentElement
    root.setAttribute('data-sidebar-resizing', '')
    function onMove(move: PointerEvent) {
      // The edge starts 8 px after the rail, so what is dragged is the panel's width, not its right edge's distance from the window.
      setSidebarWidth(move.clientX - SIDEBAR_COLLAPSED_WIDTH - 8)
    }
    function onUp() {
      root.removeAttribute('data-sidebar-resizing')
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
    }
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
  }

  const item = (path: string) => pathname === path || pathname.startsWith(`${path}/`)
  // A platform opened from the Store brings its own navigation in place of the main one; the Store entry and the menu below stay.
  const inKnowledge = edition.knowledgeApp && item('/knowledge')

  return (
    <>
      {/* The rail: icons only, one fixed width, the same entries on every page. It never grows nor folds; the panel beside it does. */}
      <aside className="absolute inset-y-0 left-0 z-[41] flex w-[var(--sidebar-collapsed-width)] flex-col bg-[var(--surface-sidebar)]">
        {inKnowledge ? (
          <KnowledgeNav collapsed />
        ) : (
          <div className="flex flex-col items-center gap-px px-2 pb-1 pt-3.5">
            {/* The first entry starts a task rather than showing a place: a plus says so better than a house. */}
            {/* A finger has no passing over: only a mouse peeks. */}
            <div className="w-full" onPointerEnter={(event) => event.pointerType === 'mouse' && collapsed && peek.enter()} onPointerLeave={peek.leave}>
              <SidebarItem icon={<Plus theme="outline" size={16} />} label={t('layout.sidebar.sidebar.newTask')} collapsed quiet={collapsed} active={pathname === '/' && !activeId} onClick={goHome} />
            </div>
            <SidebarItem icon={<ChartHistogram theme="outline" size={16} />} label={t('layout.sidebar.sidebar.analytics')} collapsed active={item('/analytics')} onClick={() => navigate('/analytics')} />
            <SidebarItem icon={<DashboardOne theme="outline" size={16} />} label={t('layout.sidebar.sidebar.dashboards')} collapsed active={item('/dashboards')} onClick={() => navigate('/dashboards')} />
            <SidebarItem icon={<Workbench theme="outline" size={16} />} label={t('layout.sidebar.sidebar.projects')} collapsed active={pathname === '/projects'} onClick={() => navigate('/projects')} />
            {currentProject && (
              <SidebarItem
                nested
                icon={<FolderClose theme="outline" size={14} />}
                label={currentProject.name}
                collapsed
                active={pathname === `/projects/${encodeURIComponent(currentProject.id)}`}
                onClick={() => navigate(`/projects/${encodeURIComponent(currentProject.id)}`)}
              />
            )}
            <SidebarItem icon={<Search theme="outline" size={16} />} label={t('layout.sidebar.sidebar.search')} collapsed onClick={() => setSearchOpen(true)} />
            {/* What the agents do: teams, then scheduled tasks (not working yet, greyed) and workflows (hidden for now). Then a line, and what they are given. */}
            {edition.agentWork && (
              <>
                <SidebarItem icon={<Peoples theme="outline" size={16} />} label={t('layout.sidebar.sidebar.teams')} collapsed active={item('/teams')} onClick={() => navigate('/teams')} />
                <SidebarItem icon={<AlarmClock theme="outline" size={16} />} label={t('layout.sidebar.sidebar.automation')} collapsed disabled onClick={() => navigate('/automation')} />
                {edition.workflows && (
                  <SidebarItem icon={<Branch theme="outline" size={16} />} label={t('layout.sidebar.sidebar.workflows')} collapsed active={item('/workflows')} onClick={() => navigate('/workflows')} />
                )}
                <div className="my-3 h-px w-[27px] bg-[rgba(255,255,255,0.10)]" aria-hidden="true" />
              </>
            )}
            <SidebarItem icon={<ApplicationOne theme="outline" size={16} />} label={t('layout.sidebar.sidebar.skills')} collapsed active={item('/skills')} onClick={() => navigate('/skills')} />
            {edition.plugins && (
              <SidebarItem icon={<Puzzle theme="outline" size={16} />} label={t('layout.sidebar.sidebar.plugins')} collapsed active={item('/plugins')} onClick={() => navigate('/plugins')} />
            )}
          </div>
        )}

        <div className="flex-1" />

        {/* Folded, a background task is one icon in the rail, and clicking it brings the tasks back; open, its card is in the panel. */}
        {collapsed && <TaskProgress collapsed onOpen={() => setSidebarCollapsed(false)} />}

        {edition.store && (
          <div className="flex flex-col items-center px-2">
            <SidebarItem icon={<Browser theme="outline" size={16} />} label={t('layout.sidebar.sidebar.store')} collapsed active={item('/store')} onClick={() => navigate('/store')} />
          </div>
        )}

        <SidebarFooterMenu />
      </aside>

      {/* The tasks of the current scope, a panel of its own, docked from the title bar to the bottom of the window, with its own fold button. */}
      {(!collapsed || floating) && (
        <aside
          className={cx(
            'absolute inset-y-0 flex w-[var(--sidebar-width)] flex-col overflow-hidden border-x border-[var(--border-soft)] bg-[var(--surface-tasks)]',
            // Over the page, which does not move for it: above it, with a deeper shadow.
            floating ? 'z-[45] shadow-[0_18px_48px_rgba(0,0,0,0.42)]' : 'z-[40]',
            TASKS_PANEL_LEFT,
          )}
          aria-label={t('layout.sidebar.recentSessions.tasks')}
          onPointerEnter={floating ? peek.enter : undefined}
          // A name being written holds it open.
          onPointerLeave={floating ? (event) => !event.currentTarget.querySelector('input:focus') && peek.leave() : undefined}
        >
          {/* The top of the panel: where the tasks below belong (Home, or the open project), then its buttons. */}
          <div className="flex shrink-0 items-center gap-1.5 pb-2 pl-3 pr-1.5 pt-4">
            <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-[var(--text-primary)]" title={scopeLabel}>
              {scopeLabel}
            </span>
            <button
              className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
              type="button"
              aria-label={t('layout.sidebar.recentSessions.history')}
              title={t('layout.sidebar.recentSessions.history')}
              onClick={() => setHistoryOpen(true)}
            >
              <History size={13} />
            </button>
            <button
              className="flex size-6 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
              type="button"
              aria-label={t(floating ? 'layout.sidebar.sidebar.keepTasks' : 'layout.sidebar.sidebar.collapseTasks')}
              title={t(floating ? 'layout.sidebar.sidebar.keepTasks' : 'layout.sidebar.sidebar.collapseTasks')}
              onClick={toggleSidebar}
            >
              {floating ? <Pin size={13} /> : <LeftBar size={13} />}
            </button>
          </div>

          <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-3 pb-2.5">
            {/* Starting a task is what the list is for: the button sits right over it. */}
            <button
              type="button"
              onClick={newInPanel}
              className="mt-3 flex shrink-0 cursor-pointer items-center gap-2 rounded-lg border border-solid border-[var(--border-soft)] bg-transparent px-2.5 py-1.5 text-left text-[13px] font-medium text-[var(--text-primary)] transition-colors duration-150 hover:bg-[var(--surface-hover)]"
            >
              <Plus theme="outline" size={15} />
              {t(inAnalytics ? 'layout.sidebar.sidebar.newAnalysis' : 'layout.sidebar.sidebar.newTask')}
            </button>
            {/* The section under the header, in the small capitals the panel has always used for it. */}
            <div className="mb-1 mt-2 shrink-0 text-[10px] font-bold uppercase tracking-[0.05em] text-[var(--text-muted)]">
              {t(inAnalytics ? 'layout.sidebar.recentSessions.analyses' : 'layout.sidebar.recentSessions.tasks')}
            </div>
            <TaskProgress collapsed={false} />
            <RecentSessions sessions={recentSessions} onOpenSession={openSession} emptyLabel={inAnalytics ? t('layout.sidebar.recentSessions.noRecentAnalyses') : undefined} />
          </div>

          {!floating && (
            <div
              className="absolute inset-y-0 right-0 z-10 w-1.5 cursor-col-resize"
              role="separator"
              aria-orientation="vertical"
              aria-label={t('layout.sidebar.sidebar.resizeSidebar')}
              onPointerDown={startResize}
              onDoubleClick={() => setSidebarWidth(SIDEBAR_DEFAULT_WIDTH)}
            />
          )}
        </aside>
      )}

      <SessionHistoryModal
        open={historyOpen}
        sessions={scopedSessions}
        scopeLabel={inAnalytics ? scopeLabel : projectContextPath ? 'project' : 'Home'}
        onClose={() => setHistoryOpen(false)}
        onOpenSession={openSession}
        onDeleted={handleHistoryDeleted}
      />
      <SearchModal open={searchOpen} sessions={sessions} onClose={() => setSearchOpen(false)} onSelect={openSession} />
    </>
  )
}
