import type { Role } from '@renderer/lib/roles'

/** The width and height of a member's node, the space between two on a row, and between one row and the next. */
export const NODE_W = 220
export const NODE_H = 104
export const GAP_X = 36
export const GAP_Y = 84

export type Placed = { id: string; x: number; y: number; depth: number }

/**
 * Puts the members on a tree: those who report to no one on the first row, each one's reports on the row below, centred
 * under it. A member whose chief is not in the list (it should not happen: the host clears the link) counts as a head.
 */
export function layoutTeam(roles: Pick<Role, 'id' | 'reports_to'>[]): { placed: Placed[]; width: number; height: number } {
  const ids = new Set(roles.map((role) => role.id))
  const children = new Map<string, string[]>()
  const heads: string[] = []
  for (const role of roles) {
    const chief = role.reports_to && ids.has(role.reports_to) && role.reports_to !== role.id ? role.reports_to : null
    if (chief) children.set(chief, [...(children.get(chief) ?? []), role.id])
    else heads.push(role.id)
  }
  const unit = NODE_W + GAP_X
  const width = new Map<string, number>()
  const seen = new Set<string>()
  const measure = (id: string): number => {
    if (seen.has(id)) return unit
    seen.add(id)
    const below = (children.get(id) ?? []).map(measure)
    const total = below.reduce((sum, w) => sum + w, 0)
    width.set(id, Math.max(unit, total))
    return width.get(id) as number
  }
  heads.forEach(measure)
  const placed: Placed[] = []
  const done = new Set<string>()
  const put = (id: string, left: number, depth: number) => {
    if (done.has(id)) return
    done.add(id)
    const span = width.get(id) ?? unit
    placed.push({ id, x: left + span / 2 - NODE_W / 2, y: depth * (NODE_H + GAP_Y), depth })
    let at = left
    for (const child of children.get(id) ?? []) {
      put(child, at, depth + 1)
      at += width.get(child) ?? unit
    }
  }
  let left = 0
  for (const head of heads) {
    put(head, left, 0)
    left += width.get(head) ?? unit
  }
  const depth = placed.reduce((deepest, node) => Math.max(deepest, node.depth), 0)
  return { placed, width: Math.max(0, left - GAP_X), height: placed.length === 0 ? 0 : depth * (NODE_H + GAP_Y) + NODE_H }
}
