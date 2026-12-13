// The history of a branch (22.3): its commits, one commit with its changes, and what a branch holds that another does
// not.
import { useTranslation } from 'react-i18next'
import type { ChangedFile, Commit, CommitsAnswer } from './githubRead'
import { subject, type Branches } from './panelView'
import { BranchPicker } from './BranchPicker'
import { CommitList } from './CommitList'
import { DiffFiles } from './DiffView'
import { Answer, Author, BUTTON, Heading, MUTED, Note, Pages } from './parts'
import { useGitHubRead } from './useGitHubRead'

export type HistoryPlace = { branch: string | null; page: number; commit: string | null; compare: string | null }
export const firstHistory: HistoryPlace = { branch: null, page: 1, commit: null, compare: null }

type CommitAnswer = { commit: Commit; stats: { additions: number; deletions: number }; files: ChangedFile[]; truncated: boolean }
type CompareAnswer = { status: string; ahead_by: number; behind_by: number; commits: Commit[]; files: ChangedFile[]; truncated: boolean; html_url: string }

type Props = { project: string; branches: Branches; at: string; place: HistoryPlace; onPlace: (place: HistoryPlace) => void }

export function HistoryView({ project, branches, at, place, onPlace }: Props) {
  const { t } = useTranslation('github')

  if (place.commit) return <CommitView project={project} sha={place.commit} onBack={() => onPlace({ ...place, commit: null })} />

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-[var(--border-soft)] px-3 py-2">
        <BranchPicker label={t('source.branch')} value={at} branches={branches} onChoose={(branch) => onPlace({ ...place, branch, page: 1 })} />
        <span className={MUTED}>{t('history.compareWith')}</span>
        <BranchPicker
          label={t('history.compareWith')}
          value={place.compare && place.compare !== at ? place.compare : ''}
          branches={branches}
          without={at}
          nothing={t('history.noComparison')}
          onChoose={(compare) => onPlace({ ...place, compare: compare || null })}
        />
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {place.compare && place.compare !== at
          ? <Comparison project={project} base={place.compare} head={at} onOpen={(commit) => onPlace({ ...place, commit })} />
          : <Commits project={project} at={at} page={place.page} onPage={(page) => onPlace({ ...place, page })} onOpen={(commit) => onPlace({ ...place, commit })} />}
      </div>
    </div>
  )
}

function Commits({ project, at, page, onPage, onOpen }: { project: string; at: string; page: number; onPage: (page: number) => void; onOpen: (sha: string) => void }) {
  const read = useGitHubRead<CommitsAnswer>(project, { what: 'commits', at, page })
  return (
    <Answer read={read}>
      {(answer) => (
        <>
          <CommitList commits={answer.commits} onOpen={onOpen} />
          <Pages page={page} more={answer.more ?? false} onPage={onPage} />
        </>
      )}
    </Answer>
  )
}

function Comparison({ project, base, head, onOpen }: { project: string; base: string; head: string; onOpen: (sha: string) => void }) {
  const { t } = useTranslation('github')
  const read = useGitHubRead<CompareAnswer>(project, { what: 'compare', base, head })
  return (
    <Answer read={read}>
      {(answer) => (
        <>
          <p className="m-0 px-3 py-2 text-[12px] text-[var(--text-secondary)]">{t('history.compared', { head, base, ahead: answer.ahead_by, behind: answer.behind_by })}</p>
          {answer.commits.length === 0 ? <Note>{t('history.nothingNew')}</Note> : <CommitList commits={answer.commits} onOpen={onOpen} />}
          {answer.files.length > 0 && <DiffFiles files={answer.files} truncated={answer.truncated} />}
        </>
      )}
    </Answer>
  )
}

function CommitView({ project, sha, onBack }: { project: string; sha: string; onBack: () => void }) {
  const read = useGitHubRead<CommitAnswer>(project, { what: 'commit', sha })
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-auto">
        {!read.data && <Heading onBack={onBack} />}
        <Answer read={read}>
          {({ commit, files, truncated }) => (
            <>
              <Heading onBack={onBack}>
                <h3 className="m-0 break-words text-[14px] font-bold text-[var(--text-primary)]">{subject(commit.message)}</h3>
                {commit.message.includes('\n') && <pre className="mb-0 mt-2 whitespace-pre-wrap font-sans text-[12.5px] text-[var(--text-secondary)]">{commit.message.slice(commit.message.indexOf('\n')).trim()}</pre>}
                <div className="mt-2 flex flex-wrap items-center gap-2">
                  <Author user={commit.user} name={commit.name} date={commit.date} />
                  <button type="button" className={`${BUTTON} !h-6 font-mono`} onClick={() => void navigator.clipboard.writeText(commit.sha).catch(() => {})}>{commit.sha.slice(0, 10)}</button>
                </div>
              </Heading>
              <DiffFiles files={files} truncated={truncated} />
            </>
          )}
        </Answer>
      </div>
    </div>
  )
}
