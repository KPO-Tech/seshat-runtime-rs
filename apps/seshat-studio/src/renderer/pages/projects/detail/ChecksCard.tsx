import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { api, ApiError } from '@renderer/api/client'
import { UNTITLED_SESSION_TITLE } from '@renderer/lib/sessionTitle'
import { relativeTime } from '@renderer/lib/projectsView'
import type { ChatSession } from '@renderer/stores/session'
import { Close, Plus } from '../icons'

// A project's checks (14.20b): the commands the agent runs to know whether the work is done, which the host runs and reports itself.
// The host proposes them from the project's files; nothing runs until the person confirms them here.

type Check = { name: string; command: string }
type ProjectChecks = { confirmed: Check[] | null; found: Check[] }
type CheckResult = {
  name: string
  command: string
  passed: boolean
  exit_code?: number
  timed_out: boolean
  duration_ms: number
  error?: string
}
type ChecksRun = { at: number; results: CheckResult[] }
type LastRun = { run: ChecksRun; session: ChatSession }

type Props = {
  /** The host's id of the project. */
  projectId: string
  /** The project's conversations, the last active first: the newest run among them is shown. */
  sessions: ChatSession[]
  now: number
}

const inputClass =
  'w-full min-w-0 rounded-md border border-[var(--border-soft)] bg-[var(--surface-root)] px-2 py-1 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]'
const buttonClass =
  'cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2.5 py-1 text-[12px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] disabled:cursor-default disabled:opacity-50'
const primaryClass =
  'cursor-pointer rounded-md border-0 bg-[var(--accent-primary)] px-2.5 py-1 text-[12px] font-medium text-white hover:opacity-90 disabled:cursor-default disabled:opacity-50'

function seconds(ms: number): string {
  return `${(ms / 1000).toFixed(1)} s`
}

function CheckList({ checks }: { checks: Check[] }) {
  return (
    <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
      {checks.map((check) => (
        <li key={check.name} className="min-w-0">
          <div className="text-[12px] font-medium text-[var(--text-primary)]">{check.name}</div>
          <div className="truncate font-mono text-[11px] text-[var(--text-muted)]" title={check.command}>
            {check.command}
          </div>
        </li>
      ))}
    </ul>
  )
}

