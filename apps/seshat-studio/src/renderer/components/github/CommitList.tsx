// Commits in a list: their first line, who wrote them and when.
import { useTranslation } from 'react-i18next'
import type { Commit } from './githubRead'
import { subject } from './panelView'
import { Author, MUTED, Note, ROW } from './parts'
import { openInBrowser } from '@renderer/components/plugins/github/openInBrowser'

export function CommitList({ commits, truncated, onOpen }: { commits: Commit[]; truncated?: boolean; onOpen?: (sha: string) => void }) {
  const { t } = useTranslation('github')
  if (!commits.length) return <Note>{t('history.none')}</Note>
  return (
    <>
      <ul className="m-0 list-none p-0">
        {commits.map((commit) => (
          <li key={commit.sha}>
            <button type="button" className={ROW} onClick={() => (onOpen ? onOpen(commit.sha) : void openInBrowser(commit.html_url))} title={onOpen ? undefined : t('openOnGitHub')}>
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="break-words font-semibold">{subject(commit.message)}</span>
                <Author user={commit.user} name={commit.name} date={commit.date} />
              </span>
              <span className={`font-mono ${MUTED}`}>{commit.sha.slice(0, 7)}</span>
            </button>
          </li>
        ))}
      </ul>
      {truncated && <Note>{t('truncated')}</Note>}
    </>
  )
}
