import { useCallback, useEffect, useState } from 'react'
import { api } from '@renderer/api/client'
import { UNTITLED_SESSION_TITLE } from '@renderer/lib/sessionTitle'
import { useSessionStore } from '@renderer/stores/session'

// The conversation of a workflow's agent: a session of the host like any other, kept with the workflow it talks about (its `source`),
// so the panel finds it again after a restart and the chat's own list does not show it.

/** The `source` a workflow's conversations carry. */
export const workflowSource = (workflowId: string) => `workflow:${workflowId}`

type Summary = { session_id: string; created_at?: number; updated_at?: number; source?: string }

/** The newest session of a workflow among those the host lists, if it has one. */
export function latestOf(sessions: Summary[], workflowId: string): string | null {
  const own = sessions.filter((session) => session.source === workflowSource(workflowId))
  own.sort((a, b) => (b.updated_at ?? b.created_at ?? 0) - (a.updated_at ?? a.created_at ?? 0))
  return own[0]?.session_id ?? null
}

/** The session of the workflow's agent, found or made when `enabled` (the panel is open), and a way to start a new one. */
export function useWorkflowAgent(workflowId: string | undefined, enabled: boolean) {
  const [sessionId, setSessionId] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const addSession = useSessionStore((state) => state.addSession)

  const create = useCallback(async () => {
    if (!workflowId) return null
    const response = await api.post<{ session_id: string }>('/sessions', { source: workflowSource(workflowId) })
    const now = new Date().toISOString()
    addSession({ id: response.session_id, title: UNTITLED_SESSION_TITLE, messages: [], createdAt: now, updatedAt: now, source: workflowSource(workflowId) })
    return response.session_id
  }, [workflowId, addSession])

  useEffect(() => {
    if (!enabled || !workflowId || sessionId) return
    let cancelled = false
    void (async () => {
      try {
        const { sessions } = await api.get<{ sessions: Summary[] }>('/sessions')
        const found = latestOf(sessions ?? [], workflowId)
        const id = found ?? (await create())
        if (!cancelled && id) setSessionId(id)
      } catch {
        if (!cancelled) setFailed(true)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [enabled, workflowId, sessionId, create])

  const restart = useCallback(async () => {
    setFailed(false)
    try {
      const id = await create()
      if (id) setSessionId(id)
    } catch {
      setFailed(true)
    }
  }, [create])

  return { sessionId, failed, restart }
}
