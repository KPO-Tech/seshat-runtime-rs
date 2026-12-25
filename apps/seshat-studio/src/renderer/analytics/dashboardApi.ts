// What the person's hand does with the dashboard, through the host and the engine (33.3c): never the agent.
import { api } from '@renderer/api/client'
import type { Paper, Board, ResultKind, Tile, TileKind } from './dashboardLayout'

/** Whether the dashboard is already on the whole page: then nothing opens it a second time in the right panel. */
export const onDashboardPage = (): boolean => window.location.hash.startsWith('#/dashboards/')

export const DASHBOARD_CHANGED = 'seshat:dashboard-changed'

/** Told when a dashboard was changed from elsewhere (the agent's tool, a pin), so an open panel reads it again; `board` names the one. */
export const dashboardChanged = (board?: string): void => void window.dispatchEvent(new CustomEvent(DASHBOARD_CHANGED, { detail: board }))

const call = <T = Board>(project: string, action: string, body: Record<string, unknown> = {}) => api.post<T>(`/analytics/dashboard/${project}`, { action, ...body })

/** One dashboard as the page lists it: its layout, never a value. */
export type ListedBoard = {
  project_id: string
  board: string
  folder: string
  title: string
  favorite: boolean
  updated: number
  tiles: Pick<Tile, 'id' | 'kind' | 'page' | 'x' | 'y' | 'w' | 'h'>[]
}
/** An analytics project: a dashboard can be made in one that has none. */
export type BoardProject = { project_id: string; folder: string }
export const listBoards = () => call<{ boards: ListedBoard[]; projects: BoardProject[] }>('-', 'list')

/** `board` absent: the one changed last. */
export const readBoard = (project: string, board?: string) => call(project, 'read', { board })
/** A dashboard of the project in `folder`, when the panel is opened from a conversation and holds no project id yet. */
export const locateBoard = (folder: string, board?: string) => call('-', 'locate', { folder, board })
/** Puts a result on a dashboard, once: a result already there is left as it is (the click then only opens the dashboard). */
export async function pinResult(project: string, result: string, kind: TileKind, title: string, board?: string): Promise<Board> {
  // A new dashboard holds nothing yet, so there is nothing to read first.
  if (board !== 'new') {
    const current = await readBoard(project, board)
    if (current.tiles.some((tile) => tile.result === result)) return current
  }
  return call(project, 'change', { board, tiles: [{ result, kind, title }] })
}
/** What edit mode saves, in one write: `base` is the date of the dashboard the draft was taken from; `force` writes over a later one. */
export const saveBoard = (project: string, board: string, title: string, tiles: Tile[], pages: string[], paper: Paper, base?: number, force?: boolean) =>
  call(project, 'save', { board, title, pages, paper, base, force, tiles: tiles.map(({ data: _data, ...tile }) => tile) })

/** A result already computed in the project, as edit mode offers it: never a value. */
export type OfferedResult = { result: string; title: string; kind: ResultKind; rows: number; columns: string[]; created: string }
export const listResults = (project: string) => call<{ results: OfferedResult[] }>(project, 'results')
export const recomputeBoard = (project: string, board: string) => call(project, 'recompute', { board })

export const createBoard = (project: string, title: string) => call(project, 'create', { title })
export const renameBoard = (project: string, board: string, title: string) => call(project, 'rename', { board, title })
export const duplicateBoard = (project: string, board: string, title: string) => call(project, 'duplicate', { board, title })
export const deleteBoard = (project: string, board: string) => call<{ deleted: boolean }>(project, 'delete', { board })
export const favoriteBoard = (project: string, board: string, favorite: boolean) => call(project, 'favorite', { board, favorite })
