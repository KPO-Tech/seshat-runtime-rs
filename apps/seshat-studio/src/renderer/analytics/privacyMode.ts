// Analytics (phase 32): what the model is told of a result. `shape` (the default): columns, counts, ranges, never a cell. `rows`: the first
// rows too, for data that is synthetic or not sensitive. The mode is an argument of the engine's MCP server (`--privacy`), so changing it
// is changing that server's settings and reloading the servers.
export type PrivacyMode = 'shape' | 'rows'

export const ANALYTICS_SERVER_ID = 'analytics'

/** The mode a server's arguments name; `shape` when they name none or an unknown one (the safe reading). */
export function privacyOf(args: readonly string[] | undefined): PrivacyMode {
  const list = args ?? []
  const at = list.indexOf('--privacy')
  return at >= 0 && list[at + 1] === 'rows' ? 'rows' : 'shape'
}

/** The same arguments with the mode set, in place when the flag is there, else added at the end. */
export function withPrivacy(args: readonly string[] | undefined, mode: PrivacyMode): string[] {
  const list = [...(args ?? [])]
  const at = list.indexOf('--privacy')
  if (at >= 0) list[at + 1] = mode
  else list.push('--privacy', mode)
  return list
}
