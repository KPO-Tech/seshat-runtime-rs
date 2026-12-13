import { useCallback, useEffect, useRef, useState } from 'react'
import { readGitHub, type GitHubQuestion } from './githubRead'
import { remembered, remember } from './readCache'

export type GitHubReadState<T> = {
  data: T | null
  error: string | null
  loading: boolean
  reload: () => void
}

/**
 * The host's answer to `question` about `project`. What was answered before is shown at once while it is asked again; an
 * unchanged answer costs GitHub's limit nothing. With `refreshMs` it is asked again while the window is in front, and
 * when it comes back.
 */
export function useGitHubRead<T>(project: string, question: GitHubQuestion | null, options: { refreshMs?: number } = {}): GitHubReadState<T> {
  const key = question ? `${project} ${JSON.stringify(question)}` : ''
  const [read, setRead] = useState<{ key: string; data: T | null; error: string | null }>({ key: '', data: null, error: null })
  const [loading, setLoading] = useState(false)
  // Of two reads going on, only the one asked last is kept.
  const asked = useRef(0)

  const load = useCallback(async () => {
    if (!key) return
    const mine = ++asked.current
    setLoading(true)
    try {
      const data = await readGitHub<T>(project, JSON.parse(key.slice(project.length + 1)) as GitHubQuestion)
      remember(key, data)
      if (mine === asked.current) setRead({ key, data, error: null })
    } catch (err) {
      const error = err instanceof Error ? err.message : String(err)
      // A refresh that fails keeps what was shown.
      if (mine === asked.current) setRead({ key, data: remembered<T>(key), error })
    } finally {
      if (mine === asked.current) setLoading(false)
    }
  }, [key, project])

  useEffect(() => {
    void load()
  }, [load])

  const { refreshMs } = options
  useEffect(() => {
    if (!refreshMs) return undefined
    const again = () => { if (document.visibilityState === 'visible') void load() }
    const timer = window.setInterval(again, refreshMs)
    window.addEventListener('focus', again)
    return () => {
      window.clearInterval(timer)
      window.removeEventListener('focus', again)
    }
  }, [load, refreshMs])

  const current = read.key === key
  return {
    data: current ? read.data : remembered<T>(key),
    error: current ? read.error : null,
    loading,
    reload: () => void load(),
  }
}
