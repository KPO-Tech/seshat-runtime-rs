import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import type { Playbook, PlaybookRun, RunAnswer } from '@renderer/lib/playbooks'

// A run's steps are turns of roles in the host: its record is read again while the page is open, as the journal is.
const EVERY_MS = 2500

/** A team's playbooks and their runs (29.6a), and what the person does with them. Each action throws the host's refusal. */
export function usePlaybooks(teamId: string | undefined, origin: () => Promise<string | null>) {
  const [playbooks, setPlaybooks] = useState<Playbook[] | null>(null)
  const [runs, setRuns] = useState<PlaybookRun[]>([])
  const [unread, setUnread] = useState<string | null>(null)
  const asked = useRef(0)
  const base = `/teams/${encodeURIComponent(teamId ?? '')}`

  const load = useCallback(async () => {
    if (!teamId) return
    const number = ++asked.current
    try {
      const [books, all] = await Promise.all([
        api.get<{ playbooks: Playbook[] }>(`${base}/playbooks`),
        api.get<{ runs: PlaybookRun[] }>(`${base}/playbook-runs`),
      ])
      if (number !== asked.current) return
      // The same lists while nothing changed: the panel is not drawn again at each reading.
      setPlaybooks((was) => (JSON.stringify(was) === JSON.stringify(books.playbooks) ? was : books.playbooks))
      setRuns((was) => (JSON.stringify(was) === JSON.stringify(all.runs) ? was : all.runs))
      setUnread(null)
    } catch (err) {
      if (number === asked.current) setUnread(err instanceof Error ? err.message : String(err))
    }
  }, [base, teamId])

  useEffect(() => {
    setPlaybooks(null)
    setRuns([])
    void load()
    const timer = window.setInterval(() => {
      if (!document.hidden) void load()
    }, EVERY_MS)
    return () => window.clearInterval(timer)
  }, [load])

  const save = useCallback(
    async (playbook: Playbook) => {
      await api.put(`${base}/playbooks`, playbook)
      await load()
    },
    [base, load],
  )

  const remove = useCallback(
    async (id: string) => {
      await api.delete(`${base}/playbooks/${encodeURIComponent(id)}`)
      await load()
    },
    [base, load],
  )

  /** Starts the playbook `id` on `request`; the run's id. */
  const start = useCallback(
    async (id: string, request: string) => {
      const from = await origin()
      if (!from) throw new Error('no project')
      const run = await api.post<PlaybookRun>(`${base}/playbooks/${encodeURIComponent(id)}/runs`, { origin: from, request })
      await load()
      return run.id
    },
    [base, load, origin],
  )

  const answer = useCallback(
    async (run: string, given: RunAnswer) => {
      await api.post(`/playbook-runs/${encodeURIComponent(run)}/answer`, given)
      await load()
    },
    [load],
  )

  const stop = useCallback(
    async (run: string) => {
      await api.post(`/playbook-runs/${encodeURIComponent(run)}/stop`, {})
      await load()
    },
    [load],
  )

  return { playbooks, runs, unread, save, remove, start, answer, stop }
}
