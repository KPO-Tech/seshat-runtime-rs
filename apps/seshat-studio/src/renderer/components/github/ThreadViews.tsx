// Pull requests and issues: the list with its states and search, and one of them with what was said on it.
import { useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import type { CommitsAnswer, FilesAnswer, IssueAnswer, ListState, PullAnswer, Row, Rows } from './githubRead'
import { timeline, type TimelineItem } from './panelView'
import { DiffFiles, Patch } from './DiffView'
import { CommitList } from './CommitList'
import { PullChecks, type OpenCheck } from './CiViews'
import { Answer, Author, Chips, FIELD, Heading, Labels, MUTED, Note, Pages, ROW, StateIcon, Written } from './parts'
import { useGitHubRead } from './useGitHubRead'

/** A list and what is open of it are asked again this often while the window is in front. */
const FOLLOW_MS = 60_000

export type ListPlace = { state: ListState; search: string; page: number; open: number | null; tab: PullTab; check: OpenCheck | null }
export type PullTab = 'conversation' | 'commits' | 'files' | 'checks'
export const firstPlace: ListPlace = { state: 'open', search: '', page: 1, open: null, tab: 'conversation', check: null }

type Props = { project: string; place: ListPlace; onPlace: (place: ListPlace) => void }

export function PullsView({ project, place, onPlace }: Props) {
  if (place.open !== null) return <PullView project={project} number={place.open} place={place} onPlace={onPlace} />
  return <ThreadList project={project} kind="pull" place={place} onPlace={onPlace} />
}

export function IssuesView({ project, place, onPlace }: Props) {
  if (place.open !== null) return <IssueView project={project} number={place.open} onBack={() => onPlace({ ...place, open: null })} />
  return <ThreadList project={project} kind="issue" place={place} onPlace={onPlace} />
}

function ThreadList({ project, kind, place, onPlace }: Props & { kind: 'pull' | 'issue' }) {
  const { t } = useTranslation('github')
  const [typed, setTyped] = useState(place.search)
  const { state, search, page } = place
  const read = useGitHubRead<Rows>(project, { what: kind === 'pull' ? 'pulls' : 'issues', state, search: search || undefined, page }, { refreshMs: FOLLOW_MS })
  const states: ListState[] = kind === 'pull' ? ['open', 'merged', 'closed', 'all'] : ['open', 'closed', 'all']
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <form className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border-soft)] px-3 py-2" onSubmit={(event) => { event.preventDefault(); onPlace({ ...place, search: typed.trim(), page: 1 }) }}>
        <Chips chosen={state} onChoose={(next) => onPlace({ ...place, state: next, page: 1 })} options={states.map((id) => ({ id, label: t(`filter.${id}`) }))} />
        <input className={`${FIELD} flex-1`} type="search" value={typed} placeholder={t('search.placeholder')} aria-label={t('search.label')} onChange={(event) => { setTyped(event.target.value); if (!event.target.value && search) onPlace({ ...place, search: '', page: 1 }) }} />
      </form>
      <div className="min-h-0 flex-1 overflow-auto">
        <Answer read={read}>
          {(rows) => (
            <>
              {rows.items.length === 0 && <Note>{t(kind === 'pull' ? 'pulls.none' : 'issues.none')}</Note>}
              <ul className="m-0 list-none p-0">
                {rows.items.map((row) => <li key={row.number}><ThreadRow row={row} kind={kind} onOpen={() => onPlace({ ...place, open: row.number, tab: 'conversation', check: null })} /></li>)}
              </ul>
              <Pages page={rows.page} more={rows.more} onPage={(next) => onPlace({ ...place, page: next })} />
            </>
          )}
        </Answer>
      </div>
    </div>
  )
}

