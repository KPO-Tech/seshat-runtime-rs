import { useState } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { AlarmClock, Delete, Down, Pause, Play, Refresh, Right } from '@icon-park/react'
import { PageTitle } from '@renderer/components/ui/PageTitle'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { deleteJob, pauseJob, resumeJob, runJob, runLength, showInterval, showMoment, type Job, type JobEntry, type JobRun } from './jobs'
import { useJobs } from './useJobs'

const STATE = 'flex items-center justify-center py-16 text-[13px] font-semibold text-[var(--text-muted)]'
const BUTTON =
  'flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border-soft)] bg-transparent px-3 text-[12.5px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-50'

const PILL: Record<Job['status'], string> = {
  active: 'bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]',
  paused: 'bg-[var(--surface-muted)] text-[var(--text-secondary)]',
  done: 'bg-[var(--surface-muted)] text-[var(--text-muted)]'
}

type Translate = (key: string, options?: Record<string, unknown>) => string

function triggerText(job: Job, t: Translate): string {
  const trigger = job.trigger
  if (trigger.type === 'cron') return t('trigger.cron', { expr: trigger.expr })
  if (trigger.type === 'every') return t('trigger.every', { interval: showInterval(trigger.seconds) })
  return t('trigger.once', { at: showMoment(trigger.at) })
}

function Fact({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <dt className="text-[var(--text-muted)]">{label}</dt>
      <dd className="m-0 truncate text-[var(--text-primary)]" title={value}>
        {value}
      </dd>
    </div>
  )
}

function RunLine({ run, open }: { run: JobRun; open: (session: string) => void }) {
  const { t } = useTranslation('automation')
  const length = runLength(run)
  return (
    <li className="flex min-w-0 items-center gap-3 text-[12.5px] text-[var(--text-secondary)]">
      <span className={`w-16 shrink-0 font-medium ${run.status === 'error' ? 'text-[var(--accent-danger)]' : ''}`}>{t(`run.${run.status}`)}</span>
      <span className="shrink-0">{showMoment(run.started_at)}</span>
      {length && <span className="shrink-0 text-[var(--text-muted)]">{length}</span>}
      {run.error && (
        <span className="min-w-0 truncate text-[var(--accent-danger)]" title={run.error}>
          {run.error}
        </span>
      )}
      {run.session && (
        <button
          type="button"
          onClick={() => open(run.session as string)}
          className="ml-auto flex shrink-0 cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-[12.5px] text-[var(--accent-text)] hover:underline"
        >
          {t('openConversation')}
          <Right theme="outline" size={12} />
        </button>
      )}
    </li>
  )
}

