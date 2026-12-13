import { describe, expect, it } from 'vitest'
import { activeRun, runEnded, stepCall, stepStates } from './runView'
import type { StepKind, StepRecord, WorkflowRun } from './runTypes'

// The run as the page reads it, without a host: which run goes on, where each step stands, and the key a step's session is
// shown under (14.20e2).

function run(overrides: Partial<WorkflowRun> = {}): WorkflowRun {
  return {
    id: 'run-1',
    session: 's1',
    workflow: 'idea_to_pr',
    request: 'add a subtract function with a test',
    state: 'running',
    step: 0,
    round: 1,
    max_rounds: 2,
    steps: [],
    tokens: 0,
    started_at: 1_700_000_000,
    updated_at: 1_700_000_100,
    ...overrides,
  }
}

function step(kind: StepKind, overrides: Partial<StepRecord> = {}): StepRecord {
  return { kind, state: 'done', round: 1, tokens: 0, started_at: 1_700_000_000, ...overrides }
}

const KINDS: StepKind[] = ['plan', 'build', 'checks', 'review']

describe('runEnded', () => {
  it('is true for every way a run can be over', () => {
    for (const state of ['done', 'stopped', 'failed', 'interrupted'] as const) {
      expect(runEnded(run({ state }))).toBe(true)
    }
  })

  it('is false while the run goes on or waits for the person', () => {
    expect(runEnded(run({ state: 'running' }))).toBe(false)
    expect(runEnded(run({ state: 'waiting_plan' }))).toBe(false)
  })
})

describe('activeRun', () => {
  it('has none when every run ended', () => {
    expect(activeRun([])).toBeUndefined()
    expect(activeRun([run({ id: 'a', state: 'done' }), run({ id: 'b', state: 'stopped' })])).toBeUndefined()
  })

  it('is the last run that did not end, not the first', () => {
    const runs = [run({ id: 'a', state: 'done' }), run({ id: 'b', state: 'running' }), run({ id: 'c', state: 'waiting_plan' })]
    expect(activeRun(runs)?.id).toBe('c')
  })

  it('leaves the runs it was given as they were', () => {
    const runs = [run({ id: 'a', state: 'running' }), run({ id: 'b', state: 'done' })]
    activeRun(runs)
    expect(runs.map((item) => item.id)).toEqual(['a', 'b'])
  })
})

describe('stepStates', () => {
  it('has every step pending before the run reached any', () => {
    expect(stepStates(run(), KINDS)).toEqual(KINDS.map((kind) => ({ kind, index: -1, state: 'pending' })))
  })

  it('takes the last record of a step and ignores the next round', () => {
    const states = stepStates(
      run({
        round: 2,
        steps: [
          step('plan', { round: 1, state: 'done' }),
          step('build', { round: 1, state: 'done' }),
          step('checks', { round: 1, state: 'done' }),
          step('review', { round: 1, state: 'done', note: 'changes asked' }),
          step('build', { round: 2, state: 'running' }),
        ],
      }),
      KINDS,
    )
    expect(states).toEqual([
      // The plan is the run's own: it is not run again in a round, so its first-round record still answers.
      { kind: 'plan', index: 0, state: 'done' },
      { kind: 'build', index: 4, state: 'running' },
      // Not reached in round 2 yet.
      { kind: 'checks', index: -1, state: 'pending' },
      { kind: 'review', index: -1, state: 'pending' },
    ])
  })

  it('reports a failed step and a skipped one as they were kept', () => {
    const states = stepStates(
      run({ steps: [step('plan', { state: 'done' }), step('build', { state: 'failed' }), step('checks', { state: 'skipped' })] }),
      KINDS,
    )
    expect(states.map((entry) => entry.state)).toEqual(['done', 'failed', 'skipped', 'pending'])
  })

  it('has nothing to place when the workflow is unknown', () => {
    expect(stepStates(run({ steps: [step('build')] }), [])).toEqual([])
  })
})

describe('stepCall', () => {
  it('names a step by the run, its place in the workflow and its round', () => {
    const planned = run({
      steps: [step('plan', { round: 1 }), step('build', { round: 2 })],
    })
    expect(stepCall(planned, 0, KINDS)).toBe('run-1/0/1')
    expect(stepCall(planned, 1, KINDS)).toBe('run-1/1/2')
  })

  it('is the first step when the workflow has no such kind or the record is gone', () => {
    expect(stepCall(run({ steps: [step('build', { round: 3 })] }), 0, [])).toBe('run-1/0/3')
    expect(stepCall(run(), 7, KINDS)).toBe('run-1/0/1')
  })
})

describe('a run that opens a pull request (14.20d2)', () => {
  const kinds = ['plan', 'build', 'checks', 'review', 'pull_request', 'merge'] as const
  const record = (kind: (typeof kinds)[number], state: 'running' | 'done', round = 1) => ({
    kind,
    state,
    round,
    tokens: 0,
    started_at: 1
  })
  const base = {
    id: 'run_1',
    session: 's',
    workflow: 'idea_to_pr',
    request: 'x',
    step: 4,
    round: 1,
    max_rounds: 2,
    tokens: 0,
    started_at: 1,
    updated_at: 1,
    steps: [record('plan', 'done'), record('build', 'done'), record('checks', 'done'), record('review', 'done'), record('pull_request', 'running')]
  }

  it('is still going on while it waits for the push or for the merge, and over once done', () => {
    expect(activeRun([{ ...base, state: 'waiting_push' }])?.id).toBe('run_1')
    expect(activeRun([{ ...base, state: 'waiting_merge' }])?.id).toBe('run_1')
    expect(runEnded({ ...base, state: 'waiting_push' })).toBe(false)
    expect(runEnded({ ...base, state: 'done' })).toBe(true)
  })

  it('shows the pull request step as running while the push waits and the merge as not reached', () => {
    const states = stepStates({ ...base, state: 'waiting_push' }, [...kinds]).map((s) => [s.kind, s.state])
    expect(states).toEqual([
      ['plan', 'done'],
      ['build', 'done'],
      ['checks', 'done'],
      ['review', 'done'],
      ['pull_request', 'running'],
      ['merge', 'pending']
    ])
  })
})
