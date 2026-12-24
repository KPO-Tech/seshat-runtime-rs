import { describe, expect, it } from 'vitest'
import type { ListedBoard } from '@renderer/analytics/dashboardApi'
import { shownBoards, type Filters } from './boards'

const board = (id: string, title: string, updated: number, extra: Partial<ListedBoard> = {}): ListedBoard => ({
  project_id: 'p1',
  board: id,
  folder: '/x',
  title,
  favorite: false,
  updated,
  tiles: [],
  ...extra
})

const boards = [board('b1', 'Sécurité', 1), board('b2', 'activité', 3, { favorite: true }), board('b3', 'Coûts', 2, { project_id: 'p2' })]
const all: Filters = { search: '', project: '', favorites: false, order: 'recent' }
const shown = (filters: Partial<Filters>) =>
  shownBoards(boards, { ...all, ...filters }, (b) => b.title, (b) => (b.project_id === 'p2' ? 'Budget' : 'Soins')).map((b) => b.board)

describe('the list of dashboards', () => {
  it('orders by date or by name', () => {
    expect(shown({})).toEqual(['b2', 'b3', 'b1'])
    expect(shown({ order: 'oldest' })).toEqual(['b1', 'b3', 'b2'])
    expect(shown({ order: 'name' })).toEqual(['b2', 'b3', 'b1'])
  })

  it('searches the title and the project without minding accents or case', () => {
    expect(shown({ search: 'SECU' })).toEqual(['b1'])
    expect(shown({ search: 'budget' })).toEqual(['b3'])
  })

  it('keeps a project or the favourites', () => {
    expect(shown({ project: 'p2' })).toEqual(['b3'])
    expect(shown({ favorites: true })).toEqual(['b2'])
  })
})
