import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useSessionRuns, useWorkflowRuns, type StepKind, type StepState, type WorkflowRun } from '@renderer/stores/workflowRuns'
import { openRunStep } from './openStep'

// The conversation's runs, on the left of the conversation (14.20e2): the last first, each with its steps as they ran.
// A step opens its detail on the right. The conversation itself stays free for what the agent writes.

const DOT: Record<StepState, string> = {
  running: 'bg-[var(--accent-primary)] [animation:mode-dot-pulse_1.4s_ease-in-out_infinite]',
  done: 'bg-app-success',
  skipped: 'bg-[var(--text-muted)]',
  failed: 'bg-app-error',
}

function stateBadge(run: WorkflowRun): string {
  if (run.state === 'done') return 'bg-app-success/15 text-app-success'
  if (run.state === 'running' || run.state === 'waiting_plan' || run.state === 'waiting_push' || run.state === 'waiting_merge') return 'bg-[var(--accent-primary)]/15 text-[var(--accent-text)]'
  return 'bg-app-error/12 text-app-error'
}

function RunItem({ run, open: startOpen }: { run: WorkflowRun; open: boolean }) {
  const { t } = useTranslation('chat')
  const workflow = useWorkflowRuns((s) => s.workflows.find((w) => w.id === run.workflow))
  const [open, setOpen] = useState(startOpen)
  const label = (kind: StepKind) => t(`chat.workflow.step.${kind}`)
  return (
    <li className="rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)]">
      <button type="button" onClick={() => setOpen((v) => !v)} aria-expanded={open} className="flex w-full cursor-pointer items-start gap-2 border-0 bg-transparent px-2.5 py-2 text-left">
        <span aria-hidden className="mt-0.5 text-[10px] text-app-text-muted">{open ? '▾' : '▸'}</span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[12px] font-semibold text-[var(--text-primary)]">{workflow?.name ?? run.workflow}</span>
          <span className="block truncate text-[11px] text-app-text-muted" title={run.request}>{run.request}</span>
        </span>
        <span className={`shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold ${stateBadge(run)}`}>{t(`chat.workflow.state.${run.state}`)}</span>
      </button>
      {open && (
        <div className="border-t border-[var(--border-soft)] px-1.5 pb-1.5 pt-1">
          <ul className="m-0 flex list-none flex-col p-0">
            {run.steps.map((step, index) => (
              <li key={`${step.kind}-${index}`}>
                <button
                  type="button"
                  onClick={() => openRunStep(run, index, label(step.kind), `${label(step.kind)}, ${t('chat.workflow.round', { round: step.round })}`)}
                  title={step.note ?? t('chat.workflow.openStep')}
                  className="flex w-full cursor-pointer items-center gap-2 rounded-md border-0 bg-transparent px-1.5 py-1 text-left hover:bg-[var(--surface-hover)]"
                >
                  <span aria-hidden className={`size-[7px] shrink-0 rounded-full ${DOT[step.state]}`} />
                  <span className="shrink-0 text-[11.5px] font-medium text-[var(--text-primary)]">{label(step.kind)}</span>
                  {step.kind !== 'plan' && run.max_rounds > 1 && <span className="shrink-0 text-[10.5px] text-app-text-muted">{t('chat.workflow.round', { round: step.round })}</span>}
                  <span className="min-w-0 flex-1 truncate text-[11px] text-app-text-muted">{step.note ?? ''}</span>
                </button>
              </li>
            ))}
          </ul>
          {run.note && <p className="m-0 mt-1 px-1.5 text-[11px] text-app-text-muted">{run.note}</p>}
          <p className="m-0 mt-1 px-1.5 text-[10.5px] text-app-text-muted">{t('chat.workflow.totalTokens', { count: run.tokens })}</p>
        </div>
      )}
    </li>
  )
}

export function RunsPanel({ sessionId }: { sessionId: string }) {
  const { t } = useTranslation('chat')
  const runs = useSessionRuns(sessionId)
  const setPanelOpen = useWorkflowRuns((s) => s.setPanelOpen)
  const latestFirst = [...runs].reverse()
  return (
    <aside aria-label={t('chat.workflow.runsPanel')} className="flex w-[300px] shrink-0 flex-col overflow-hidden border-r border-[var(--border-soft)] bg-app-surface">
      <div className="flex shrink-0 items-center justify-between px-3 py-2.5">
        <h2 className="m-0 text-[12.5px] font-semibold text-[var(--text-primary)]">{t('chat.workflow.runsPanel')}</h2>
        <button type="button" onClick={() => setPanelOpen(sessionId, false)} aria-label={t('chat.workflow.close')} title={t('chat.workflow.close')} className="cursor-pointer border-0 bg-transparent p-0 text-[13px] text-app-text-muted hover:text-[var(--text-primary)]">
          ✕
        </button>
      </div>
      {latestFirst.length === 0 ? (
        <p className="m-0 px-3 text-[12px] text-app-text-muted">{t('chat.workflow.noRuns')}</p>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-1.5 overflow-y-auto px-2 pb-3">
          {latestFirst.map((run, index) => (
            <RunItem key={run.id} run={run} open={index === 0} />
          ))}
        </ul>
      )}
    </aside>
  )
}