function ThreadRow({ row, kind, onOpen }: { row: Row; kind: 'pull' | 'issue'; onOpen: () => void }) {
  return (
    <button type="button" className={ROW} onClick={onOpen}>
      <StateIcon state={row.state} kind={kind} />
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex flex-wrap items-center gap-1.5">
          <span className="break-words font-semibold">{row.title}</span>
          <Labels labels={row.labels} />
        </span>
        <span className="flex flex-wrap items-center gap-2">
          <span className={MUTED}>#{row.number}</span>
          <Author user={row.user} date={row.updated_at} />
        </span>
      </span>
      {!!row.comments && <span className={MUTED} aria-hidden="true">💬 {row.comments}</span>}
    </button>
  )
}

function Said({ head, children }: { head: ReactNode; children: ReactNode }) {
  return (
    <article className="mb-2.5 overflow-hidden rounded-[8px] border border-[var(--border-soft)]">
      <header className="flex flex-wrap items-center gap-2 border-b border-[var(--border-soft)] bg-[var(--surface-muted)] px-2.5 py-1.5">{head}</header>
      <div className="px-2.5 py-2">{children}</div>
    </article>
  )
}

function Entry({ item }: { item: TimelineItem }) {
  const { t } = useTranslation('github')
  if (item.kind === 'comment') {
    return <Said head={<Author user={item.comment.user} date={item.at} />}><Written text={item.comment.body} empty={t('noText')} /></Said>
  }
  if (item.kind === 'review') {
    const { review } = item
    return (
      <Said head={<><Author user={review.user} date={review.submitted_at} /><span className="text-[11.5px] font-semibold text-[var(--text-primary)]">{t(`review.${review.state}`, { defaultValue: review.state })}</span></>}>
        <Written text={review.body} empty={t('noText')} />
      </Said>
    )
  }
  const { comment } = item
  // The last lines of the hunk are the ones the comment is about.
  const hunk = comment.diff_hunk?.split('\n')
  return (
    <Said head={<><Author user={comment.user} date={item.at} /><span className={`break-all font-mono ${MUTED}`}>{comment.path}{comment.line ?? comment.original_line ? `:${comment.line ?? comment.original_line}` : ''}</span></>}>
      {hunk && <div className="mb-2 overflow-x-auto rounded-[6px] border border-[var(--border-soft)]"><Patch patch={[hunk[0], ...hunk.slice(1).slice(-5)].join('\n')} /></div>}
      <Written text={comment.body} empty={t('noText')} />
    </Said>
  )
}

function Title({ title, number, state, kind, onBack, children }: { title: string; number: number; state: Row['state']; kind: 'pull' | 'issue'; onBack: () => void; children: ReactNode }) {
  return (
    <Heading onBack={onBack}>
      <h3 className="m-0 flex items-start gap-2 text-[15px] font-bold leading-snug text-[var(--text-primary)]">
        <StateIcon state={state} kind={kind} />
        <span className="min-w-0 break-words">{title} <span className="font-normal text-[var(--text-muted)]">#{number}</span></span>
      </h3>
      <div className="mt-1 flex flex-wrap items-center gap-2">{children}</div>
    </Heading>
  )
}

