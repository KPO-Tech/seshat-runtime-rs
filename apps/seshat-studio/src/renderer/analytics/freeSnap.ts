// The guides of the page (phase 33, 33.14, as on a slide): an edge or a middle that comes near one of the page's or of another tile
// takes its place, and a line says which.
import { AREA, GAP_PX, type Box } from './dashboardLayout'

const NEAR = 6

export interface Guides {
  x?: number
  y?: number
}

/** The places of one direction a tile's start, middle or end may take. */
function lines(size: number, others: { at: number; size: number }[]) {
  const starts = [0]
  const middles = [size / 2]
  const ends = [size]
  for (const other of others) {
    starts.push(other.at, other.at + other.size + GAP_PX)
    middles.push(other.at + other.size / 2)
    ends.push(other.at + other.size, other.at - GAP_PX)
  }
  return { starts, middles, ends }
}

function nearest(points: [number, number[]][]): { by: number; line?: number } {
  let best: { by: number; line?: number } = { by: 0 }
  let gap = NEAR + 1
  for (const [point, targets] of points)
    for (const target of targets) {
      const distance = Math.abs(target - point)
      if (distance < gap) {
        gap = distance
        best = { by: target - point, line: target }
      }
    }
  return best
}

/** `edges` names what moves: `move` for the whole tile, else the sides being pulled, among n, s, e and w. */
export function snap(box: Box, others: Box[], edges: string): { box: Box; guides: Guides } {
  const move = edges === 'move'
  const across = lines(AREA.w, others.map((o) => ({ at: o.x, size: o.w })))
  const down = lines(AREA.h, others.map((o) => ({ at: o.y, size: o.h })))
  const axis = (at: number, size: number, all: ReturnType<typeof lines>, low: boolean, high: boolean) => {
    const points: [number, number[]][] = []
    if (move || low) points.push([at, all.starts])
    if (move) points.push([at + size / 2, all.middles])
    if (move || high) points.push([at + size, all.ends])
    const { by, line } = nearest(points)
    if (move) return { at: at + by, size, line }
    return low ? { at: at + by, size: size - by, line } : { at, size: size + by, line }
  }
  const x = axis(box.x, box.w, across, edges.includes('w'), edges.includes('e'))
  const y = axis(box.y, box.h, down, edges.includes('n'), edges.includes('s'))
  return { box: { x: x.at, y: y.at, w: x.size, h: y.size }, guides: { x: x.line, y: y.line } }
}

/** A box after the pointer moved by `dx`, `dy`: the whole of it, or the sides pulled. */
export function pull(box: Box, edges: string, dx: number, dy: number): Box {
  if (edges === 'move') return { ...box, x: box.x + dx, y: box.y + dy }
  let { x, y, w, h } = box
  if (edges.includes('e')) w += dx
  if (edges.includes('s')) h += dy
  if (edges.includes('w')) {
    x += dx
    w -= dx
  }
  if (edges.includes('n')) {
    y += dy
    h -= dy
  }
  return { x, y, w, h }
}
