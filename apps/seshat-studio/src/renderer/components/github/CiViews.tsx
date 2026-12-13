// The CI and the releases (22.3): a pull request's checks, the workflow runs with their jobs and logs, the releases.
import { useState } from 'react'
import { CheckOne, CloseOne, Loading, Minus } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { openInBrowser } from '@renderer/components/plugins/github/openInBrowser'
import type { Person } from './githubRead'
import { checkState, fileSize, neverStarted, type CheckState } from './panelView'
import { Answer, Author, BUTTON, Heading, MUTED, Note, OnGitHub, Pages, ROW, Written } from './parts'
import { useGitHubRead } from './useGitHubRead'

/** Runs and what is open of them are asked again this often while the window is in front: faster while one runs. */
const RUNNING_MS = 15_000
const QUIET_MS = 60_000

type Check = { name: string; state: CheckState; detail?: string; url?: string; run?: number; job?: number }
type ChecksAnswer = { summary: string; checks: Check[]; unread: string[]; sha: string }
type Run = {
  id: number
  name?: string | null
  display_title?: string | null
  status: string
  conclusion?: string | null
  head_branch?: string | null
  head_sha: string
  event: string
  run_number: number
  created_at: string
  updated_at: string
  html_url: string
  actor?: Person | null
}
type RunsAnswer = { items: Run[]; more: boolean; page: number }
type Job = {
  id: number
  name: string
  status: string
  conclusion?: string | null
  html_url: string
  steps: { number: number; name: string; status: string; conclusion?: string | null }[]
}
type JobsAnswer = { jobs: Job[]; truncated: boolean }
type LogAnswer = { text: string; errors: string[]; truncated: boolean }
type NotesAnswer = { notes: { level?: string | null; title?: string | null; message?: string | null }[]; unread: boolean }
type Release = {
  id: number
  name?: string | null
  tag_name: string
  draft: boolean
  prerelease: boolean
  created_at: string
  published_at?: string | null
  author?: Person | null
  body?: string | null
  html_url: string
  assets: { name: string; size: number; download_count: number; browser_download_url: string }[]
}
type ReleasesAnswer = { items: Release[]; more: boolean; page: number }

export function CheckIcon({ state }: { state: CheckState }) {
  const { t } = useTranslation('github')
  const [icon, color] = state === 'passing' ? [<CheckOne key="i" size={14} />, 'text-[var(--accent-success,#3fb950)]']
    : state === 'failing' ? [<CloseOne key="i" size={14} />, 'text-[var(--accent-danger)]']
      : state === 'pending' ? [<Loading key="i" size={14} />, 'text-[#d29922]']
        : [<Minus key="i" size={14} />, 'text-[var(--text-muted)]']
  return <span className={`mt-0.5 flex shrink-0 ${color}`} title={t(`checks.state.${state}`)} aria-label={t(`checks.state.${state}`)}>{icon}</span>
}

/** The check whose run is open under it, and the job of it whose log is. */
export type OpenCheck = { key: string; job: number | null }

export function PullChecks({ project, number, open, onOpen }: { project: string; number: number; open: OpenCheck | null; onOpen: (open: OpenCheck | null) => void }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<ChecksAnswer>(project, { what: 'pull_checks', number }, { refreshMs: RUNNING_MS })
  return (
    <Answer read={read}>
      {(answer) => (
        <>
          <p className={`m-0 px-3 py-2 ${MUTED}`}>
            {t(`checks.summary.${answer.summary}`)}
            {answer.unread.includes('check_runs') && ` ${t('checks.otherAppsMissing')}`}
          </p>
          <ul className="m-0 list-none p-0">
            {answer.checks.map((check, index) => {
              const key = `${check.name}-${index}`
              const shown = open?.key === key
              const { run } = check
              // A check of a workflow opens its jobs here; another one has only its own page.
              return (
                <li key={key}>
                  <button
                    type="button"
                    className={ROW}
                    disabled={run === undefined && !check.url}
                    aria-expanded={run === undefined ? undefined : shown}
                    title={run === undefined && check.url ? t('openOnGitHub') : undefined}
                    onClick={() => {
                      if (run !== undefined) onOpen(shown ? null : { key, job: null })
                      else if (check.url) void openInBrowser(check.url)
                    }}
                  >
                    <CheckIcon state={check.state} />
                    <span className="min-w-0 flex-1 break-words">{check.name}</span>
                    {check.detail && <span className={MUTED}>{check.detail}</span>}
                    {run !== undefined && <span aria-hidden="true" className={MUTED}>{shown ? '▾' : '▸'}</span>}
                  </button>
                  {shown && run !== undefined && (
                    <div className="border-b border-[var(--border-soft)] pl-5">
                      <RunJobs project={project} run={run} only={check.job} job={open.job} onJob={(job) => onOpen({ key, job })} />
                    </div>
                  )}
                </li>
              )
            })}
          </ul>
        </>
      )}
    </Answer>
  )
}

