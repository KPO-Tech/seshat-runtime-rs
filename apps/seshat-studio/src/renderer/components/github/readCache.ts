// The last answers of the panel, so that going back to a view shows it at once. In memory only, and emptied when the
// connected account changes.
const MOST = 80
const kept = new Map<string, unknown>()
let owner: string | null = null

export function remember(key: string, data: unknown): void {
  kept.delete(key)
  kept.set(key, data)
  const oldest = kept.keys().next().value
  if (kept.size > MOST && oldest !== undefined) kept.delete(oldest)
}

export function remembered<T>(key: string): T | null {
  return (kept.get(key) as T | undefined) ?? null
}

/** Forgets everything when the account is not the one the answers were read with. */
export function answersOf(account: string | null): void {
  if (account === owner) return
  owner = account
  kept.clear()
}
