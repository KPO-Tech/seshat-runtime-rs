import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  activeRun,
  stepStates,
  useSessionRuns,
  useWorkflowRuns,
  type RunDecision,
  type StepKind,
  type WorkflowRun,
} from '@renderer/stores/workflowRuns'
import { openInAppBrowser } from '@renderer/lib/openInAppBrowser'
import { openRunStep } from './openStep'

// The run going on, in one line above the composer (14.20e2, the owner's design): the workflow's steps as pills, the
// current one orange, the done ones green, a failed one red, those not reached grey; what the run waits for and Stop on
// the same line. Nothing when no run goes on: the runs, past and present, are in the runs panel on the left.

const PILL: Record<string, string> = {
  running: 'bg-[var(--accent-primary)]/18 text-[var(--accent-text)] font-semibold',
  done: 'bg-app-success/15 text-app-success',
  skipped: 'bg-[var(--surface-hover)] text-app-text-muted line-through',
  failed: 'bg-app-error/12 text-app-error',
  pending: 'bg-transparent text-app-text-muted',
}

type Props = {
  sessionId: string
  onContinue: (run: WorkflowRun, decision: RunDecision, note: string) => void
  /** Told when the host refuses to stop the run, so the click never fails in silence. */
  onError?: (message: string) => void
  busy: boolean
}

