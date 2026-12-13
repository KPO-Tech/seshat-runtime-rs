import { useCallback, useEffect, useRef, useState } from 'react'
import { api } from '@renderer/api/client'
import { withMove, type Card, type Column, type Milestone } from '@renderer/lib/board'

const message = (err: unknown) => (err instanceof Error ? err.message : String(err))

/**
 * The board of a project, read from the host. A change is sent as one operation and the board read again, so that what
 * the agent changed meanwhile shows too; it is also read when the window comes back.
 */
export function useBoard(projectId: string, onProblem: (problem: string) => void) {
  const [cards, setCards] = useState<Card[] | null>(null)
  const [milestones, setMilestones] = useState<Milestone[]>([])
  const [unread, setUnread] = useState<string | null>(null)
  // Each reading has its number: one answered after a later one was asked says nothing.
  const asked = useRef(0)
  const base = `/projects/${encodeURIComponent(projectId)}/board`

  const load = useCallback(async () => {
    const number = ++asked.current
    try {
      const answer = await api.get<{ cards: Card[]; milestones?: Milestone[] }>(base)
      if (number !== asked.current) return
      setCards(answer.cards)
      setMilestones(answer.milestones ?? [])
      setUnread(null)
    } catch (err) {
      if (number === asked.current) setUnread(message(err))
    }
  }, [base])

  useEffect(() => {
    setCards(null)
    void load()
    const again = () => void load()
    window.addEventListener('focus', again)
    return () => window.removeEventListener('focus', again)
  }, [load])

  /** Sends one operation; the host's refusal is told, and the board read again either way. */
  const send = useCallback(
    async <T>(operation: () => Promise<T>): Promise<T | undefined> => {
      try {
        return await operation()
      } catch (err) {
        onProblem(message(err))
        return undefined
      } finally {
        await load()
      }
    },
    [load, onProblem],
  )

  const add = useCallback(
    (title: string, column: Column, milestone?: string) =>
      send(() => api.post<Card>(`${base}/cards`, { title, column, ...(milestone ? { milestone } : {}) })),
    [base, send],
  )
  /** Throws the host's refusal, for the field it is about to say it. */
  const change = useCallback(
    async (id: string, fields: { title?: string; text?: string; link?: string; milestone?: string }) => {
      try {
        await api.patch<Card>(`${base}/cards/${encodeURIComponent(id)}`, fields)
      } finally {
        await load()
      }
    },
    [base, load],
  )
  const move = useCallback(
    (id: string, column: Column, place?: number) => {
      // Shown at once: a card that waits for the host to move reads as a drop that failed.
      asked.current += 1
      setCards((held) => held && withMove(held, id, column, place))
      return send(() => api.post<Card>(`${base}/cards/${encodeURIComponent(id)}/move`, { column, place }))
    },
    [base, send],
  )
  const remove = useCallback((id: string) => send(() => api.delete(`${base}/cards/${encodeURIComponent(id)}`)), [base, send])

  const addMilestone = useCallback((title: string) => send(() => api.post<Milestone>(`${base}/milestones`, { title })), [base, send])
  /** Throws the host's refusal, for the field it is about to say it. */
  const changeMilestone = useCallback(
    async (id: string, fields: { title?: string; text?: string; reached?: boolean; starts_on?: string; due_on?: string }) => {
      try {
        await api.patch<Milestone>(`${base}/milestones/${encodeURIComponent(id)}`, fields)
      } finally {
        await load()
      }
    },
    [base, load],
  )
  const removeMilestone = useCallback(
    (id: string) => send(() => api.delete(`${base}/milestones/${encodeURIComponent(id)}`)),
    [base, send],
  )

  return { cards, milestones, unread, add, change, move, remove, addMilestone, changeMilestone, removeMilestone }
}
