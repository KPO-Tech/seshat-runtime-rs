// The teams (29.1), as the host keeps them: a name, what it is for, the project it is linked to (if any), and its members.

export type TeamMember = { id: string; name: string; title: string }

export type Team = {
  id: string
  name: string
  description: string
  /** The project the team works in; `null` for a team of no project (each member may have its own place, later). */
  project: string | null
  /** Its roles, in the order they were made; the list of teams carries them so that a card can show who is in the team. */
  members?: TeamMember[]
}

export type TeamFilter = 'all' | 'linked' | 'free'
export type TeamSort = 'name' | 'members'
export const TEAM_FILTERS: TeamFilter[] = ['all', 'linked', 'free']
export const TEAM_SORTS: TeamSort[] = ['name', 'members']

export function countTeams(teams: Team[]): Record<TeamFilter, number> {
  return { all: teams.length, linked: teams.filter((team) => team.project).length, free: teams.filter((team) => !team.project).length }
}

/** The teams a page shows: those that match the search (name, description, a member's name or title) and the filter, in order. */
export function arrangeTeams(teams: Team[], view: { query: string; filter: TeamFilter; sort: TeamSort }): Team[] {
  const words = view.query.toLowerCase().split(/\s+/).filter(Boolean)
  const shown = teams.filter((team) => {
    if (view.filter === 'linked' && !team.project) return false
    if (view.filter === 'free' && team.project) return false
    const text = [team.name, team.description, ...(team.members ?? []).flatMap((member) => [member.name, member.title])].join(' ').toLowerCase()
    return words.every((word) => text.includes(word))
  })
  const size = (team: Team) => team.members?.length ?? 0
  return [...shown].sort((a, b) => (view.sort === 'members' ? size(b) - size(a) : 0) || a.name.localeCompare(b.name))
}
