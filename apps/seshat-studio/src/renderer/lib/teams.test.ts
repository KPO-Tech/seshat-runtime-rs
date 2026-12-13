import { describe, expect, it } from 'vitest'
import { arrangeTeams, countTeams, type Team } from './teams'

const team = (id: string, name: string, project: string | null, members: string[] = [], description = ''): Team => ({
  id,
  name,
  description,
  project,
  members: members.map((member) => ({ id: member, name: member, title: '' })),
})
const all = [team('b', 'Beta', 'p1', ['Ada', 'Dan']), team('a', 'Alpha', null, ['Cleo'], 'Ships releases'), team('c', 'Gamma', 'p2')]

describe('teams view', () => {
  it('counts the teams with a project and without', () => {
    expect(countTeams(all)).toEqual({ all: 3, linked: 2, free: 1 })
  })

  it('filters by project, searches name, description and members, and sorts', () => {
    const view = { query: '', filter: 'all' as const, sort: 'name' as const }
    expect(arrangeTeams(all, view).map((t) => t.id)).toEqual(['a', 'b', 'c'])
    expect(arrangeTeams(all, { ...view, filter: 'free' }).map((t) => t.id)).toEqual(['a'])
    expect(arrangeTeams(all, { ...view, filter: 'linked' }).map((t) => t.id)).toEqual(['b', 'c'])
    expect(arrangeTeams(all, { ...view, query: 'releases' }).map((t) => t.id)).toEqual(['a'])
    expect(arrangeTeams(all, { ...view, query: 'dan' }).map((t) => t.id)).toEqual(['b'])
    expect(arrangeTeams(all, { ...view, sort: 'members' }).map((t) => t.id)).toEqual(['b', 'a', 'c'])
  })
})
