import { api } from '@renderer/api/client'

// The scheduled jobs the host runs by itself (18.9): the agent makes and changes them (`schedule_job`, `update_job`); here the person
// looks at them, runs one now, pauses or resumes it, and deletes it.

export type JobTrigger = { type: 'cron'; expr: string } | { type: 'every'; seconds: number } | { type: 'once'; at: number }

export type JobStatus = 'active' | 'paused' | 'done'

export type Job = {
  id: string
  name: string
  description: string
  trigger: JobTrigger
  task: string
  model?: string | null
  agent?: string | null
  mode: 'read_only' | 'auto'
  max_duration: number
  max_runs?: number | null
  run_count: number
  status: JobStatus
  last_run_at?: number | null
  last_status?: string | null
  last_session?: string | null
  next_run_at?: number | null
  run_requested: boolean
  created_at: number
}

export type JobRun = {
  id: string
  job_id: string
  started_at: number
  ended_at?: number | null
  status: 'running' | 'success' | 'error'
  session?: string | null
  error?: string | null
}

export type JobEntry = { job: Job; runs: JobRun[] }

export async function fetchJobs(): Promise<JobEntry[]> {
  const answer = await api.get<{ jobs: JobEntry[] }>('/automation/jobs')
  return answer.jobs ?? []
}

const path = (id: string, action = '') => `/automation/jobs/${encodeURIComponent(id)}${action}`

export const pauseJob = (id: string) => api.post<Job>(path(id, '/pause'), {})
export const resumeJob = (id: string) => api.post<Job>(path(id, '/resume'), {})
export const runJob = (id: string) => api.post<Job>(path(id, '/run'), {})
export const deleteJob = (id: string) => api.delete(path(id))

/** An interval of seconds as `1h30m`, the way it is written to make one. */
export function showInterval(seconds: number): string {
  const parts: [number, string][] = [
    [Math.floor(seconds / 86_400), 'd'],
    [Math.floor((seconds % 86_400) / 3600), 'h'],
    [Math.floor((seconds % 3600) / 60), 'm'],
    [seconds % 60, 's']
  ]
  return parts
    .filter(([value]) => value > 0)
    .map(([value, unit]) => `${value}${unit}`)
    .join('')
}

/** A moment (seconds since the epoch) in the person's own language and zone. */
export function showMoment(seconds: number, locale?: string): string {
  return new Date(seconds * 1000).toLocaleString(locale, { dateStyle: 'medium', timeStyle: 'short' })
}

/** How long a run took, `4s`, `2m10s`; nothing while it goes on. */
export function runLength(run: Pick<JobRun, 'started_at' | 'ended_at'>): string {
  return run.ended_at == null ? '' : showInterval(Math.max(0, run.ended_at - run.started_at)) || '0s'
}

/** The jobs to show first: the ones that run soonest, then the paused, then the done. */
export function arrangeJobs(entries: JobEntry[]): JobEntry[] {
  const rank = (status: JobStatus) => (status === 'active' ? 0 : status === 'paused' ? 1 : 2)
  return [...entries].sort(
    (a, b) =>
      rank(a.job.status) - rank(b.job.status) ||
      (a.job.next_run_at ?? Number.MAX_SAFE_INTEGER) - (b.job.next_run_at ?? Number.MAX_SAFE_INTEGER) ||
      a.job.name.localeCompare(b.job.name)
  )
}
