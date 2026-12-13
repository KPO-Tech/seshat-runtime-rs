import type { Team } from '@renderer/lib/teams'
import { roleId } from '@renderer/lib/roles'

/** The id a new team gets from its name: one the host accepts, and not among the existing teams'. */
export function teamIdFor(name: string, teams: Team[]): string {
  return roleId(
    name,
    teams.map((team) => team.id),
  )
}
