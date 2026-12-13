import { useCallback, useEffect, useState } from 'react'
import { api } from '@renderer/api/client'
import type { Workflow } from '@renderer/components/chat/workflow/runTypes'

/** The workflows the host ships, read when the page opens. Read only: they are not edited here (14.22). */
export function useWorkflows() {
  const [workflows, setWorkflows] = useState<Workflow[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    setLoading(true)
    setError(null)
    try {
      const answer = await api.get<{ workflows: Workflow[] }>('/workflows')
      setWorkflows(answer.workflows ?? [])
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  return { workflows, loading, error, reload: load }
}