export function RunBar({ sessionId, onContinue, onError, busy }: Props) {
  const { t } = useTranslation('chat')
  const runs = useSessionRuns(sessionId)
  const workflows = useWorkflowRuns((s) => s.workflows)
  const stop = useWorkflowRuns((s) => s.stop)
  const setPanelOpen = useWorkflowRuns((s) => s.setPanelOpen)
  const [note, setNote] = useState('')
  const [asking, setAsking] = useState(false)
  const [stopping, setStopping] = useState(false)
  const run = activeRun(runs)
  if (!run) return null
  const workflow = workflows.find((w) => w.id === run.workflow)
  const kinds: StepKind[] = workflow?.steps.map((s) => s.kind) ?? []
  const states = stepStates(run, kinds)
  const label = (kind: StepKind) => t(`chat.workflow.step.${kind}`)
  const waiting = run.state === 'waiting_plan'
  const waitingPush = run.state === 'waiting_push'
  const waitingMerge = run.state === 'waiting_merge'
  const pullRequest = run.git?.pull_request

  // A stop the host refuses says why: a button that looks pressed and does nothing is the worst answer.
  const handleStop = async () => {
    setStopping(true)
    try {
      await stop(sessionId, run.id)
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error)
      onError?.(t('chat.workflow.stopFailed', { reason }))
    } finally {
      setStopping(false)
    }
  }

  return (
    <div className="mb-1.5 flex flex-col gap-1.5 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-2.5 py-1.5" aria-label={t('chat.workflow.runTitle', { name: workflow?.name ?? run.workflow })}>
      <div className="flex min-w-0 items-center gap-1.5">
        <button
          type="button"
          onClick={() => setPanelOpen(sessionId, true)}
          title={t('chat.workflow.openRuns')}
          className="shrink-0 cursor-pointer truncate border-0 bg-transparent p-0 text-[11.5px] font-semibold text-[var(--text-primary)] hover:underline"
        >
          {workflow?.name ?? run.workflow}
        </button>
        <ol className="no-scrollbar m-0 flex min-w-0 flex-1 list-none flex-nowrap items-center gap-1 overflow-x-auto whitespace-nowrap p-0">
          {states.map(({ kind, index, state }, position) => (
            <li key={kind} className="flex items-center gap-1">
              {position > 0 && <span aria-hidden className="text-[10px] text-app-text-muted">›</span>}
              <button
                type="button"
                disabled={index < 0}
                onClick={() => openRunStep(run, index, label(kind), `${label(kind)}, ${t('chat.workflow.round', { round: run.steps[index]?.round ?? run.round })}`)}
                className={`cursor-pointer rounded-full border-0 px-2 py-0.5 text-[11px] disabled:cursor-default ${PILL[state]}`}
                title={index >= 0 ? (run.steps[index].note ?? t('chat.workflow.openStep')) : undefined}
              >
                {label(kind)}
                {run.max_rounds > 1 && run.round > 1 && (kind === 'build' || kind === 'checks' || kind === 'review') ? ` · ${run.round}` : ''}
              </button>
            </li>
          ))}
        </ol>
        {waiting && !asking && (
          <>
            <button type="button" disabled={busy} onClick={() => setAsking(true)} className="shrink-0 cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2 py-0.5 text-[11.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50">
              {t('chat.workflow.askChanges')}
            </button>
            <button type="button" disabled={busy} onClick={() => onContinue(run, 'approve', '')} className="shrink-0 cursor-pointer rounded-md border-0 bg-[var(--accent-primary)] px-2 py-0.5 text-[11.5px] font-medium text-app-on-primary hover:opacity-90 disabled:opacity-50">
              {t('chat.workflow.approvePlan')}
            </button>
          </>
        )}
        {waitingPush && (
          <button type="button" disabled={busy} onClick={() => onContinue(run, 'push', '')} title={t('chat.workflow.pushHint')} className="shrink-0 cursor-pointer rounded-md border-0 bg-[var(--accent-primary)] px-2 py-0.5 text-[11.5px] font-medium text-app-on-primary hover:opacity-90 disabled:opacity-50">
            {t('chat.workflow.push')}
          </button>
        )}
        {waitingMerge && (
          <>
            {pullRequest && (
              <button type="button" onClick={() => openInAppBrowser(pullRequest.url)} title={pullRequest.url} className="shrink-0 cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2 py-0.5 text-[11.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
                {t('chat.workflow.openPullRequest', { number: pullRequest.number })}
              </button>
            )}
            <button type="button" disabled={busy} onClick={() => onContinue(run, 'merge', '')} title={t('chat.workflow.mergeHint')} className="shrink-0 cursor-pointer rounded-md border-0 bg-[var(--accent-primary)] px-2 py-0.5 text-[11.5px] font-medium text-app-on-primary hover:opacity-90 disabled:opacity-50">
              {t('chat.workflow.merge')}
            </button>
          </>
        )}
        <button type="button" disabled={stopping} onClick={() => void handleStop()} className="shrink-0 cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2 py-0.5 text-[11.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-50">
          {t('chat.workflow.stop')}
        </button>
      </div>
      {(waitingPush || waitingMerge) && run.note && (
        <p className="m-0 min-w-0 truncate text-[11.5px] text-[var(--text-secondary)]" title={run.note}>
          {run.note}
        </p>
      )}
      {waiting && asking && (
        <div className="flex items-center gap-1.5">
          <input
            autoFocus
            value={note}
            onChange={(e) => setNote(e.target.value)}
            placeholder={t('chat.workflow.changesPlaceholder')}
            aria-label={t('chat.workflow.changesPlaceholder')}
            className="min-w-0 flex-1 rounded-md border border-[var(--border-soft)] bg-[var(--surface-root)] px-2 py-1 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
          />
          <button type="button" onClick={() => { setAsking(false); setNote('') }} className="cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2 py-0.5 text-[11.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
            {t('chat.workflow.cancel')}
          </button>
          <button
            type="button"
            disabled={busy || !note.trim()}
            onClick={() => { onContinue(run, 'changes', note.trim()); setNote(''); setAsking(false) }}
            className="cursor-pointer rounded-md border-0 bg-[var(--accent-primary)] px-2 py-0.5 text-[11.5px] font-medium text-app-on-primary hover:opacity-90 disabled:opacity-50"
          >
            {t('chat.workflow.sendChanges')}
          </button>
        </div>
      )}
    </div>
  )
}
