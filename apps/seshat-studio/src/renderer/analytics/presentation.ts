// Where a presentation stands: each page whole, then its tiles one after the other in reading order.
import { onPage, type Tile } from './dashboardLayout'

/** Two rows and their gap lower than this cut a key figure in half. */
export const MIN_ROW_PX = 28

/** How much a presented board is magnified, and how high its rows then are: as large as `ZOOM` while every row stays readable, else
 * smaller so that the whole board still fits the screen. `around` is what the page takes beside the rows, in its own pixels. */
export function fitBoard(screen: number, rows: number, gap: number, around: number, largest: number): { zoom: number; free: number; row: number } {
  const needed = rows * MIN_ROW_PX + (rows - 1) * gap + around
  const zoom = Math.min(largest, screen / needed)
  const free = screen / zoom - around
  return { zoom, free, row: (free - (rows - 1) * gap) / rows }
}

export const readingOrder = (tiles: Tile[]): Tile[] => [...tiles].sort((a, b) => a.y - b.y || a.x - b.x)

/** What is shown one after the other. A heading or a divider says nothing alone: they are seen on their page only. */
export function slidesOf(tiles: Tile[], pages: number): { page: number; tile?: Tile }[] {
  return Array.from({ length: Math.max(1, pages) }, (_, index) => index + 1).flatMap((page) => [
    { page },
    ...readingOrder(onPage(tiles, page))
      .filter((tile) => tile.kind !== 'heading' && tile.kind !== 'divider')
      .map((tile) => ({ page, tile }))
  ])
}

/** The place after a key: arrows, space and the page keys of a presenter's clicker walk, Home goes back to the first page. */
export function stepTo(at: number, key: string, count: number): number {
  if (key === 'ArrowRight' || key === 'ArrowDown' || key === 'PageDown' || key === ' ') return Math.min(count - 1, at + 1)
  if (key === 'ArrowLeft' || key === 'ArrowUp' || key === 'PageUp' || key === 'Backspace') return Math.max(0, at - 1)
  if (key === 'Home') return 0
  if (key === 'End') return count - 1
  return at
}
