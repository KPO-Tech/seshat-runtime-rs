import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import type { Team } from '@renderer/lib/teams'

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

/** The teams, read from the host; `project` keeps those of one project. A change is sent, then the teams are read again. */
export function useTeams(project?: string) {
  const [teams, setTeams] = useState<Team[] | null>(null)
  const [unread, setUnread] = useState<string | null>(null)
  const asked = useRef(0)

  const load = useCallback(async () => {
    const number = ++asked.current
    try {
      const answer = await api.get<{ teams: Team[] }>(project ? `/teams?project=${encodeURIComponent(project)}` : '/teams')
      if (number !== asked.current) return
      setTeams(answer.teams)
      setUnread(null)
    } catch (err) {
      if (number === asked.current) setUnread(message(err))
    }
  }, [project])

  useEffect(() => {
    setTeams(null)
    void load()
  }, [load])

  /** Saves a team whole. Throws the host's refusal, for the form to say it. */
  const save = useCallback(
    async (team: Team) => {
      try {
        return await api.put<Team>(`/teams/${encodeURIComponent(team.id)}`, team)
      } finally {
        await load()
      }
    },
    [load],
  )

  /** Removes a team with its roles. Throws the host's refusal. */
  const remove = useCallback(
    async (id: string) => {
      try {
        await api.delete(`/teams/${encodeURIComponent(id)}`)
      } finally {
        await load()
      }
    },
    [load],
  )

  return { teams, unread, save, remove, reload: load }
}