function PullView({ project, number, place, onPlace }: { project: string; number: number; place: ListPlace; onPlace: (place: ListPlace) => void }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<PullAnswer>(project, { what: 'pull', number }, { refreshMs: FOLLOW_MS })
  const back = () => onPlace({ ...place, open: null })
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-auto">
        {!read.data && <Heading onBack={back} />}
        <Answer read={read}>
          {(answer) => {
            const { pull } = answer
            const state = pull.merged ? 'merged' : pull.state === 'open' ? (pull.draft ? 'draft' : 'open') : 'closed'
            return (
              <>
                <Title title={pull.title} number={pull.number} state={state} kind="pull" onBack={back}>
                  <Author user={pull.user} date={pull.created_at} />
                  <span className="rounded bg-[var(--surface-muted)] px-1.5 font-mono text-[11px] text-[var(--text-secondary)]">{pull.head.label ?? pull.head.ref} → {pull.base.ref}</span>
                  <span className="font-mono text-[11px] text-[var(--accent-success,#3fb950)]">+{pull.additions}</span>
                  <span className="font-mono text-[11px] text-[var(--accent-danger)]">−{pull.deletions}</span>
                  <Labels labels={pull.labels} />
                  {state === 'open' && pull.mergeable_state && <span className={MUTED}>{t(`mergeable.${pull.mergeable_state}`, { defaultValue: '' })}</span>}
                  {pull.requested_reviewers.length > 0 && <span className={MUTED}>{t('pulls.reviewers', { names: pull.requested_reviewers.map((p) => p.login).join(', ') })}</span>}
                </Title>
                <div className="sticky top-0 z-10 flex border-b border-[var(--border-soft)] bg-app-surface px-3 py-1.5">
                  <Chips
                    chosen={place.tab}
                    onChoose={(tab) => onPlace({ ...place, tab })}
                    options={[
                      { id: 'conversation', label: t('pulls.conversation') },
                      { id: 'commits', label: t('pulls.commits', { count: pull.commits }) },
                      { id: 'files', label: t('pulls.files', { count: pull.changed_files }) },
                      { id: 'checks', label: t('pulls.checks') },
                    ]}
                  />
                </div>
                {place.tab === 'conversation' && (
                  <div className="px-3 py-2.5">
                    <Said head={<Author user={pull.user} date={pull.created_at} />}><Written text={pull.body} empty={t('noDescription')} /></Said>
                    {timeline(answer).map((item) => <Entry key={`${item.kind}-${item.kind === 'review' ? item.review.id : item.comment.id}`} item={item} />)}
                    {answer.truncated && <Note>{t('truncated')}</Note>}
                  </div>
                )}
                {place.tab === 'commits' && <PullCommits project={project} number={number} />}
                {place.tab === 'files' && <PullFiles project={project} number={number} />}
                {place.tab === 'checks' && <PullChecks project={project} number={number} open={place.check} onOpen={(check) => onPlace({ ...place, check })} />}
              </>
            )
          }}
        </Answer>
      </div>
    </div>
  )
}

function PullCommits({ project, number }: { project: string; number: number }) {
  const read = useGitHubRead<CommitsAnswer>(project, { what: 'pull_commits', number })
  return <Answer read={read}>{(answer) => <CommitList commits={answer.commits} truncated={answer.truncated} />}</Answer>
}

function PullFiles({ project, number }: { project: string; number: number }) {
  const read = useGitHubRead<FilesAnswer>(project, { what: 'pull_files', number })
  return <Answer read={read}>{(answer) => <DiffFiles files={answer.files} truncated={answer.truncated} />}</Answer>
}

function IssueView({ project, number, onBack }: { project: string; number: number; onBack: () => void }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<IssueAnswer>(project, { what: 'issue', number }, { refreshMs: FOLLOW_MS })
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-auto">
        {!read.data && <Heading onBack={onBack} />}
        <Answer read={read}>
          {({ issue, comments, truncated }) => (
            <>
              <Title title={issue.title} number={issue.number} state={issue.state === 'open' ? 'open' : 'closed'} kind="issue" onBack={onBack}>
                <Author user={issue.user} date={issue.created_at} />
                <Labels labels={issue.labels} />
                {issue.assignees.length > 0 && <span className={MUTED}>{t('issues.assignees', { names: issue.assignees.map((p) => p.login).join(', ') })}</span>}
              </Title>
              <div className="px-3 py-2">
                <Said head={<Author user={issue.user} date={issue.created_at} />}><Written text={issue.body} empty={t('noDescription')} /></Said>
                {comments.map((comment) => <Said key={comment.id} head={<Author user={comment.user} date={comment.created_at} />}><Written text={comment.body} empty={t('noText')} /></Said>)}
                {truncated && <Note>{t('truncated')}</Note>}
              </div>
            </>
          )}
        </Answer>
      </div>
    </div>
  )
}
