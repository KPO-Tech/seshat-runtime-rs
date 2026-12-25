// What the agent's `dashboard` step shows in the answer: the dashboard changed, and a button that opens it in the right panel (33.3c).
import { useEffect, useMemo } from 'react'
import { ChartHistogram } from '@icon-park/react'
import { i18n } from '@renderer/i18n'
import { useUIStore } from '@renderer/stores/ui'
import type { ToolViewProps } from '@renderer/components/chat/tools/types'
import { dashboardChanged, onDashboardPage } from './dashboardApi'

function told(content: string | undefined): { project_id?: string; board?: string; title?: string; tiles?: unknown[] } {
  try {
    return JSON.parse(content ?? '{}')
  } catch {
    return {}
  }
}

export function DashboardNote({ result, sessionId }: ToolViewProps) {
  const { project_id: project, board, title, tiles } = useMemo(() => told(result?.content), [result?.content])
  const openRightPanel = useUIStore((state) => state.openRightPanel)
  useEffect(() => {
    if (project) dashboardChanged(board)
  }, [project, board, result?.content])
  if (!project) return null
  return (
    <button
      type="button"
      onClick={() => !onDashboardPage() && openRightPanel({ kind: 'analysisDashboard', title: i18n.t('chat:chat.analytics.dashboardName'), analyticsProject: project, sessionId })}
      className="flex cursor-pointer items-center gap-2 rounded-[8px] border border-app-border-subtle bg-transparent px-3 py-1.5 text-[12px] text-app-text hover:bg-[var(--surface-hover)]"
    >
      <ChartHistogram size={14} />
      <span className="font-semibold">{title || i18n.t('chat:chat.analytics.dashboardName')}</span>
      <span className="text-app-text-muted">{i18n.t('chat:chat.analytics.dashboardTiles', { count: tiles?.length ?? 0 })}</span>
    </button>
  )
}