export type ActionsPlace = { page: number; run: { id: number; title: string; url: string } | null; job: number | null }
export const firstActions: ActionsPlace = { page: 1, run: null, job: null }

export function ActionsView({ project, place, onPlace }: { project: string; place: ActionsPlace; onPlace: (place: ActionsPlace) => void }) {
  if (place.run) return <RunView project={project} run={place.run} job={place.job} onPlace={(job) => onPlace({ ...place, job })} onBack={() => onPlace({ ...place, run: null, job: null })} />
  return <RunList project={project} page={place.page} onPage={(page) => onPlace({ ...place, page })} onOpen={(run) => onPlace({ ...place, run, job: null })} />
}

function RunList({ project, page, onPage, onOpen }: { project: string; page: number; onPage: (page: number) => void; onOpen: (run: NonNullable<ActionsPlace['run']>) => void }) {
  const { t } = useTranslation('github')
  const [running, setRunning] = useState(false)
  const read = useGitHubRead<RunsAnswer>(project, { what: 'runs', page }, { refreshMs: running ? RUNNING_MS : QUIET_MS })
  const now = read.data?.items.some((run) => run.status !== 'completed') ?? false
  if (now !== running) setRunning(now)
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <Answer read={read}>
        {(answer) => (
          <>
            {answer.items.length === 0 && <Note>{t('actions.none')}</Note>}
            <ul className="m-0 list-none p-0">
              {answer.items.map((run) => (
                <li key={run.id}>
                  <button type="button" className={ROW} onClick={() => onOpen({ id: run.id, title: run.display_title ?? run.name ?? `#${run.run_number}`, url: run.html_url })}>
                    <CheckIcon state={checkState(run.status, run.conclusion)} />
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="break-words font-semibold">{run.display_title ?? run.name}</span>
                      <span className="flex flex-wrap items-center gap-2">
                        <span className={MUTED}>{run.name} #{run.run_number} · {run.event}{run.head_branch ? ` · ${run.head_branch}` : ''}</span>
                        <Author user={run.actor} date={run.created_at} />
                      </span>
                    </span>
                  </button>
                </li>
              ))}
            </ul>
            <Pages page={answer.page} more={answer.more} onPage={onPage} />
          </>
        )}
      </Answer>
    </div>
  )
}

function RunView({ project, run, job, onPlace, onBack }: { project: string; run: NonNullable<ActionsPlace['run']>; job: number | null; onPlace: (job: number | null) => void; onBack: () => void }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-auto">
        <Heading onBack={onBack}>
          <h3 className="m-0 break-words text-[14px] font-bold text-[var(--text-primary)]">{run.title}</h3>
        </Heading>
        <RunJobs project={project} run={run.id} job={job} onJob={onPlace} />
      </div>
    </div>
  )
}

/** The jobs of a run with their steps; with `only`, that one alone. One log is open at a time. */
function RunJobs({ project, run, only, job, onJob }: { project: string; run: number; only?: number; job: number | null; onJob: (job: number | null) => void }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<JobsAnswer>(project, { what: 'jobs', run }, { refreshMs: RUNNING_MS })
  return (
    <Answer read={read}>
      {(answer) => {
        const alone = answer.jobs.filter((item) => item.id === only)
        return (
          <>
            {(alone.length ? alone : answer.jobs).map((item) => (
              <section key={item.id} className="border-b border-[var(--border-soft)] last:border-b-0">
                <div className="flex items-center gap-2 px-3 py-1.5">
                  <CheckIcon state={checkState(item.status, item.conclusion)} />
                  <span className="min-w-0 flex-1 break-words text-[12.5px] font-semibold text-[var(--text-primary)]">{item.name}</span>
                  {item.status === 'completed' && item.steps.length > 0 && (
                    <button type="button" className={BUTTON} aria-expanded={job === item.id} onClick={() => onJob(job === item.id ? null : item.id)}>
                      {t(job === item.id ? 'actions.hideLog' : 'actions.showLog')}
                    </button>
                  )}
                </div>
                <ol className="m-0 list-none pb-1.5 pl-8 pr-3">
                  {item.steps.map((step) => (
                    <li key={step.number} className="flex items-center gap-2 py-0.5 text-[12px] text-[var(--text-secondary)]">
                      <CheckIcon state={checkState(step.status, step.conclusion)} />
                      <span className="min-w-0 break-words">{step.name}</span>
                    </li>
                  ))}
                </ol>
                {neverStarted(item) && <NeverStarted project={project} job={item.id} />}
                {job === item.id && <JobLog project={project} job={item.id} />}
              </section>
            ))}
            {answer.truncated && <Note>{t('truncated')}</Note>}
          </>
        )
      }}
    </Answer>
  )
}

