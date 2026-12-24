// The dashboards page and one dashboard on a full page, its conversation beside it when asked for (phase 33, 33.3e and 33.10a).
import { useEffect, useMemo, useState } from 'react'
import { useBlocker, useParams } from 'react-router'
import { useTranslation } from 'react-i18next'
import { DashboardPanel } from '@renderer/analytics/DashboardPanel'
import { listBoards } from '@renderer/analytics/dashboardApi'
import { keptDrafts } from '@renderer/analytics/draft'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { ConversationPage } from '@renderer/components/chat/conversation/ConversationPage'
import { ANALYTICS_SOURCE, isAnalysis } from '@renderer/lib/analyticsHome'
import { normalizeProjectPath } from '@renderer/lib/projects'
import { NewChat } from '@renderer/pages/Home'
import { useSessionStore } from '@renderer/stores/session'
import { useProjectName } from './useProjectName'

export { DashboardsPage } from './DashboardsList'

const key = (folder: string) => normalizeProjectPath(folder).toLowerCase()

/** The folder of an analytics project, once the engine has said which it is. */
function useBoardFolder(projectId: string) {
  const [folder, setFolder] = useState<string>()
  useEffect(() => {
    let live = true
    listBoards()
      .then((found) => live && setFolder(found.projects.find((project) => project.project_id === projectId)?.folder))
      .catch(() => undefined)
    return () => {
      live = false
    }
  }, [projectId])
  return folder
}

export function DashboardViewPage() {
  const { t } = useTranslation('shell')
  const { t: tChat } = useTranslation('chat')
  const { projectId = '', boardId = '' } = useParams()
  const folder = useBoardFolder(projectId)
  const nameOf = useProjectName()
  const sessions = useSessionStore((state) => state.sessions)
  const [chatOpen, setChatOpen] = useState(false)
  // Leaving the page with changes not saved asks first.
  const [unsaved, setUnsaved] = useState('')
  const blocker = useBlocker(!!unsaved)
  useEffect(() => {
    if (blocker.state !== 'blocked') return
    void confirmAction(tChat('chat.analytics.dashboardDiscardAsk')).then((leave) => {
      if (!leave) return blocker.reset()
      keptDrafts.delete(unsaved)
      blocker.proceed()
    })
  }, [blocker, unsaved, tChat])
  // The latest analysis of the same folder: the conversation the chat button brings.
  const analysis = useMemo(
    () =>
      sessions
        .filter((session) => isAnalysis(session) && !!folder && !!session.projectPath && key(session.projectPath) === key(folder))
        .sort((a, b) => Date.parse(b.updatedAt || b.createdAt) - Date.parse(a.updatedAt || a.createdAt))[0],
    [sessions, folder]
  )
  // Back is the title bar's arrow: the page adds none of its own.
  return (
    <div className="h-full min-h-0 w-full">
      <DashboardPanel
        key={`${projectId}/${boardId}`}
        project={projectId}
        boardId={boardId}
        onUnsaved={setUnsaved}
        name={t('pages.dashboards.untitled', { board: boardId.slice(1) })}
        sessionId={chatOpen ? analysis?.id : undefined}
        chat={
          folder
            ? {
                open: chatOpen,
                setOpen: setChatOpen,
                title: analysis?.title ?? nameOf(folder),
                node: analysis ? (
                  <ConversationPage key={analysis.id} sessionId={analysis.id} />
                ) : (
                  <div className="mt-auto p-3">
                    {/* No analysis of this project any more: one begins here, and takes this place. */}
                    <NewChat variant="project" fixedProjectPath={folder} source={ANALYTICS_SOURCE} onStarted={() => undefined} autoFocus />
                  </div>
                )
              }
            : undefined
        }
      />
    </div>
  )
}
