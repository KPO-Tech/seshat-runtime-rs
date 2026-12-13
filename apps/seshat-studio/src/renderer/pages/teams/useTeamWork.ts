import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import { memberStates, teamConversation, teamSource, type MailMessage, type Meeting, type MemberState, type TeamAsk, type Wakeup } from '@renderer/lib/teamWork'
import type { Team } from '@renderer/lib/teams'

// A turn of a role runs in the host with no stream to the page: the journal and the members are read again while it is open.
const EVERY_MS = 2500

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

/** What a team is doing: its journal and its members' state, and the way to write to it. */
export function useTeamWork(team: Team | undefined, projectPath: string | undefined) {
  const [messages, setMessages] = useState<MailMessage[] | null>(null)
  const [asks, setAsks] = useState<TeamAsk[]>([])
  const [meetings, setMeetings] = useState<Meeting[]>([])
  const [states, setStates] = useState<Map<string, MemberState>>(new Map())
  const [unread, setUnread] = useState<string | null>(null)
  const asked = useRef(0)
  const teamId = team?.id
  const teamPath = `/teams/${encodeURIComponent(teamId ?? '')}`
  const base = `${teamPath}/mailbox`

  const load = useCallback(async () => {
    if (!teamId) return
    const number = ++asked.current
    try {
      const [log, queue, held, called] = await Promise.all([
        api.get<{ messages: MailMessage[] }>(base),
        api.get<{ wakeups: Wakeup[] }>('/wakeups'),
        api.get<{ asks: TeamAsk[] }>(`${teamPath}/asks`),
        api.get<{ meetings: Meeting[] }>(`${teamPath}/meetings`),
      ])
      if (number !== asked.current) return
      setMessages(log.messages)
      setAsks((was) => (JSON.stringify(was) === JSON.stringify(held.asks) ? was : held.asks))
      setMeetings((was) => (JSON.stringify(was) === JSON.stringify(called.meetings) ? was : called.meetings))
      // The same map while nothing changed: the tree is not drawn again at each reading.
      const next = memberStates(queue.wakeups, teamId)
      setStates((held) => (JSON.stringify([...held]) === JSON.stringify([...next]) ? held : next))
      setUnread(null)
    } catch (err) {
      if (number === asked.current) setUnread(message(err))
    }
  }, [base, teamPath, teamId])

  useEffect(() => {
    setMessages(null)
    setAsks([])
    setMeetings([])
    setStates(new Map())
    void load()
    const timer = window.setInterval(() => {
      if (!document.hidden) void load()
    }, EVERY_MS)
    return () => window.clearInterval(timer)
  }, [load])

  /** The conversation the team's work hangs from, made the first time; `null` while the team has no project. */
  const origin = useCallback(async () => {
    const project = team?.project
    if (!team || !project || !projectPath) return null
    const { sessions } = await api.get<{ sessions: Parameters<typeof teamConversation>[0] }>('/sessions')
    let found = teamConversation(sessions, team.id, project)
    if (!found) {
      found = (await api.post<{ session_id: string }>('/sessions', { source: teamSource(team.id) })).session_id
      await api.patch(`/sessions/${encodeURIComponent(found)}`, { title: team.name, project_path: projectPath })
    }
    return found
  }, [projectPath, team])

  /** Writes to the member `to`, or to the whole team. Throws the host's refusal, for the composer to say it. */
  const send = useCallback(
    async (to: string | null, body: string) => {
      const from = await origin()
      if (!from) return
      await api.post(base, { origin: from, to: to ? [to] : null, body })
      await load()
    },
    [base, load, origin],
  )

  /** The person approves or refuses what a woken role was refused. Throws the host's refusal (answered already). */
  const answerAsk = useCallback(
    async (id: string, approve: boolean) => {
      await api.post(`${teamPath}/asks/${encodeURIComponent(id)}`, { approve })
      await load()
    },
    [load, teamPath],
  )

  return { messages, asks, meetings, states, unread, origin, send, answerAsk }
}
