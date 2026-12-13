import { useTranslation } from 'react-i18next'
import { useSessionRuns, useWorkflowRuns } from '@renderer/stores/workflowRuns'

// Opens or closes the conversation's runs panel (14.20e2), beside the workflow chip; shown once the conversation has a run.
export function RunsButton({ sessionId }: { sessionId: string }) {
  const { t } = useTranslation('chat')
  const runs = useSessionRuns(sessionId)
  const open = useWorkflowRuns((s) => Boolean(s.panelOpen[sessionId]))
  const setPanelOpen = useWorkflowRuns((s) => s.setPanelOpen)
  if (runs.length === 0) return null
  return (
    <button
      type="button"
      aria-pressed={open}
      onClick={() => setPanelOpen(sessionId, !open)}
      className={`cursor-pointer rounded-md border-0 bg-transparent px-1.5 py-0.5 text-[11px] hover:bg-[var(--surface-hover)] ${open ? 'font-semibold text-[var(--accent-text)]' : 'text-app-text-muted'}`}
    >
      {t('chat.workflow.runsCount', { count: runs.length })}
    </button>
  )
}
