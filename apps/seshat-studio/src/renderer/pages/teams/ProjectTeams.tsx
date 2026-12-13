import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { Team as TeamIcon } from '@renderer/pages/projects/icons'
import { useTeams } from './useTeams'

/** The teams that work in a project (29.1), each a link to its page: the team itself lives beside Workflows, not in the project. */
export function ProjectTeams({ projectId }: { projectId: string }) {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.teams.${name}`
  const navigate = useNavigate()
  const { teams, unread } = useTeams(projectId)
  if (!teams) {
    return <p className="m-0 text-[13px] text-[var(--text-muted)]">{unread ? `${t(key('unread'))} ${unread}` : t(key('loading'))}</p>
  }
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-3 overflow-y-auto">
      <div className="flex shrink-0 items-center gap-2">
        <h2 className="m-0 flex-1 text-[14px] font-semibold text-[var(--text-primary)]">{t(key('ofProject'))}</h2>
        <button
          type="button"
          onClick={() => navigate('/teams')}
          className="flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border-soft)] bg-transparent px-3 text-[13px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]"
        >
          <TeamIcon size={13} />
          {t(key('openTeams'))}
        </button>
      </div>
      {teams.length === 0 ? (
        <p className="m-0 text-[13px] text-[var(--text-muted)]">{t(key('noneInProject'))}</p>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-3">
          {teams.map((team) => (
            <button
              key={team.id}
              type="button"
              onClick={() => navigate(`/teams/${encodeURIComponent(team.id)}`)}
              className="flex min-w-0 cursor-pointer flex-col gap-1 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-root)] px-3 py-2.5 text-left hover:border-[var(--border-strong)]"
            >
              <span className="truncate text-[14px] font-semibold text-[var(--text-primary)]">{team.name}</span>
              {team.description && <span className="line-clamp-2 text-[12px] text-[var(--text-muted)]">{team.description}</span>}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