/** The checks card of a project's page: what the files suggest to confirm, the confirmed checks to change, and the last run. */
export function ChecksCard({ projectId, sessions, now }: Props) {
  const { t } = useTranslation('shell')
  const [checks, setChecks] = useState<ProjectChecks | null>(null)
  const [draft, setDraft] = useState<Check[] | null>(null)
  const [saving, setSaving] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [last, setLast] = useState<LastRun | null>(null)

  const load = useCallback(async () => {
    try {
      setChecks(await api.get<ProjectChecks>(`/projects/${encodeURIComponent(projectId)}/checks`))
    } catch (err) {
      setProblem(err instanceof Error ? err.message : String(err))
    }
  }, [projectId])

  useEffect(() => {
    void load()
  }, [load])

  // The newest run among the project's recent conversations; read again when one of them moves.
  const recent = sessions.slice(0, 5)
  const recentKey = recent.map((session) => `${session.id}:${session.updatedAt ?? ''}`).join(',')
  useEffect(() => {
    let cancelled = false
    void (async () => {
      let newest: LastRun | null = null
      for (const session of recent) {
        try {
          const answer = await api.get<{ run: ChecksRun | null }>(`/sessions/${encodeURIComponent(session.id)}/checks`)
          if (answer.run && (!newest || answer.run.at > newest.run.at)) newest = { run: answer.run, session }
        } catch {
          // a conversation the host does not know (a draft) has no run
        }
      }
      if (!cancelled) setLast(newest)
    })()
    return () => {
      cancelled = true
    }
    // `recent` is read through its key: a new array each render must not read the runs again.
  }, [recentKey])

  const save = async (next: Check[]) => {
    setSaving(true)
    setProblem(null)
    try {
      await api.patch(`/projects/${encodeURIComponent(projectId)}`, { checks: next })
      setDraft(null)
      await load()
    } catch (err) {
      setProblem(err instanceof ApiError || err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  const change = (index: number, field: keyof Check, value: string) =>
    setDraft((rows) => rows && rows.map((row, i) => (i === index ? { ...row, [field]: value } : row)))

  const confirmed = checks?.confirmed ?? null
  return (
    <section className="rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-3.5" aria-label={t('pages.projects.detail.checksCard.title')}>
      <div className="mb-2 flex items-center justify-between">
        <h2 className="m-0 text-[13px] font-semibold text-[var(--text-primary)]">{t('pages.projects.detail.checksCard.title')}</h2>
        {checks && !draft && confirmed && (
          <button type="button" onClick={() => setDraft(confirmed.length ? confirmed : [{ name: '', command: '' }])} className="cursor-pointer border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--accent-text)] hover:underline">
            {t('pages.projects.detail.checksCard.edit')}
          </button>
        )}
      </div>

      {!checks ? (
        <p className="m-0 text-[12px] text-[var(--text-muted)]">{problem ?? t('pages.projects.detail.checksCard.loading')}</p>
      ) : draft ? (
        <div className="flex flex-col gap-2">
          {draft.map((row, index) => (
            <div key={index} className="flex items-start gap-1.5">
              <div className="flex min-w-0 flex-1 flex-col gap-1">
                <input className={inputClass} value={row.name} placeholder={t('pages.projects.detail.checksCard.name')} aria-label={t('pages.projects.detail.checksCard.name')} onChange={(e) => change(index, 'name', e.target.value)} />
                <input className={`${inputClass} font-mono`} value={row.command} placeholder={t('pages.projects.detail.checksCard.command')} aria-label={t('pages.projects.detail.checksCard.command')} onChange={(e) => change(index, 'command', e.target.value)} />
              </div>
              <button type="button" onClick={() => setDraft(draft.filter((_, i) => i !== index))} aria-label={t('pages.projects.detail.checksCard.remove')} title={t('pages.projects.detail.checksCard.remove')} className="mt-1 flex cursor-pointer items-center border-0 bg-transparent p-0 text-[var(--text-muted)] hover:text-[var(--text-primary)]">
                <Close size={13} />
              </button>
            </div>
          ))}
          <button type="button" onClick={() => setDraft([...draft, { name: '', command: '' }])} className="flex w-fit cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-[12px] font-medium text-[var(--accent-text)] hover:underline">
            <Plus size={12} />
            {t('pages.projects.detail.checksCard.add')}
          </button>
          {problem && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
          <div className="flex justify-end gap-2">
            <button type="button" className={buttonClass} onClick={() => { setDraft(null); setProblem(null) }} disabled={saving}>
              {t('pages.projects.detail.checksCard.cancel')}
            </button>
            <button type="button" className={primaryClass} onClick={() => void save(draft)} disabled={saving}>
              {t('pages.projects.detail.checksCard.save')}
            </button>
          </div>
        </div>
      ) : confirmed === null ? (
        <div className="flex flex-col gap-2">
          <p className="m-0 text-[12px] text-[var(--text-muted)]">
            {checks.found.length ? t('pages.projects.detail.checksCard.foundIntro') : t('pages.projects.detail.checksCard.nothingFound')}
          </p>
          {checks.found.length > 0 && <CheckList checks={checks.found} />}
          {problem && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
          <div className="flex justify-end gap-2">
            <button type="button" className={buttonClass} onClick={() => setDraft(checks.found.length ? checks.found : [{ name: '', command: '' }])}>
              {checks.found.length ? t('pages.projects.detail.checksCard.edit') : t('pages.projects.detail.checksCard.add')}
            </button>
            {checks.found.length > 0 && (
              <button type="button" className={primaryClass} onClick={() => void save(checks.found)} disabled={saving}>
                {t('pages.projects.detail.checksCard.confirm')}
              </button>
            )}
          </div>
        </div>
      ) : confirmed.length === 0 ? (
        <p className="m-0 text-[12px] text-[var(--text-muted)]">{t('pages.projects.detail.checksCard.noneChosen')}</p>
      ) : (
        <CheckList checks={confirmed} />
      )}

      {last && !draft && (
        <div className="mt-3 border-t border-[var(--border-soft)] pt-2.5">
          <div className="mb-1.5 flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
            <span className="truncate" title={last.session.title || UNTITLED_SESSION_TITLE}>
              {t('pages.projects.detail.checksCard.lastRun', { title: last.session.title || UNTITLED_SESSION_TITLE })}
            </span>
            <span className="shrink-0">{relativeTime(new Date(last.run.at * 1000).toISOString(), now)}</span>
          </div>
          <ul className="m-0 flex list-none flex-col gap-1 p-0">
            {last.run.results.map((result) => (
              <li key={result.name} className="flex items-center justify-between gap-2 text-[12px]" title={result.error ?? result.command}>
                <span className="flex min-w-0 items-center gap-1.5">
                  <span aria-hidden className={`h-2 w-2 shrink-0 rounded-full ${result.passed ? 'bg-[var(--accent-success)]' : 'bg-[var(--accent-danger)]'}`} />
                  <span className="truncate text-[var(--text-primary)]">{result.name}</span>
                </span>
                <span className={`shrink-0 text-[11px] ${result.passed ? 'text-[var(--text-muted)]' : 'text-[var(--accent-danger)]'}`}>
                  {result.passed
                    ? t('pages.projects.detail.checksCard.passed', { duration: seconds(result.duration_ms) })
                    : result.timed_out
                      ? t('pages.projects.detail.checksCard.timedOut')
                      : result.error
                        ? t('pages.projects.detail.checksCard.couldNotRun')
                        : t('pages.projects.detail.checksCard.failed', { code: result.exit_code ?? '?' })}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  )
}