/** A job GitHub never started: said, with what GitHub says of it. */
function NeverStarted({ project, job }: { project: string; job: number }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<NotesAnswer>(project, { what: 'job_notes', job })
  return (
    <div className="pb-2 pl-8 pr-3">
      <p className="m-0 text-[12px] font-semibold text-[var(--text-secondary)]">{t('actions.neverStarted')}</p>
      {/* GitHub's own words, as plain text. */}
      {read.data?.notes.map((note, index) => note.message && (
        <p key={index} className="m-0 mt-1 whitespace-pre-wrap break-words text-[12px] text-[var(--text-muted)]">{note.message}</p>
      ))}
      {read.data?.unread && <p className={`m-0 mt-1 ${MUTED}`}>{t('actions.notesUnread')}</p>}
    </div>
  )
}

function JobLog({ project, job }: { project: string; job: number }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<LogAnswer>(project, { what: 'job_log', job })
  return (
    <Answer read={read}>
      {(log) => (
        <div className="px-3 pb-3">
          {log.errors.length > 0 && (
            <div className="mb-2 rounded-[8px] border border-[var(--accent-danger)]/40 bg-[var(--accent-danger)]/10 px-2.5 py-1.5">
              <p className="m-0 text-[11.5px] font-bold text-[var(--accent-danger)]">{t('actions.errors', { count: log.errors.length })}</p>
              {log.errors.map((line, index) => <p key={index} className="m-0 break-all font-mono text-[11.5px] text-[var(--text-primary)]">{line}</p>)}
            </div>
          )}
          {log.truncated && <p className={`m-0 mb-1 ${MUTED}`}>{t('actions.logEnd')}</p>}
          <pre className="m-0 max-h-[420px] overflow-auto rounded-[8px] bg-[var(--color-code-bg)] p-2.5 font-mono text-[11px] leading-[16px] text-[var(--color-code-fg)]">{log.text}</pre>
        </div>
      )}
    </Answer>
  )
}

export function ReleasesView({ project }: { project: string }) {
  const { t, i18n } = useTranslation('github')
  const [page, setPage] = useState(1)
  const read = useGitHubRead<ReleasesAnswer>(project, { what: 'releases', page })
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <Answer read={read}>
        {(answer) => (
          <>
            {answer.items.length === 0 && <Note>{t('releases.none')}</Note>}
            {answer.items.map((release) => (
              <article key={release.id} className="border-b border-[var(--border-soft)] px-3 py-3">
                <header className="flex flex-wrap items-center justify-between gap-2">
                  <h3 className="m-0 flex min-w-0 flex-wrap items-center gap-2 text-[14px] font-bold text-[var(--text-primary)]">
                    <span className="break-words">{release.name || release.tag_name}</span>
                    <span className="rounded bg-[var(--surface-muted)] px-1.5 font-mono text-[11px] font-normal text-[var(--text-secondary)]">{release.tag_name}</span>
                    {release.draft && <span className="rounded-full border border-[var(--border-soft)] px-1.5 text-[10.5px] font-normal text-[var(--text-muted)]">{t('releases.draft')}</span>}
                    {release.prerelease && <span className="rounded-full border border-[#d29922] px-1.5 text-[10.5px] font-normal text-[#d29922]">{t('releases.prerelease')}</span>}
                  </h3>
                  <OnGitHub url={release.html_url} />
                </header>
                <div className="my-1.5"><Author user={release.author} date={release.published_at ?? release.created_at} /></div>
                <Written text={release.body} empty={t('noDescription')} />
                {release.assets.length > 0 && (
                  <ul className="mb-0 mt-2 list-none p-0">
                    {release.assets.map((asset) => (
                      <li key={asset.name}>
                        <button type="button" className={`${ROW} !py-1`} title={t('openOnGitHub')} onClick={() => void openInBrowser(asset.browser_download_url)}>
                          <span className="min-w-0 flex-1 break-all font-mono !text-[11.5px]">{asset.name}</span>
                          <span className={MUTED}>{fileSize(asset.size, i18n.language)} · {t('releases.downloads', { count: asset.download_count })}</span>
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </article>
            ))}
            <Pages page={answer.page} more={answer.more} onPage={setPage} />
          </>
        )}
      </Answer>
    </div>
  )
}
