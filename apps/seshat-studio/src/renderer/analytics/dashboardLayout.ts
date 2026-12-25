// The page of the dashboard (phase 33, 33.10b, 33.11 and 33.14): 1280 by 720, measured in 24 columns and fine rows. A tile moved or
// resized by hand stays where it was put.

export const COLUMNS = 24
export const MAX_HEIGHT = 24
export const ROW_PX = 24
export const GAP_PX = 8
export const PAGE_WIDTH = 1280
export const PAGE_HEIGHT = 720
/** Around the grid: 22 rows then make a page exactly. */
export const PAGE_PAD = 12
/** What a tile takes beside its drawing: its title line and its bottom margin. */
export const TILE_CHROME = 34

/** The height of a page holding that many rows: never less than a page's own. */
export const pageHeight = (rows: number): number => Math.max(PAGE_HEIGHT, 2 * PAGE_PAD + rows * (ROW_PX + GAP_PX) - GAP_PX)
export const PAGE_ROWS = 22

export type ResultKind = 'figure' | 'chart' | 'table'
/** What is written around the figures: it reads no result. */
export type ElementKind = 'heading' | 'text' | 'divider'
export type TileKind = ResultKind | ElementKind
export type HeadingSize = 'small' | 'medium' | 'large'
export const isElement = (kind: TileKind): kind is ElementKind => kind === 'heading' || kind === 'text' || kind === 'divider'
/** The size a new tile takes, as the engine gives it. */
export const SIZES: Record<TileKind, { w: number; h: number }> = { figure: { w: 8, h: 4 }, chart: { w: 12, h: 8 }, table: { w: 24, h: 8 }, heading: { w: 24, h: 2 }, text: { w: 12, h: 6 }, divider: { w: 24, h: 2 } }
export interface Box {
  x: number
  y: number
  w: number
  h: number
}
export interface Tile extends Box {
  id: string
  kind: TileKind
  /** A tile of a result has `result`, and `data` once saved: its own copy. */
  result?: string
  data?: string
  title: string
  column?: string
  text?: string
  size?: HeadingSize
  background?: 'solid' | 'transparent'
  /** From 1; none is the first. */
  page?: number
  /** Which tile is in front where two meet. */
  z?: number
  /** Set in the Format pane. */
  fontSize?: number
  bold?: boolean
  italic?: boolean
  align?: 'left' | 'center' | 'right'
  border?: 'thin' | 'none'
  hideTitle?: boolean
}
export type Paper = 'white' | 'dark'
export interface Board {
  project_id: string
  /** Which of the project's dashboards this is, `""` while it has none. */
  board: string
  title: string
  favorite?: boolean
  /** When it was last changed. */
  updated?: number
  /** A save refused because the dashboard changed since the draft was taken. */
  conflict?: boolean
  /** Every dashboard of the project, this one included. */
  boards?: { board: string; title: string }[]
  /** The names of the pages, `""` for one not named. */
  pages?: string[]
  /** The page is white unless kept dark. */
  paper?: Paper
  tiles: Tile[]
  problems?: { tile: string; title: string; problem: string }[]
}

/** The kind a pinned result gets: a chart asked for stays one, one line of numbers is a figure, else a chart when one fits, else a table. */
export function pinKind(result: { rows: unknown[][]; types: string[]; chart?: unknown }, fits: boolean, isNumeric: (type: string) => boolean): TileKind {
  if (result.chart) return 'chart'
  if (result.rows.length === 1 && result.types.some(isNumeric)) return 'figure'
  return fits ? 'chart' : 'table'
}

/** A tile the palette offers: all but its id and its place. */
export type NewTile = Omit<Tile, 'id' | 'x' | 'y'>

// A tile stands where it is put, over another one too (as on a slide). Its place is kept in columns and rows, which may be parts of
// one; the page is drawn and moved in its own pixels.
const COLUMN_STEP = (PAGE_WIDTH - 2 * PAGE_PAD + GAP_PX) / COLUMNS
const ROW_STEP = ROW_PX + GAP_PX
/** What the tiles stand on: the page less its margins. */
export const AREA = { w: PAGE_WIDTH - 2 * PAGE_PAD, h: PAGE_HEIGHT - 2 * PAGE_PAD }
export const MIN_PX = { w: 40, h: 24 }

export const toPx = (box: Box): Box => ({ x: box.x * COLUMN_STEP, y: box.y * ROW_STEP, w: box.w * COLUMN_STEP - GAP_PX, h: box.h * ROW_STEP - GAP_PX })
const round = (value: number) => Math.round(value * 10000) / 10000
export const toUnits = (px: Box): Box => ({ x: round(px.x / COLUMN_STEP), y: round(px.y / ROW_STEP), w: round((px.w + GAP_PX) / COLUMN_STEP), h: round((px.h + GAP_PX) / ROW_STEP) })

