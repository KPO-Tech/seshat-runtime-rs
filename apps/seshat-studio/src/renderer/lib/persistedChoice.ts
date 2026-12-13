// A choice the person made on a page (grid or list, a sort) and finds again the next time, after the app was closed: kept in the
// window's local storage. A storage that is missing or refuses (a private window, a full disk) is no failure: the page uses its default
// and the choice lasts for this visit only.

/** The kept choice when it is one of `allowed`, else `fallback`. */
export function readChoice<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const value = localStorage.getItem(key)
    return allowed.includes(value as T) ? (value as T) : fallback
  } catch {
    return fallback
  }
}

/** Keeps a choice. */
export function saveChoice(key: string, value: string): void {
  try {
    localStorage.setItem(key, value)
  } catch {
    // the choice is kept for this visit only
  }
}
