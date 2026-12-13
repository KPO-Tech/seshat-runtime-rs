import { useCallback, useEffect, useRef, useState } from 'react'
import { fetchGitHubInstallations, type GitHubInstallations } from './githubApi'
import { reachOf } from './githubView'

// While the person is on GitHub: how often their installations are read again, and for how long at most. An unchanged answer costs
// GitHub's rate limit nothing (the host asks with what it kept).
export const WATCH_EVERY_MS = 5000
export const WATCH_FOR_MS = 10 * 60 * 1000

export type GitHubInstallationsState = {
  data: GitHubInstallations | null
  /** Why the last read failed. */
  error: string | null
  /** Whether the page is waiting for a change made on GitHub. */
  watching: boolean
  /** Whether what GitHub gives changed since the person went there. */
  changed: boolean
  reload: () => Promise<void>
  /** Call when the person is sent to GitHub to install or to choose repositories. */
  watch: () => void
}

/**
 * The installations of the app for the connected account: read when shown and when the window comes back, and every few seconds for a
 * while after the person was sent to GitHub, since nothing calls the app back. `onFailure` is told when a read fails (the connection
 * may have ended).
 */
export function useGitHubInstallations(onFailure: () => void): GitHubInstallationsState {
  const [data, setData] = useState<GitHubInstallations | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [until, setUntil] = useState<number | null>(null)
  const [changed, setChanged] = useState(false)
  // A reading can take longer than the wait between two: one at a time.
  const reading = useRef(false)
  const reach = useRef<string | null>(null)
  const failed = useRef(onFailure)
  failed.current = onFailure

  const reload = useCallback(async () => {
    if (reading.current) return
    reading.current = true
    try {
      const next = await fetchGitHubInstallations()
      const nextReach = reachOf(next)
      if (reach.current !== null && reach.current !== nextReach) setChanged(true)
      reach.current = nextReach
      setData(next)
      setError(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
      failed.current()
    } finally {
      reading.current = false
    }
  }, [])

  const watch = useCallback(() => {
    setChanged(false)
    setUntil(Date.now() + WATCH_FOR_MS)
  }, [])

  useEffect(() => {
    void reload()
    const onReturn = () => { if (document.visibilityState === 'visible') void reload() }
    window.addEventListener('focus', onReturn)
    document.addEventListener('visibilitychange', onReturn)
    return () => {
      window.removeEventListener('focus', onReturn)
      document.removeEventListener('visibilitychange', onReturn)
    }
  }, [reload])

  useEffect(() => {
    if (until === null) return
    const timer = window.setInterval(() => {
      if (Date.now() >= until) setUntil(null)
      else void reload()
    }, WATCH_EVERY_MS)
    return () => window.clearInterval(timer)
  }, [until, reload])

  return { data, error, watching: until !== null, changed, reload, watch }
}
