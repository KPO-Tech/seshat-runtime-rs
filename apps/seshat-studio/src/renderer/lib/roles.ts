// The roles of a team (29.1), as the host keeps them.

export type RoleMode = 'autonomous' | 'smart' | 'read_only'

export type Role = {
  id: string
  name: string
  title: string
  identity: string
  model?: string | null
  tools?: string[] | null
  disallowed_tools: string[]
  skills: string[]
  mcp_servers: string[]
  mode: RoleMode | 'full'
  place: unknown
  max_turns?: number | null
  /** The id of the role it reports to in the team; `null` for a head. */
  reports_to?: string | null
  template?: string | null
  enabled: boolean
}

export type RoleTemplate = { id: string; title: string; summary: string; identity: string; mode: RoleMode }

/** The modes a role can be given for now: full access exists only inside an isolated place, which is not available yet. */
export const ROLE_MODES: RoleMode[] = ['autonomous', 'smart', 'read_only']

/** The places a role can be given for now: an isolated place is not available yet. */
export const ROLE_PLACES = ['confined', 'host'] as const

/** The names in a comma-separated text, trimmed, without blanks or repeats. */
export function parseList(text: string): string[] {
  return [...new Set(text.split(',').map((name) => name.trim()).filter(Boolean))]
}

/** A limit typed in a field: a whole number of at least 1, else none. */
export function parseLimit(text: string): number | null {
  const n = Number.parseInt(text, 10)
  return Number.isFinite(n) && n >= 1 ? n : null
}

/** An id the host accepts, made from a name and not among `taken`. */
export function roleId(name: string, taken: string[]): string {
  const base =
    name
      .toLowerCase()
      .normalize('NFD')
      .replace(/[̀-ͯ]/g, '')
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 40) || 'role'
  if (!taken.includes(base)) return base
  for (let n = 2; ; n += 1) if (!taken.includes(`${base}-${n}`)) return `${base}-${n}`
}

/** A name not among `taken` (compared without case): `base`, else `base 2`, `base 3`... */
export function freeName(base: string, taken: string[]): string {
  const used = new Set(taken.map((name) => name.toLowerCase()))
  if (!used.has(base.toLowerCase())) return base
  for (let n = 2; ; n += 1) if (!used.has(`${base} ${n}`.toLowerCase())) return `${base} ${n}`
}
