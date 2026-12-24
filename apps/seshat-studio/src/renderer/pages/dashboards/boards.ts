// What the dashboards page does with the list it was given (phase 33, 33.10a): search, filters and order. No call, no screen.
import type { ListedBoard } from '@renderer/analytics/dashboardApi'

export type Order = 'recent' | 'oldest' | 'name'
export interface Filters {
  search: string
  /** A project id, `""` for every project. */
  project: string
  favorites: boolean
  order: Order
}

/** One dashboard among those of every project. */
export const boardKey = (board: { project_id: string; board: string }): string => `${board.project_id}/${board.board}`

const plain = (text: string): string => text.normalize('NFD').replace(/\p{Diacritic}/gu, '').toLowerCase()

/** The boards to show, in order. `titleOf` and `projectOf` are what the page writes, so the search finds what is read. */
export function shownBoards(boards: ListedBoard[], filters: Filters, titleOf: (board: ListedBoard) => string, projectOf: (board: ListedBoard) => string): ListedBoard[] {
  const wanted = plain(filters.search.trim())
  return boards
    .filter((board) => !filters.favorites || board.favorite)
    .filter((board) => !filters.project || board.project_id === filters.project)
    .filter((board) => !wanted || plain(`${titleOf(board)} ${projectOf(board)}`).includes(wanted))
    .sort((a, b) => {
      if (filters.order === 'name') return titleOf(a).localeCompare(titleOf(b))
      return filters.order === 'oldest' ? a.updated - b.updated : b.updated - a.updated
    })
}
