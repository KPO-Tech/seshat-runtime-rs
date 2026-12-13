import { useMemo, useState } from 'react'
import { useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { Application, Down, ListView, Plus, Search, SortThree } from '@icon-park/react'
import { PageTitle } from '@renderer/components/ui/PageTitle'
import { Dropdown } from '@renderer/components/ui/Dropdown'
import { readChoice, saveChoice } from '@renderer/lib/persistedChoice'
import { useProjectsStore } from '@renderer/stores/projects'
import { arrangeTeams, countTeams, TEAM_FILTERS, TEAM_SORTS, type Team, type TeamFilter, type TeamSort } from '@renderer/lib/teams'
import { Team as TeamIcon } from '@renderer/pages/projects/icons'
import { teamIdFor } from './teamForm'
import { TeamDialog } from './TeamDialog'
import { useTeams } from './useTeams'

// The same page as Workflows, Plugins and Skills: their header, their search, their pills with counts, their sort and their grid or list.
type Layout = 'grid' | 'list'
const LAYOUT_KEY = 'seshat.teams.layout'
const LAYOUTS = ['grid', 'list'] as const
const STATE = 'flex items-center justify-center py-16 text-[13px] font-semibold text-[var(--text-muted)]'

function Count({ value, active }: { value: number; active?: boolean }) {
  return <span className={`rounded-full bg-[var(--surface-muted)] px-1.5 py-0.5 text-[11px] leading-none ${active ? 'text-[var(--text-primary)]' : 'text-[var(--text-muted)]'}`}>{value}</span>
}

/** The members of a team in a row of chips, as a workflow shows its steps: one chip each, with the name. */
function Members({ team, dense }: { team: Team; dense?: boolean }) {
  const { t } = useTranslation('shell')
  const members = team.members ?? []
  if (members.length === 0) return <span className="text-[12px] text-[var(--text-muted)]">{t('pages.teams.noMembers')}</span>
  const shown = members.slice(0, dense ? 4 : 6)
  return (
    <ul className="m-0 flex min-h-[26px] list-none flex-wrap items-center gap-1 p-0">
      {shown.map((member) => (
        <li key={member.id} title={member.title ? `${member.name}, ${member.title}` : member.name} className="max-w-[120px] truncate rounded-lg bg-[var(--surface-muted)] px-2 py-1 text-[11.5px] text-[var(--text-secondary)]">
          {member.name}
        </li>
      ))}
      {members.length > shown.length && <li className="text-[11.5px] text-[var(--text-muted)]">+{members.length - shown.length}</li>}
    </ul>
  )
}

function Badge({ team, projectName }: { team: Team; projectName: string | null }) {
  const { t } = useTranslation('shell')
  return (
    <span className={`max-w-[150px] shrink-0 truncate rounded-md px-2 py-0.5 text-[11px] font-medium ${team.project ? 'bg-[var(--accent-subtle)] text-[var(--accent-text)]' : 'bg-[var(--surface-muted)] text-[var(--text-secondary)]'}`}>
      {team.project ? (projectName ?? team.project) : t('pages.teams.noProject')}
    </span>
  )
}

function OpenButton({ team, className }: { team: Team; className: string }) {
  const { t } = useTranslation('shell')
  const navigate = useNavigate()
  return (
    <button type="button" onClick={() => navigate(`/teams/${encodeURIComponent(team.id)}`)} className={`flex cursor-pointer items-center justify-center gap-2 rounded-xl border border-[var(--border-soft)] bg-transparent text-[13px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)] ${className}`}>
      <TeamIcon theme="outline" size={13} />
      {t('pages.teams.open')}
    </button>
  )
}

function TeamCard({ team, projectName }: { team: Team; projectName: string | null }) {
  return (
    <article className="flex min-w-0 flex-col rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-[52px] shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]">
          <TeamIcon theme="filled" size={26} fill="currentColor" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            <h3 className="m-0 max-w-full truncate text-[14px] font-semibold text-[var(--text-primary)]">{team.name}</h3>
            <Badge team={team} projectName={projectName} />
          </div>
          <p className="m-0 mt-1 line-clamp-2 min-h-[38px] text-[12.5px] leading-[19px] text-[var(--text-secondary)]" title={team.description}>
            {team.description}
          </p>
        </div>
      </div>
      <div className="mt-3">
        <Members team={team} dense />
      </div>
      <div className="mt-3 flex">
        <OpenButton team={team} className="h-9 flex-1" />
      </div>
    </article>
  )
}

function TeamRow({ team, projectName }: { team: Team; projectName: string | null }) {
  return (
    <div className="flex min-w-0 items-center gap-4 rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-4 py-3.5">
      <span className="flex size-11 shrink-0 items-center justify-center rounded-xl bg-[color-mix(in_srgb,var(--accent-primary)_14%,transparent)] text-[var(--accent-text)]">
        <TeamIcon theme="filled" size={22} fill="currentColor" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-[14.5px] font-semibold text-[var(--text-primary)]">{team.name}</span>
          <Badge team={team} projectName={projectName} />
        </div>
        <p className="m-0 mt-0.5 truncate text-[12.5px] text-[var(--text-secondary)]">{team.description}</p>
      </div>
      <div className="hidden shrink-0 lg:block">
        <Members team={team} dense />
      </div>
      <OpenButton team={team} className="h-9 shrink-0 px-4" />
    </div>
  )
}

/** The teams of agents (29.1), shown like the workflows: the same page, a button to make a team, and a team's page draws its members. */
export function TeamsPage() {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.teams.${name}`
  const navigate = useNavigate()
  const { teams, unread, save, reload } = useTeams()
  const projects = useProjectsStore((state) => state.projects)
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<TeamFilter>('all')
  const [sort, setSort] = useState<TeamSort>('name')
  const [creating, setCreating] = useState(false)
  const [layout, setLayoutState] = useState<Layout>(() => readChoice<Layout>(LAYOUT_KEY, LAYOUTS, 'grid'))
  const setLayout = (next: Layout) => {
    setLayoutState(next)
    saveChoice(LAYOUT_KEY, next)
  }
  const all = teams ?? []
  const counts = useMemo(() => countTeams(all), [all])
  const shown = useMemo(() => arrangeTeams(all, { query, filter, sort }), [all, query, filter, sort])
  const projectName = (team: Team) => (team.project ? (projects.find((candidate) => candidate.id === team.project)?.name ?? null) : null)

  return (
    <section className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden px-8 pt-5">
      <header className="flex shrink-0 items-center gap-3.5">
        <span className="flex size-12 shrink-0 items-center justify-center rounded-2xl bg-[color-mix(in_srgb,var(--accent-primary)_16%,transparent)] text-[var(--accent-text)]">
          <TeamIcon theme="filled" size={24} fill="currentColor" />
        </span>
        <div className="min-w-0 flex-1">
          <PageTitle>{t(key('title'))}</PageTitle>
          <p className="m-0 mt-0.5 text-[13px] text-[var(--text-muted)]">{t(key('subtitle'))}</p>
        </div>
        <button type="button" onClick={() => setCreating(true)} className="flex h-9 shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border-0 bg-[var(--accent-primary)] px-4 text-[13px] font-semibold text-app-on-primary transition-opacity hover:opacity-90">
          <Plus size={15} />
          {t(key('newTeam'))}
        </button>
      </header>

      <div className="relative mt-5 shrink-0">
        <span className="pointer-events-none absolute left-3.5 top-1/2 flex -translate-y-1/2 text-[var(--text-muted)]">
          <Search theme="outline" size={16} />
        </span>
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t(key('search'))}
          aria-label={t(key('search'))}
          className="h-10 w-full rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] pl-10 pr-3 text-[13px] text-[var(--text-primary)] outline-none focus:border-[var(--accent-primary)]"
        />
      </div>

      <div className="mt-4 flex shrink-0 flex-wrap items-center justify-between gap-2">
        <div role="tablist" className="flex flex-wrap items-center gap-2">
          {TEAM_FILTERS.map((id) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={filter === id}
              onClick={() => setFilter(id)}
              className={`flex h-9 cursor-pointer items-center gap-2 rounded-full border px-4 text-[13px] font-medium ${filter === id ? 'border-[var(--border-strong)] bg-[var(--surface-panel)] text-[var(--text-primary)]' : 'border-[var(--border-soft)] bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'}`}
            >
              {t(key(`filter.${id}`))}
              <Count value={counts[id]} active={filter === id} />
            </button>
          ))}
        </div>
        <div className="flex items-center gap-2 text-[12.5px] text-[var(--text-muted)]">
          <SortThree theme="outline" size={14} />
          {t(key('sortBy'))}
          <Dropdown
            label={t(key('sortBy'))}
            items={TEAM_SORTS.map((id) => ({ id, label: t(key(`sort.${id}`)), checked: sort === id, onSelect: () => setSort(id) }))}
            trigger={({ toggle }) => (
              <button type="button" onClick={toggle} className="flex h-8 cursor-pointer items-center gap-2 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] px-3 text-[12.5px] text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
                {t(key(`sort.${sort}`))}
                <Down theme="outline" size={12} />
              </button>
            )}
          />
          <div className="ml-1 flex rounded-lg border border-[var(--border-soft)] p-0.5" role="group" aria-label={t(key('layout'))}>
            {([['grid', Application], ['list', ListView]] as const).map(([id, Icon]) => (
              <button
                key={id}
                type="button"
                aria-label={t(key(`layouts.${id}`))}
                aria-pressed={layout === id}
                onClick={() => setLayout(id)}
                className={`flex size-7 cursor-pointer items-center justify-center rounded-md border-0 ${layout === id ? 'bg-[color-mix(in_srgb,var(--accent-primary)_18%,transparent)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)]'}`}
              >
                <Icon theme="outline" size={15} />
              </button>
            ))}
          </div>
        </div>
      </div>

      <div className="no-scrollbar mt-4 min-h-0 flex-1 overflow-y-auto pb-8">
        {!teams && !unread && <div className={STATE}>{t(key('loading'))}</div>}
        {unread && (
          <div className={`${STATE} gap-3`}>
            <span className="text-[var(--accent-danger)]">{`${t(key('unread'))} ${unread}`}</span>
            <button type="button" onClick={() => void reload()} className="h-8 cursor-pointer rounded-lg border border-[var(--border-soft)] bg-transparent px-3 text-[13px] font-medium text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
              {t(key('retry'))}
            </button>
          </div>
        )}
        {teams && shown.length === 0 && <div className={STATE}>{all.length === 0 ? t(key('empty')) : t(key('noMatch'))}</div>}
        {shown.length > 0 && (
          <div className={layout === 'grid' ? 'grid grid-cols-[repeat(auto-fill,minmax(290px,1fr))] gap-3' : 'grid grid-cols-[minmax(0,1fr)] gap-2.5'}>
            {shown.map((team) => (layout === 'grid' ? <TeamCard key={team.id} team={team} projectName={projectName(team)} /> : <TeamRow key={team.id} team={team} projectName={projectName(team)} />))}
          </div>
        )}
      </div>

      {creating && (
        <TeamDialog
          onClose={() => setCreating(false)}
          onSave={async (details) => {
            const made = await save({ id: teamIdFor(details.name, all), ...details })
            navigate(`/teams/${encodeURIComponent(made.id)}`)
          }}
        />
      )}
    </section>
  )
}