const within = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value))

/** A box of pixels brought back inside the page, its size first. `height` is taller than a page's for an older, taller board. */
export function inPage(px: Box, height = AREA.h): Box {
  const w = within(px.w, MIN_PX.w, AREA.w)
  const h = within(px.h, MIN_PX.h, height)
  return { x: within(px.x, 0, AREA.w - w), y: within(px.y, 0, height - h), w, h }
}

const front = (tiles: Tile[]) => Math.max(0, ...tiles.map((tile) => tile.z ?? 0))

/** The tiles with one more, in front, at a place or under them all. */
export function addTile(tiles: Tile[], made: NewTile, id: string, x?: number, y?: number): Tile[] {
  const bottom = Math.max(0, ...tiles.map((tile) => tile.y + tile.h))
  const at = { x: within(x ?? 0, 0, COLUMNS - made.w), y: within(y ?? bottom, 0, Math.max(0, PAGE_ROWS - made.h)) }
  return [...tiles, { ...made, id, ...at, z: tiles.length ? front(tiles) + 1 : 0 }]
}

/** One tile moved (`dx`, `dy`) or resized (`dw`, `dh`) by pixels of the page, kept inside it. */
export function nudge(tiles: Tile[], id: string, { dx = 0, dy = 0, dw = 0, dh = 0 }: { dx?: number; dy?: number; dw?: number; dh?: number }): Tile[] {
  return tiles.map((tile) => {
    if (tile.id !== id) return tile
    const px = toPx(tile)
    return { ...tile, ...toUnits(inPage({ x: px.x + dx, y: px.y + dy, w: px.w + dw, h: px.h + dh }, Math.max(AREA.h, px.y + px.h))) }
  })
}

/** A tile again, a step down and to the right of itself. It has no copy of its result until it is saved. */
export function duplicateTile(tiles: Tile[], id: string, copy: string): Tile[] {
  const tile = tiles.find((other) => other.id === id)
  if (!tile) return tiles
  const { data: _data, ...made } = tile
  const px = toPx(tile)
  return [...tiles, { ...made, id: copy, ...toUnits(inPage({ ...px, x: px.x + 16, y: px.y + 16 }, Math.max(AREA.h, px.y + px.h))), z: front(tiles) + 1 }]
}

/** One tile in front of all the others, or behind them. */
export function restack(tiles: Tile[], id: string, to: 'front' | 'back'): Tile[] {
  const others = tiles.filter((tile) => tile.id !== id).sort((a, b) => (a.z ?? 0) - (b.z ?? 0))
  const chosen = tiles.find((tile) => tile.id === id)
  if (!chosen) return tiles
  const order = (to === 'front' ? [...others, chosen] : [chosen, ...others]).map((tile) => tile.id)
  return tiles.map((tile) => ({ ...tile, z: order.indexOf(tile.id) }))
}

/** How a tile stands on a board shown as wide as its room, `row` pixels for a row. */
export const placeStyle = (tile: Tile, row: number): React.CSSProperties => ({
  position: 'absolute',
  left: `calc(${tile.x / COLUMNS} * (100% + ${GAP_PX}px))`,
  width: `calc(${tile.w / COLUMNS} * (100% + ${GAP_PX}px) - ${GAP_PX}px)`,
  top: tile.y * (row + GAP_PX),
  height: tile.h * (row + GAP_PX) - GAP_PX,
  zIndex: tile.z ?? 0
})
export const boardHeight = (tiles: Tile[], row: number): number => Math.max(0, ...tiles.map((tile) => tile.y + tile.h)) * (row + GAP_PX)

export const onPage = (tiles: Tile[], page: number): Tile[] => tiles.filter((tile) => (tile.page ?? 1) === page)

/** The first free place of a page for a tile of that size, none when the page is full. */
export function freeSpot(tiles: Tile[], w: number, h: number): { x: number; y: number } | undefined {
  for (let y = 0; y + h <= PAGE_ROWS; y++)
    for (let x = 0; x + w <= COLUMNS; x++) if (!tiles.some((t) => x < t.x + t.w && t.x < x + w && y < t.y + t.h && t.y < y + h)) return { x, y }
  return undefined
}

/** The pixel size of a heading's or a text's words. */
export const textSize = (tile: Tile): number => tile.fontSize ?? (tile.kind === 'heading' ? { small: 14, medium: 18, large: 24 }[tile.size ?? 'medium'] : 14)
