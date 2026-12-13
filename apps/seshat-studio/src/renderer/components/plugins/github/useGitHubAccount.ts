import { useCallback, useEffect, useRef, useState } from 'react'
import { fetchGitHubStatus, type GitHubStatus } from './githubApi'

// How often the host is asked while a code is waited for: it is the person's own machine that answers.
const WAITING_MS = 2000

export type GitHubAccountState = {
  status: GitHubStatus | null
  /** Why the last read failed. */
  error: string | null
  /** Reads the account again, and answers it (null when the read failed). */
  reload: () => Promise<GitHubStatus | null>
}

/**
 * The GitHub account of the host: read when the page opens and when the window comes back (the person was on GitHub), and every two
 * seconds while a code is waited for.
 */
export function useGitHubAccount(): GitHubAccountState {
  const [status, setStatus] = useState<GitHubStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  // Of two reads going on, only the one asked last is kept: an older answer must not bring back a state that ended.
  const asked = useRef(0)

  const reload = useCallback(async () => {
    const mine = ++asked.current
    try {
      const next = await fetchGitHubStatus()
      if (mine !== asked.current) return next
      setStatus(next)
      setError(null)
      return next
    } catch (err) {
      if (mine === asked.current) setError(err instanceof Error ? err.message : String(err))
      return null
    }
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

  const waiting = status?.sign_in?.status === 'pending'
  useEffect(() => {
    if (!waiting) return
    const timer = window.setInterval(() => void reload(), WAITING_MS)
    return () => window.clearInterval(timer)
  }, [waiting, reload])

  return { status, error, reload }
}
