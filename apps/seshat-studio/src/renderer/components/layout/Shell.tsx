import { useEffect, useRef } from 'react'
import { Outlet, useLocation, useNavigate } from 'react-router'
import { InternalExpansion } from '@icon-park/react'
import { loadConnectorLabels } from '@renderer/components/chat/tools/connectorNames'
import { useSessionsSync } from '@renderer/hooks/useSessionsSync'
import { useTaskSync } from '@renderer/hooks/useTaskSync'
import { SkillReviewHost } from '@renderer/components/skills/SkillReviewHost'
import { WhatsNewHost } from '@renderer/components/whatsnew/WhatsNewHost'
import { PlaywrightOffer } from '@renderer/components/layout/PlaywrightOffer'
import { TitlesOffer } from '@renderer/components/layout/TitlesOffer'
import { BackendStatusHost } from './BackendStatusHost'
import { ConfirmActionHost } from '@renderer/components/ui/confirm/ConfirmActionHost'
import { useUIStore } from '@renderer/stores/ui'
import { DialogHost } from './DialogHost'
import { ErrorBoundary } from './ErrorBoundary'
import { ImageLightbox } from './ImageLightbox'
import { RightPanelHost } from './RightPanelHost'
import { Sidebar } from './sidebar/Sidebar'
import { ThemeToggleButton } from './ThemeToggleButton'
import { TitlebarLanguageButton } from './TitlebarLanguageButton'
import { Titlebar } from './Titlebar'
import { useAskSessionStore } from '@renderer/stores/askSession'
import { TitlebarSessionControls } from './TitlebarSessionControls'
import { foldsTasksPanel } from './sidebar/tasksPanel'
import { NotificationBell } from './NotificationBell'
import { UpdateBanner } from './UpdateBanner'
import { useUpdateNotice } from '@renderer/hooks/useUpdateNotice'
import { useTranslation } from 'react-i18next'
import { native } from '@renderer/native'

