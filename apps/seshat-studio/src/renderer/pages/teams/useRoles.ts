import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import type { Role, RoleTemplate } from '@renderer/lib/roles'

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

/** The roles of a team and the templates, read from the host; a change is sent, then the roles are read again. */
export function useRoles(teamId: string, onProblem: (problem: string) => void) {
  const [roles, setRoles] = useState<Role[] | null>(null)
  const [templates, setTemplates] = useState<RoleTemplate[]>([])
  const [unread, setUnread] = useState<string | null>(null)
  const asked = useRef(0)
  const base = `/teams/${encodeURIComponent(teamId)}/roles`

  const load = useCallback(async () => {
    const number = ++asked.current
    try {
      const answer = await api.get<{ roles: Role[] }>(base)
      if (number !== asked.current) return
      setRoles(answer.roles)
      setUnread(null)
    } catch (err) {
      if (number === asked.current) setUnread(message(err))
    }
  }, [base])

  useEffect(() => {
    setRoles(null)
    void load()
    api
      .get<{ templates: RoleTemplate[] }>('/role-templates')
      .then((answer) => setTemplates(answer.templates))
      .catch(() => {})
  }, [load])

  /** Makes a role from a template; the new role, or nothing when the host refused (the problem is told). */
  const fromTemplate = useCallback(
    async (template: string, id: string, name: string) => {
      try {
        return await api.post<Role>(`${base}/from-template`, { template, id, name })
      } catch (err) {
        onProblem(message(err))
        return undefined
      } finally {
        await load()
      }
    },
    [base, load, onProblem],
  )

  /** Saves a role whole. Throws the host's refusal, for the form to say it. */
  const save = useCallback(
    async (role: Role) => {
      try {
        return await api.put<Role>(`${base}/${encodeURIComponent(role.id)}`, role)
      } finally {
        await load()
      }
    },
    [base, load],
  )

  const remove = useCallback(
    async (id: string) => {
      try {
        await api.delete(`${base}/${encodeURIComponent(id)}`)
      } catch (err) {
        onProblem(message(err))
      } finally {
        await load()
      }
    },
    [base, load, onProblem],
  )

  return { roles, templates, unread, fromTemplate, save, remove }
}
