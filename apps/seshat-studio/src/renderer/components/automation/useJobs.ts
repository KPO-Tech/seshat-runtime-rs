import { useCallback, useEffect, useState } from 'react'
import { arrangeJobs, fetchJobs, type JobEntry } from './jobs'

const POLL_MS = 5000

/** The scheduled jobs, read when the page opens and again every few seconds, so a run that starts or ends shows by itself. */
export function useJobs() {
  const [entries, setEntries] = useState<JobEntry[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      setEntries(arrangeJobs(await fetchJobs()))
      setError(null)
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
    const timer = window.setInterval(() => void load(), POLL_MS)
    return () => window.clearInterval(timer)
  }, [load])

  return { entries, loading, error, reload: load }
}
