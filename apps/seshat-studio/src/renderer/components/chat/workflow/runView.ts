import type { StepKind, StepState, WorkflowRun } from './runTypes'

// What the page reads of a run without asking the host: which run is going on, where each step stands, and the key a step's
// session is shown under. Pure functions of the run as `/runs/{id}` gives it, so they are tested with no store and no network.

/** Whether a run is over. */
export function runEnded(run: WorkflowRun): boolean {
  return run.state === 'done' || run.state === 'stopped' || run.state === 'failed' || run.state === 'interrupted'
}

/** The run going on in a conversation, or waiting for the person; none when every run ended. */
export function activeRun(runs: WorkflowRun[]): WorkflowRun | undefined {
  return [...runs].reverse().find((run) => !runEnded(run))
}

/**
 * Where each of a workflow's steps stands in a run's current round: the last record of that kind in it. The plan is the run's
 * own and is not run again in a round, so its record is taken whatever round it is from.
 */
export function stepStates(run: WorkflowRun, kinds: StepKind[]): Array<{ kind: StepKind; index: number; state: StepState | 'pending' }> {
  return kinds.map((kind) => {
    let found = -1
    run.steps.forEach((step, index) => {
      if (step.kind === kind && (step.round === run.round || kind === 'plan')) found = index
    })
    return { kind, index: found, state: found >= 0 ? run.steps[found].state : 'pending' }
  })
}

/**
 * The key a step's session is shown under, as a sub-agent is under its call: `<run>/<index in the workflow>/<round>`. The
 * records of a run do not carry the workflow's own index (a build runs again in a later round), so it is looked up from the
 * kinds; an unknown kind, or a record that is gone, reads as the first step.
 */
export function stepCall(run: WorkflowRun, recordIndex: number, kinds: StepKind[]): string {
  const step = run.steps[recordIndex]
  const index = Math.max(0, kinds.findIndex((kind) => kind === step?.kind))
  return `${run.id}/${index}/${step?.round ?? 1}`
}
