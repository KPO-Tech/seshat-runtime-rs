import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import type { Message, Session } from '@renderer/api/types'
import { normalizeSessionMessages } from '@renderer/lib/chat'
import { roleSession, teamConversation, type RoleSessionCard } from '@renderer/lib/teamWork'

const EVERY_MS = 2500

type Read = { sessionId: string | null; messages: Message[] }

/**
 * What a member said and did for the team: its session under the team's conversation, read when opened, again while it
 * works, and once more when it stops.
 */
export function useRoleConversation(teamId: string, projectId: string | null | undefined, roleId: string, working: boolean) {
  const [read, setRead] = useState<Read | null>(null)
  const [unread, setUnread] = useState<string | null>(null)
  const asked = useRef(0)

  const load = useCallback(async () => {
    const number = ++asked.current
    try {
      const { sessions } = await api.get<{ sessions: Parameters<typeof teamConversation>[0] }>('/sessions')
      const conversation = projectId ? teamConversation(sessions, teamId, projectId) : null
      const cards = conversation ? (await api.get<{ roles: RoleSessionCard[] }>(`/sessions/${encodeURIComponent(conversation)}/roles`)).roles : []
      const sessionId = roleSession(cards, teamId, roleId)
      const detail = sessionId ? await api.get<Session>(`/sessions/${encodeURIComponent(sessionId)}`) : null
      if (number !== asked.current) return
      setRead({ sessionId, messages: normalizeSessionMessages(detail?.messages ?? []) })
      setUnread(null)
    } catch (err) {
      if (number === asked.current) setUnread(err instanceof Error ? err.message : String(err))
    }
  }, [teamId, projectId, roleId])

  // `working` is read here too, so that the end of a turn reads what it left.
  useEffect(() => {
    void load()
    if (!working) return
    const timer = window.setInterval(() => {
      if (!document.hidden) void load()
    }, EVERY_MS)
    return () => window.clearInterval(timer)
  }, [load, working])

  return { read, unread }
}
