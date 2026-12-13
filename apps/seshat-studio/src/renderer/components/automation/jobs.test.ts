import { describe, expect, it } from 'vitest'
import { arrangeJobs, runLength, showInterval, type Job, type JobEntry } from './jobs'

const job = (over: Partial<Job>): JobEntry => ({
  job: { id: 'j', name: 'a', description: '', trigger: { type: 'every', seconds: 60 }, task: 't', mode: 'read_only', max_duration: 1800, run_count: 0, status: 'active', run_requested: false, created_at: 0, ...over },
  runs: []
})

describe('showInterval', () => {
  it('writes the units that are there', () => {
    expect(showInterval(5400)).toBe('1h30m')
    expect(showInterval(172_800)).toBe('2d')
    expect(showInterval(90)).toBe('1m30s')
  })
})

describe('runLength', () => {
  it('is empty while the run goes on', () => {
    expect(runLength({ started_at: 10, ended_at: null })).toBe('')
    expect(runLength({ started_at: 10, ended_at: 14 })).toBe('4s')
    expect(runLength({ started_at: 10, ended_at: 10 })).toBe('0s')
  })
})

describe('arrangeJobs', () => {
  it('puts the soonest active first, then paused, then done', () => {
    const rows = arrangeJobs([
      job({ id: 'done', name: 'done', status: 'done' }),
      job({ id: 'paused', name: 'paused', status: 'paused' }),
      job({ id: 'late', name: 'late', next_run_at: 200 }),
      job({ id: 'soon', name: 'soon', next_run_at: 100 })
    ])
    expect(rows.map((row) => row.job.id)).toEqual(['soon', 'late', 'paused', 'done'])
  })
})