export function Shell() {
  const { t } = useTranslation('shell')
  const collapsed = useUIStore((state) => state.sidebarCollapsed)
  const toggleSidebar = useUIStore((state) => state.toggleSidebar)
  const navigate = useNavigate()
  const { pathname } = useLocation()

  const isConversation = pathname.startsWith('/conversation/')
  const conversationId = pathname.match(/^\/conversation\/([^/]+)/)?.[1] ?? null
  const isChatHome = pathname === '/'
  const isAdminRoute = pathname.startsWith('/admin')
  // Knowledge opens documents in the right panel, as the chat does.
  const isKnowledge = pathname.startsWith('/knowledge')
  // The conversation the Ask view has open: its session and browser panels are offered in the title bar like a chat's.
  const askSessionId = useAskSessionStore((state) => state.sessionId)
  const previousPathnameRef = useRef(pathname)
  const previousConversationIdRef = useRef<string | null>(conversationId)

  // The tasks panel lists conversations: a page of skills, plugins or workflows folds it, and a page that keeps it gives it back.
  const foldsPanel = foldsTasksPanel(pathname)
  useEffect(() => {
    if (foldsPanel) useUIStore.getState().foldSidebarForPage()
    else useUIStore.getState().restoreSidebarAfterPage()
  }, [foldsPanel])

  useSessionsSync()
  useTaskSync()
  useUpdateNotice()

  // The documents opened from Knowledge are closed when its page changes (a conversation closes its own).
  useEffect(() => {
    const previous = previousPathnameRef.current
    previousPathnameRef.current = pathname
    if (previous !== pathname && previous.startsWith('/knowledge') && !isConversation) useUIStore.getState().closeAllRightPanels()
  }, [pathname, isConversation])

  // The names of the connectors, so tool rows in chat say "GitHub" and not "connector-github".
  useEffect(() => {
    void loadConnectorLabels()
  }, [])

  // The right panel needs the window width to size itself.
  useEffect(() => {
    let frame: number | null = null
    function onResize() {
      if (frame !== null) return
      frame = requestAnimationFrame(() => {
        frame = null
        useUIStore.getState().setWindowWidth(window.innerWidth)
      })
    }
    window.addEventListener('resize', onResize)
    return () => {
      window.removeEventListener('resize', onResize)
      if (frame !== null) cancelAnimationFrame(frame)
    }
  }, [])

  // Right panels (and the native browser view behind them) belong to one
  // conversation: leaving it, or switching to another, closes them.
  useEffect(() => {
    const previousConversationId = previousConversationIdRef.current
    if (conversationId) {
      if (previousConversationId && previousConversationId !== conversationId) {
        void native?.browser?.hide(`session:${previousConversationId}`).catch(() => undefined)
        useUIStore.getState().closeRightPanelsForSession(previousConversationId)
      }
      previousConversationIdRef.current = conversationId
      return
    }

    const browserContexts = new Set<string>(['chat'])
    for (const column of useUIStore.getState().rightColumns) {
      for (const panel of column.panels) {
        if (panel.kind === 'browser') {
          browserContexts.add(panel.sessionId ? `session:${panel.sessionId}` : 'chat')
        }
      }
    }
    if (previousConversationId) browserContexts.add(`session:${previousConversationId}`)

    useUIStore.getState().closeAllRightPanels()
    for (const contextId of browserContexts) {
      void native?.browser?.hide(contextId).catch(() => undefined)
    }
    previousConversationIdRef.current = null
  }, [conversationId])

  return (
    <div className="flex h-screen flex-col overflow-clip bg-[var(--surface-root)] text-[var(--text-primary)]">
      <SkillReviewHost />
      <WhatsNewHost />
      <PlaywrightOffer />
      <TitlesOffer />
      <BackendStatusHost />
      <ConfirmActionHost />
      <Titlebar
        right={
          <>
            {isChatHome || isConversation ? (
              <TitlebarSessionControls conversationId={conversationId} />
            ) : isKnowledge && askSessionId ? (
              <TitlebarSessionControls conversationId={askSessionId} variant="knowledge" />
            ) : undefined}
            <NotificationBell />
          </>
        }
        onHome={() => navigate('/')}
        onBack={() => navigate(-1)}
        onForward={() => navigate(1)}
        afterNav={
          <>
            <TitlebarLanguageButton />
            <ThemeToggleButton />
          </>
        }
        left={
          isAdminRoute ? undefined : (
            <button
              className="flex size-8 cursor-pointer items-center justify-center rounded-[5px] border-0 bg-transparent text-[var(--text-secondary)] transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
              onClick={toggleSidebar}
              aria-label={t('layout.shell.toggleSidebar')}
              type="button"
            >
              <InternalExpansion size={15} />
            </button>
          )
        }
      />

      <div className="relative flex flex-1 overflow-hidden">
        {/* Admin is its own immersive platform, not another sidebar
            destination - no trace of the chat sidebar, collapsed or not. */}
        {!isAdminRoute && <Sidebar />}
        <main
          className={
            isAdminRoute
              ? 'relative flex flex-1 overflow-hidden'
              : [
                  'relative flex flex-1 overflow-hidden transition-[padding-left] duration-200 ease-[cubic-bezier(0.4,0,0.2,1)] [html[data-sidebar-resizing]_&]:transition-none',
                  collapsed ? 'pl-[var(--sidebar-collapsed-width)]' : 'pl-[var(--nav-width)]'
                ].join(' ')
          }
        >
          <div className="flex h-full min-w-0 flex-1 overflow-hidden">
            <ErrorBoundary>
              <Outlet />
            </ErrorBoundary>
          </div>
          {(isConversation || isKnowledge) && <RightPanelHost />}
          <ImageLightbox />
        </main>
      </div>

      <DialogHost />
      <UpdateBanner />
    </div>
  )
}
