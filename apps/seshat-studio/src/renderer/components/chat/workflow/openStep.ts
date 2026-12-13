import { useSessionStore } from '@renderer/stores/session'
import { useUIStore } from '@renderer/stores/ui'
import { useWorkflowRuns } from '@renderer/stores/workflowRuns'
import { stepCall } from './runView'
import type { WorkflowRun } from './runTypes'

// Where a workflow step's detail opens (14.20e2): on the right, where the plan and the sub-agents already show. A build
// opens its own session in the sub-agent panel (what it wrote and did); a checks or review step opens its detail, the
// review's ending on the verdict card with a way to its session.

/** The kinds of the run's workflow, in their order: what `stepCall` needs to find a record's place. */
function kindsOf(run: WorkflowRun) {
  return useWorkflowRuns.getState().workflows.find((w) => w.id === run.workflow)?.steps.map((s) => s.kind) ?? []
}

/** Opens a step's session in the sub-agent panel, live when this window saw it, else as the host kept it. */
export function openStepSession(run: WorkflowRun, recordIndex: number, title: string, task: string) {
  const step = run.steps[recordIndex]
  if (!step) return
  const call = stepCall(run, recordIndex, kindsOf(run))
  const store = useSessionStore.getState()
  // The run's record says what the step is and how it went: its kept session carries no outcome of its own.
  if (step.state !== 'running' || !store.getSubagent(run.session, call)) {
    store.upsertSubagent(run.session, call, {
      agentType: step.preset || step.kind,
      task,
      status: step.state === 'failed' ? 'failed' : step.state === 'running' ? 'running' : 'completed',
      ...(step.session ? { childSessionId: step.session } : {}),
    })
  }
  useUIStore.getState().openRightPanel({
    kind: 'subagent',
    title,
    sessionId: run.session,
    subagentToolUseId: call,
  })
}

/** Opens a step's detail: a build's session, or a checks or review step's own panel. */
export function openRunStep(run: WorkflowRun, recordIndex: number, title: string, task: string) {
  const step = run.steps[recordIndex]
  if (!step) return
  if (step.kind === 'build') return openStepSession(run, recordIndex, title, task)
  useUIStore.getState().openRightPanel({
    kind: 'workflowStep',
    title,
    sessionId: run.session,
    // The panel finds the run and the step by this key.
    workflowStepKey: `${run.id}#${recordIndex}`,
  })
}