function JobCard({ entry, reload }: { entry: JobEntry; reload: () => Promise<void> }) {
  const { t } = useTranslation('automation')
  const navigate = useNavigate()
  const { job, runs } = entry
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [showRuns, setShowRuns] = useState(false)
  const running = runs.some((run) => run.status === 'running')
  const open = (session: string) => navigate(`/conversation/${encodeURIComponent(session)}`)

  const act = async (action: () => Promise<unknown>) => {
    setBusy(true)
    setProblem(null)
    try {
      await action()
      await reload()
    } catch (e) {
      setProblem(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  const remove = async () => {
    if (await confirmAction(t('confirmDelete', { name: job.name }))) await act(() => deleteJob(job.id))
  }

  const lastRun = job.last_run_at
    ? `${showMoment(job.last_run_at)}${job.last_status ? ` · ${t(`run.${job.last_status}`, { defaultValue: job.last_status })}` : ''}`
    : t('fact.never')

  return (
    <article className="flex min-w-0 flex-col gap-3 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="flex min-w-0 items-start gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <h3 className="m-0 max-w-full truncate text-[14.5px] font-semibold text-[var(--text-primary)]">{job.name}</h3>
            <span className={`rounded-md px-2 py-0.5 text-[11px] font-medium ${PILL[job.status]}`}>{running ? t('status.running') : t(`status.${job.status}`)}</span>
            {job.mode === 'auto' && (
              <span className="rounded-md bg-[var(--surface-muted)] px-2 py-0.5 text-[11px] font-medium text-[var(--text-secondary)]" title={t('mode.autoHint')}>
                {t('mode.auto')}
              </span>
            )}
          </div>
          {job.description && <p className="m-0 mt-1 text-[12.5px] leading-[19px] text-[var(--text-secondary)]">{job.description}</p>}
          <p className="m-0 mt-1 line-clamp-2 text-[12.5px] leading-[19px] text-[var(--text-muted)]" title={job.task}>
            {job.task}
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-2">
          <button type="button" className={BUTTON} disabled={busy || running} onClick={() => void act(() => runJob(job.id))}>
            <Play theme="outline" size={13} />
            {t('runNow')}
          </button>
          {job.status === 'active' && (
            <button type="button" className={BUTTON} disabled={busy} onClick={() => void act(() => pauseJob(job.id))}>
              <Pause theme="outline" size={13} />
              {t('pause')}
            </button>
          )}
          {job.status === 'paused' && (
            <button type="button" className={BUTTON} disabled={busy} onClick={() => void act(() => resumeJob(job.id))}>
              <Refresh theme="outline" size={13} />
              {t('resume')}
            </button>
          )}
          <button type="button" aria-label={t('delete')} title={t('delete')} className={`${BUTTON} px-2`} disabled={busy} onClick={() => void remove()}>
            <Delete theme="outline" size={14} />
          </button>
        </div>
      </div>

      <dl className="m-0 grid grid-cols-[repeat(auto-fit,minmax(180px,1fr))] gap-x-4 gap-y-1.5 text-[12.5px]">
        <Fact label={t('fact.schedule')} value={triggerText(job, t)} />
        <Fact label={t('fact.next')} value={job.status === 'active' && job.next_run_at ? showMoment(job.next_run_at) : t('fact.none')} />
        <Fact label={t('fact.last')} value={lastRun} />
        <Fact label={t('fact.runs')} value={job.max_runs ? `${job.run_count} / ${job.max_runs}` : String(job.run_count)} />
      </dl>

      {problem && <p className="m-0 text-[12.5px] text-[var(--accent-danger)]">{problem}</p>}

      {runs.length > 0 && (
        <div>
          <button
            type="button"
            onClick={() => setShowRuns((value) => !value)}
            aria-expanded={showRuns}
            className="flex cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-[12.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            {showRuns ? <Down theme="outline" size={12} /> : <Right theme="outline" size={12} />}
            {t('history', { count: runs.length })}
          </button>
          {showRuns && (
            <ul className="m-0 mt-2 flex list-none flex-col gap-1.5 p-0">
              {runs.map((run) => (
                <RunLine key={run.id} run={run} open={open} />
              ))}
            </ul>
          )}
        </div>
      )}
    </article>
  )
}

export function AutomationPage() {
  const { t } = useTranslation('automation')
  const { entries, loading, error, reload } = useJobs()

  return (
    <section className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden px-8 pt-5">
      <header className="flex shrink-0 items-center gap-3.5">
        <span className="flex size-12 shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]">
          <AlarmClock theme="filled" size={24} fill="currentColor" />
        </span>
        <div className="min-w-0">
          <PageTitle>{t('title')}</PageTitle>
          <p className="m-0 mt-0.5 text-[13px] text-[var(--text-muted)]">{t('subtitle')}</p>
        </div>
      </header>

      <div className="no-scrollbar mt-5 min-h-0 flex-1 overflow-y-auto pb-8">
        {loading && <div className={STATE}>{t('loading')}</div>}
        {!loading && error && (
          <div className={`${STATE} gap-3`}>
            <span className="text-[var(--accent-danger)]">{t('error')}</span>
            <button type="button" onClick={() => void reload()} className={BUTTON}>
              {t('retry')}
            </button>
          </div>
        )}
        {!loading && !error && entries.length === 0 && (
          <div className="mx-auto flex max-w-[520px] flex-col items-center gap-2 py-16 text-center">
            <span className="text-[14px] font-semibold text-[var(--text-primary)]">{t('empty.title')}</span>
            <span className="text-[13px] leading-[20px] text-[var(--text-muted)]">{t('empty.body')}</span>
          </div>
        )}
        {entries.length > 0 && (
          <div className="grid grid-cols-[minmax(0,1fr)] gap-3">
            {entries.map((entry) => (
              <JobCard key={entry.job.id} entry={entry} reload={reload} />
            ))}
          </div>
        )}
      </div>
    </section>
  )
}
